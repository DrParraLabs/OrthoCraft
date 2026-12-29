//! Cross-platform vault path normalization and single-file `.orthovault` export/import.
//!
//! All stored paths inside `VisitSnapshot` and `.orthovault` archives use standard POSIX
//! relative paths (`patients/patient_1/photos/<hash>.enc`) so a vault created on macOS
//! opens cleanly on Windows or Linux (and vice-versa) with zero path rewriting.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::VaultError;

const BUNDLE_MAGIC: &[u8; 8] = b"OCVLT001";

/// Converts a filesystem path inside `vault_root` to a portable POSIX relative path
/// (`patients/patient_1/stl/abc.enc`) using forward slashes `/`.
/// If `path` is outside `vault_root`, returns the normalized string representation.
pub fn to_vault_relative_path(vault_root: &Path, path: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(vault_root) {
        let parts: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        if !parts.is_empty() {
            return parts.join("/");
        }
    }
    path.to_string_lossy().into_owned()
}

/// Resolves a stored path (portable POSIX relative path like `patients/patient_1/...`,
/// or a legacy absolute path from macOS/Windows/Linux) against the local `vault_root`.
pub fn resolve_vault_path(vault_root: &Path, stored: &str) -> PathBuf {
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return PathBuf::new();
    }

    // Standard portable relative path (forward slashes, no leading slash or Windows drive)
    let is_windows_abs = trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':';
    let is_posix_abs = trimmed.starts_with('/') || trimmed.starts_with('\\');
    if !is_posix_abs && !is_windows_abs {
        let mut out = vault_root.to_path_buf();
        for seg in trimmed.split(['/', '\\']) {
            if !seg.is_empty() && seg != "." && seg != ".." {
                out.push(seg);
            }
        }
        return out;
    }

    // Legacy absolute path: if it still exists locally, use it directly
    let direct = PathBuf::from(trimmed);
    if direct.exists() {
        return direct;
    }

    // Cross-machine fallback for legacy vaults: extract suffix from `/patients/` or `\patients\`
    let normalized = trimmed.replace('\\', "/");
    if let Some(idx) = normalized.find("/patients/") {
        let suffix = &normalized[idx + 1..]; // "patients/..."
        let mut out = vault_root.to_path_buf();
        for seg in suffix.split('/') {
            if !seg.is_empty() && seg != "." && seg != ".." {
                out.push(seg);
            }
        }
        return out;
    }

    direct
}

/// Exports the entire encrypted vault (`vault.header.json`, `vault.db`, and `patients/**/*`)
/// into a single portable `.orthovault` file. All files remain encrypted as-is (zero decryption).
/// Returns the number of archived files.
pub fn export_vault_bundle(vault_root: &Path, dest_file: &Path) -> Result<usize, VaultError> {
    let mut entries: Vec<(String, PathBuf)> = Vec::new();

    for top_name in ["vault.header.json", "vault.db"] {
        let p = vault_root.join(top_name);
        if p.is_file() {
            entries.push((top_name.to_string(), p));
        }
    }

    let patients_dir = vault_root.join("patients");
    if patients_dir.is_dir() {
        collect_files_recursive(vault_root, &patients_dir, &mut entries)?;
    }

    if entries.is_empty() {
        return Err(VaultError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "No hay archivos de vault para exportar",
        )));
    }

    // Deterministic order
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    if let Some(parent) = dest_file.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let fname = dest_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("backup.orthovault");
    let tmp_dest = dest_file.with_file_name(format!("{fname}.tmp_{}", std::process::id()));
    let write_res = (|| -> Result<(), VaultError> {
        let mut f = std::fs::File::create(&tmp_dest)?;
        f.write_all(BUNDLE_MAGIC)?;
        f.write_all(&(entries.len() as u32).to_le_bytes())?;

        for (rel_posix, abs_path) in &entries {
            let rel_bytes = rel_posix.as_bytes();
            let data = std::fs::read(abs_path)?;
            f.write_all(&(rel_bytes.len() as u32).to_le_bytes())?;
            f.write_all(rel_bytes)?;
            f.write_all(&(data.len() as u64).to_le_bytes())?;
            f.write_all(&data)?;
        }
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp_dest);
        return Err(e);
    }
    if let Err(first_err) = std::fs::rename(&tmp_dest, dest_file) {
        if dest_file.exists() {
            let _ = std::fs::remove_file(dest_file);
            if let Err(second_err) = std::fs::rename(&tmp_dest, dest_file) {
                let _ = std::fs::remove_file(&tmp_dest);
                return Err(second_err.into());
            }
        } else {
            let _ = std::fs::remove_file(&tmp_dest);
            return Err(first_err.into());
        }
    }
    Ok(entries.len())
}

/// Imports a `.orthovault` archive into `target_vault_root`, validating all relative paths
/// against path traversal. Caller must close any active SQLite handle on `target_vault_root`
/// before calling this function.
/// Returns the number of restored files.
pub fn import_vault_bundle(
    bundle_file: &Path,
    target_vault_root: &Path,
) -> Result<usize, VaultError> {
    let mut f = std::fs::File::open(bundle_file)?;
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic)?;
    if &magic != BUNDLE_MAGIC {
        return Err(VaultError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Archivo .orthovault inválido o corrupto",
        )));
    }

    const MAX_BUNDLE_ENTRIES: usize = 100_000;
    const MAX_ENTRY_BYTES: u64 = 256 * 1024 * 1024;

    let mut count_buf = [0u8; 4];
    f.read_exact(&mut count_buf)?;
    let count = u32::from_le_bytes(count_buf) as usize;
    if count > MAX_BUNDLE_ENTRIES {
        return Err(VaultError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "El archivo .orthovault excede el límite de entradas permitido",
        )));
    }

    // Parse & validate all entries in memory/stream before writing
    let mut parsed: Vec<(PathBuf, Vec<u8>)> = Vec::with_capacity(count.min(1024));
    let mut has_header = false;
    let mut has_db = false;

    for _ in 0..count {
        let mut plen_buf = [0u8; 4];
        f.read_exact(&mut plen_buf)?;
        let plen = u32::from_le_bytes(plen_buf) as usize;
        if plen == 0 || plen > 4096 {
            return Err(VaultError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Ruta inválida dentro del archivo .orthovault",
            )));
        }
        let mut rel_bytes = vec![0u8; plen];
        f.read_exact(&mut rel_bytes)?;
        let rel_str = String::from_utf8(rel_bytes).map_err(|_| {
            VaultError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Ruta UTF-8 inválida en .orthovault",
            ))
        })?;

        let safe_rel = validate_safe_relative_path(&rel_str)?;
        if rel_str == "vault.header.json" {
            has_header = true;
        } else if rel_str == "vault.db" {
            has_db = true;
        } else if !rel_str.starts_with("patients/") {
            return Err(VaultError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Ruta no permitida en .orthovault (solo vault.header.json, vault.db y patients/)",
            )));
        }

        let mut dlen_buf = [0u8; 8];
        f.read_exact(&mut dlen_buf)?;
        let dlen_u64 = u64::from_le_bytes(dlen_buf);
        if dlen_u64 > MAX_ENTRY_BYTES {
            return Err(VaultError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Entrada demasiado grande dentro del archivo .orthovault",
            )));
        }
        let dlen = dlen_u64 as usize;
        let mut data = vec![0u8; dlen];
        f.read_exact(&mut data)?;

        parsed.push((safe_rel, data));
    }

    if !has_header || !has_db {
        return Err(VaultError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "El archivo .orthovault está incompleto (falta vault.header.json o vault.db)",
        )));
    }

    std::fs::create_dir_all(target_vault_root)?;

    // Clean stale SQLite WAL/SHM sidecars before replacing vault.db
    for sidecar in ["vault.db-wal", "vault.db-shm"] {
        let p = target_vault_root.join(sidecar);
        if p.exists() {
            std::fs::remove_file(&p)?;
        }
    }

    // Clear stale keychain opt-in marker and pre-existing patients/ media so orphaned files
    // from a previous vault never collide on patient IDs or leak into future exports.
    let kc_marker = target_vault_root.join("vault.keychain.enabled");
    if kc_marker.exists() {
        let _ = std::fs::remove_file(&kc_marker);
    }
    let patients_dir = target_vault_root.join("patients");
    if patients_dir.exists() {
        std::fs::remove_dir_all(&patients_dir)?;
    }

    let write_file_atomic = |dest: &Path, data: &[u8]| -> Result<(), VaultError> {
        if let Some(parent) = dest.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let fname = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("vault_entry");
        let tmp = dest.with_file_name(format!("{fname}.tmp_{}", std::process::id()));
        let wres = (|| -> Result<(), std::io::Error> {
            let mut out = std::fs::File::create(&tmp)?;
            out.write_all(data)?;
            out.sync_all()?;
            Ok(())
        })();
        if let Err(e) = wres {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        if let Err(first_err) = std::fs::rename(&tmp, dest) {
            if dest.exists() {
                let _ = std::fs::remove_file(dest);
                if let Err(second_err) = std::fs::rename(&tmp, dest) {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(second_err.into());
                }
            } else {
                let _ = std::fs::remove_file(&tmp);
                return Err(first_err.into());
            }
        }
        Ok(())
    };

    // Write patients/** and vault.db first; commit vault.header.json last
    let mut header_data: Option<&[u8]> = None;
    for (rel, data) in &parsed {
        if rel == Path::new("vault.header.json") {
            header_data = Some(data.as_slice());
            continue;
        }
        let dest = target_vault_root.join(rel);
        if rel == Path::new("vault.db") {
            write_file_atomic(&dest, data)?;
        } else {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dest, data)?;
        }
    }
    if let Some(hbytes) = header_data {
        write_file_atomic(&target_vault_root.join("vault.header.json"), hbytes)?;
    }

    Ok(parsed.len())
}

fn validate_safe_relative_path(rel_posix: &str) -> Result<PathBuf, VaultError> {
    if rel_posix.starts_with('/')
        || rel_posix.starts_with('\\')
        || (rel_posix.len() >= 2 && rel_posix.as_bytes()[1] == b':')
    {
        return Err(VaultError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Ruta absoluta no permitida en .orthovault",
        )));
    }
    let mut out = PathBuf::new();
    for seg in rel_posix.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.contains('\\') {
            return Err(VaultError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Segmento de ruta peligroso en .orthovault",
            )));
        }
        out.push(seg);
    }
    if out.as_os_str().is_empty() {
        return Err(VaultError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Ruta vacía en .orthovault",
        )));
    }
    Ok(out)
}

fn collect_files_recursive(
    vault_root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> Result<(), VaultError> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(vault_root, &path, out)?;
        } else if path.is_file() {
            let rel = to_vault_relative_path(vault_root, &path);
            out.push((rel, path));
        }
    }
    Ok(())
}
