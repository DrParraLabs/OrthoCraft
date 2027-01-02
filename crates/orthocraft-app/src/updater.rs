//! Self-contained 1-click source updater (Option B) for the preview phase.
//!
//! Checks the latest GitHub Release/tag for `DrParraLabs/OrthoCraft` over HTTPS
//! using the already-bundled `ureq` crate. When running from a local Git clone,
//! offers a 1-click **Actualizar y compilar** button that runs
//! `git pull --ff-only && cargo build --release --bin OrthoCraft` in a background
//! thread with live log output and relaunches the new binary.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui::{self, Align, Color32, CornerRadius, Layout, RichText, Stroke, Vec2};
use serde_json::Value;

use crate::theme::{
    ACCENT_AMBER, ACCENT_EMERALD, ACCENT_ROSE, ACCENT_TEAL, BORDER_SUBTLE, TEXT_MUTED, palette,
};

const REPO_API_URL: &str =
    "https://api.github.com/repos/DrParraLabs/OrthoCraft/releases?per_page=10";
const REPO_TAGS_URL: &str = "https://api.github.com/repos/DrParraLabs/OrthoCraft/tags?per_page=20";
const RELEASES_WEB_URL: &str = "https://github.com/DrParraLabs/OrthoCraft/releases";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub notes: String,
    pub is_newer: bool,
}

enum BgEvent {
    CheckDone(Result<ReleaseInfo, String>),
    BuildLine(String),
    InstallDone(Result<PathBuf, String>),
}

pub struct UpdaterState {
    pub show_window: bool,
    pub repo_root: Option<PathBuf>,
    pub checking: bool,
    pub installing: bool,
    pub latest: Option<ReleaseInfo>,
    pub status_error: Option<String>,
    pub last_lines: Vec<String>,
    pub ready_exe: Option<PathBuf>,
    rx: Option<Receiver<BgEvent>>,
}

impl Default for UpdaterState {
    fn default() -> Self {
        Self {
            show_window: false,
            repo_root: detect_repo_root(),
            checking: false,
            installing: false,
            latest: None,
            status_error: None,
            last_lines: Vec::new(),
            ready_exe: None,
            rx: None,
        }
    }
}

impl UpdaterState {
    pub fn has_update(&self) -> bool {
        self.latest.as_ref().is_some_and(|r| r.is_newer)
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let mut finished = false;
        if let Some(ref rx) = self.rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    BgEvent::CheckDone(res) => {
                        self.checking = false;
                        finished = true;
                        match res {
                            Ok(info) => {
                                self.latest = Some(info);
                                self.status_error = None;
                            }
                            Err(err) => {
                                self.status_error = Some(err);
                            }
                        }
                    }
                    BgEvent::BuildLine(line) => {
                        if self.last_lines.len() >= 10 {
                            self.last_lines.remove(0);
                        }
                        self.last_lines.push(line);
                    }
                    BgEvent::InstallDone(res) => {
                        self.installing = false;
                        finished = true;
                        match res {
                            Ok(exe) => {
                                self.ready_exe = Some(exe);
                                self.status_error = None;
                            }
                            Err(err) => {
                                self.status_error = Some(err);
                            }
                        }
                    }
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if finished {
            self.rx = None;
        }
    }

    pub fn start_check(&mut self) {
        if self.checking || self.installing {
            return;
        }
        self.checking = true;
        self.status_error = None;
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            let res = fetch_latest_release();
            let _ = tx.send(BgEvent::CheckDone(res));
        });
    }

    pub fn start_install(&mut self) {
        if self.checking || self.installing {
            return;
        }
        let Some(repo) = self.repo_root.clone() else {
            self.status_error = Some("No se detectó una copia Git local de OrthoCraft.".into());
            return;
        };
        self.installing = true;
        self.ready_exe = None;
        self.status_error = None;
        self.last_lines.clear();
        self.last_lines.push("Iniciando git pull --ff-only…".into());

        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            let res = run_git_update_and_build(&repo, &tx);
            let _ = tx.send(BgEvent::InstallDone(res));
        });
    }

    pub fn draw_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_window;
        let mut trigger_check = false;
        let mut trigger_install = false;
        let mut trigger_restart: Option<PathBuf> = None;

        egui::Window::new("Actualizaciones de OrthoCraft")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(460.0, 0.0))
            .show(ctx, |ui| {
                let pal = palette(ctx);
                egui::Frame::NONE
                    .fill(pal.bg_card)
                    .stroke(Stroke::new(1.0, pal.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Versión instalada:").color(pal.text_muted));
                            ui.label(
                                RichText::new(format!("v{CURRENT_VERSION}"))
                                    .strong()
                                    .color(pal.text_strong),
                            );
                        });
                        if let Some(ref root) = self.repo_root {
                            ui.label(
                                RichText::new(format!("Repositorio local: {}", root.display()))
                                    .size(10.5)
                                    .color(ACCENT_EMERALD),
                            );
                        } else {
                            ui.label(
                                RichText::new(
                                    "Ejecución fuera de un repo Git: puedes descargar la última versión desde GitHub.",
                                )
                                .size(10.5)
                                .color(ACCENT_AMBER),
                            );
                        }
                    });

                ui.add_space(8.0);

                if self.checking {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Consultando GitHub Releases…");
                    });
                } else if let Some(ref info) = self.latest {
                    let (badge, color) = if info.is_newer {
                        (
                            format!("Nueva versión disponible: {}", info.tag_name),
                            ACCENT_EMERALD,
                        )
                    } else if parse_semver(CURRENT_VERSION) > parse_semver(&info.tag_name) {
                        (
                            format!(
                                "Ya estás al día (instalada v{CURRENT_VERSION} · última publicada {})",
                                info.tag_name
                            ),
                            ACCENT_TEAL,
                        )
                    } else {
                        (
                            format!("Ya tienes la última versión ({})", info.tag_name),
                            ACCENT_TEAL,
                        )
                    };
                    ui.label(RichText::new(badge).strong().color(color));
                    if !info.notes.trim().is_empty() {
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical()
                            .max_height(110.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(info.notes.trim())
                                        .size(11.0)
                                        .color(TEXT_MUTED),
                                );
                            });
                    }
                    ui.add_space(4.0);
                    ui.hyperlink_to("Ver en GitHub Releases", &info.html_url);
                } else if !self.installing {
                    ui.label(
                        RichText::new(
                            "Presiona «Buscar actualizaciones» para comprobar si hay una nueva versión en GitHub.",
                        )
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                }

                if self.installing {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new("Actualizando y compilando (puede tardar 1–2 min)…")
                                .color(ACCENT_TEAL),
                        );
                    });
                }

                if !self.last_lines.is_empty() {
                    ui.add_space(6.0);
                    egui::Frame::NONE
                        .fill(Color32::from_rgb(12, 14, 18))
                        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::same(8))
                        .show(ui, |ui| {
                            for line in &self.last_lines {
                                ui.label(
                                    RichText::new(line)
                                        .monospace()
                                        .size(10.0)
                                        .color(TEXT_MUTED),
                                );
                            }
                        });
                }

                if let Some(ref exe) = self.ready_exe {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("✓ Compilación completada. Lista para reiniciar.")
                            .strong()
                            .color(ACCENT_EMERALD),
                    );
                    if ui.button("Reiniciar OrthoCraft").clicked() {
                        trigger_restart = Some(exe.clone());
                    }
                }

                if let Some(ref err) = self.status_error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(err).size(11.0).color(ACCENT_ROSE));
                }

                ui.add_space(10.0);
                ui.separator();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !self.checking && !self.installing {
                        if ui.button("Buscar actualizaciones").clicked() {
                            trigger_check = true;
                        }
                        if self.has_update()
                            && self.repo_root.is_some()
                            && self.ready_exe.is_none()
                            && ui.button("Actualizar y compilar").clicked()
                        {
                            trigger_install = true;
                        }
                    }
                    ui.hyperlink_to("GitHub Releases", RELEASES_WEB_URL);
                });
            });

        self.show_window = open;
        if trigger_check {
            self.start_check();
        }
        if trigger_install {
            self.start_install();
        }
        if let Some(exe) = trigger_restart
            && Command::new(&exe).spawn().is_ok()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Parses a semantic version string such as `"v0.1.6-preview"` or `"0.2.0"` into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

fn detect_repo_root() -> Option<PathBuf> {
    let is_repo = |p: &Path| p.join(".git").exists() && p.join("Cargo.toml").exists();
    if let Ok(exe) = std::env::current_exe() {
        // Inside macOS /Applications/OrthoCraft.app/Contents/MacOS/OrthoCraft,
        // read Contents/Resources/repo_root.txt written by install_macos_app.sh.
        if let Some(contents_dir) = exe.parent().and_then(Path::parent) {
            let marker = contents_dir.join("Resources").join("repo_root.txt");
            if let Ok(raw) = std::fs::read_to_string(marker) {
                let candidate = PathBuf::from(raw.trim());
                if is_repo(&candidate) {
                    return Some(candidate);
                }
            }
        }
        let resolved = std::fs::canonicalize(&exe).unwrap_or(exe);
        for anc in resolved.ancestors() {
            if is_repo(anc) {
                return Some(anc.to_path_buf());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for anc in cwd.ancestors() {
            if is_repo(anc) {
                return Some(anc.to_path_buf());
            }
        }
    }
    None
}

fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let body = ureq::get(REPO_API_URL)
        .header("User-Agent", &format!("OrthoCraft/{CURRENT_VERSION}"))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("No se pudo conectar con GitHub: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("Error leyendo respuesta de GitHub: {e}"))?;

    let list: Vec<Value> = serde_json::from_str(&body)
        .map_err(|e| format!("Respuesta JSON inesperada de GitHub: {e}"))?;

    let mut best: Option<((u64, u64, u64), ReleaseInfo)> = None;
    for item in list {
        let Some(tag) = item.get("tag_name").and_then(Value::as_str) else {
            continue;
        };
        let Some(ver) = parse_semver(tag) else {
            continue;
        };
        let html_url = item
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or(RELEASES_WEB_URL)
            .to_string();
        let notes = item
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(500)
            .collect::<String>();
        let info = ReleaseInfo {
            tag_name: tag.to_string(),
            html_url,
            notes,
            is_newer: is_newer_version(CURRENT_VERSION, tag),
        };
        if best.as_ref().is_none_or(|(b, _)| ver > *b) {
            best = Some((ver, info));
        }
    }

    // Also check Git tags in case a preview tag was pushed without creating a Release object yet
    if let Ok(mut resp) = ureq::get(REPO_TAGS_URL)
        .header("User-Agent", &format!("OrthoCraft/{CURRENT_VERSION}"))
        .header("Accept", "application/vnd.github+json")
        .call()
        && let Ok(tags_body) = resp.body_mut().read_to_string()
        && let Ok(tags) = serde_json::from_str::<Vec<Value>>(&tags_body)
    {
        for item in tags {
            let Some(tag) = item.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(ver) = parse_semver(tag) else {
                continue;
            };
            if best.as_ref().is_none_or(|(b, _)| ver > *b) {
                let info = ReleaseInfo {
                    tag_name: tag.to_string(),
                    html_url: format!(
                        "https://github.com/DrParraLabs/OrthoCraft/releases/tag/{tag}"
                    ),
                    notes: String::new(),
                    is_newer: is_newer_version(CURRENT_VERSION, tag),
                };
                best = Some((ver, info));
            }
        }
    }

    best.map(|(_, info)| info)
        .ok_or_else(|| "No se encontraron releases ni tags publicados en GitHub todavía.".into())
}

fn run_cmd_stream(cmd: &mut Command, tx: &mpsc::Sender<BgEvent>) -> Result<(), String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("No se pudo ejecutar el comando: {e}"))?;

    let stderr = child.stderr.take();
    let tx_err = tx.clone();
    let err_thread = stderr.map(|s| {
        thread::spawn(move || {
            for line in BufReader::new(s).lines().map_while(Result::ok) {
                if !line.trim().is_empty() {
                    let _ = tx_err.send(BgEvent::BuildLine(line));
                }
            }
        })
    });

    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                let _ = tx.send(BgEvent::BuildLine(line));
            }
        }
    }
    if let Some(h) = err_thread {
        let _ = h.join();
    }

    let status = child
        .wait()
        .map_err(|e| format!("Error esperando el proceso: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("El proceso terminó con código {status}."))
    }
}

fn enriched_command(program: &str) -> Command {
    let mut extra_dirs: Vec<PathBuf> = Vec::new();
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(ref h) = home {
        let cargo_bin = h.join(".cargo").join("bin");
        if cargo_bin.is_dir() {
            extra_dirs.push(cargo_bin);
        }
    }
    #[cfg(unix)]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
            let p = PathBuf::from(dir);
            if p.is_dir() {
                extra_dirs.push(p);
            }
        }
    }

    let resolved_prog = if program == "cargo"
        && let Some(ref h) = home
    {
        let bin_name = if cfg!(target_os = "windows") {
            "cargo.exe"
        } else {
            "cargo"
        };
        let candidate = h.join(".cargo").join("bin").join(bin_name);
        if candidate.is_file() {
            candidate
        } else {
            PathBuf::from(program)
        }
    } else {
        PathBuf::from(program)
    };

    let mut cmd = Command::new(resolved_prog);
    if !extra_dirs.is_empty() {
        let mut paths = extra_dirs;
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
    }
    cmd
}

fn run_git_update_and_build(repo: &Path, tx: &mpsc::Sender<BgEvent>) -> Result<PathBuf, String> {
    let mut git = enriched_command("git");
    git.current_dir(repo).args(["pull", "--ff-only"]);
    run_cmd_stream(&mut git, tx).map_err(|e| {
        format!(
            "No se pudo actualizar con git pull --ff-only ({e}). Revisa si tienes cambios locales sin guardar."
        )
    })?;

    let _ = tx.send(BgEvent::BuildLine(
        "Compilando nueva versión (cargo build --release --bin OrthoCraft)…".into(),
    ));
    let mut cargo = enriched_command("cargo");
    cargo
        .current_dir(repo)
        .args(["build", "--release", "--bin", "OrthoCraft"]);
    run_cmd_stream(&mut cargo, tx).map_err(|e| format!("Falló la compilación: {e}"))?;

    let bin_name = if cfg!(target_os = "windows") {
        "OrthoCraft.exe"
    } else {
        "OrthoCraft"
    };
    let exe_path = repo.join("target").join("release").join(bin_name);
    if !exe_path.exists() {
        return Err(format!(
            "No se encontró el binario compilado en {}",
            exe_path.display()
        ));
    }

    // On macOS, refresh /Applications/OrthoCraft.app (copy regular executable + ad-hoc sign)
    // so Launchpad/Spotlight always launch the new version cleanly.
    #[cfg(target_os = "macos")]
    {
        let app_dir = PathBuf::from("/Applications/OrthoCraft.app");
        let installer = repo.join("scripts").join("install_macos_app.sh");
        if app_dir.exists() && installer.is_file() {
            let _ = tx.send(BgEvent::BuildLine(
                "Actualizando /Applications/OrthoCraft.app…".into(),
            ));
            let mut sh = enriched_command("bash");
            sh.current_dir(repo).arg(&installer);
            if run_cmd_stream(&mut sh, tx).is_ok() {
                let app_exe = app_dir.join("Contents").join("MacOS").join("OrthoCraft");
                if app_exe.is_file() {
                    return Ok(app_exe);
                }
            }
        }
    }

    Ok(exe_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_parsing_and_comparison_work() {
        assert_eq!(parse_semver("v0.1.6-preview"), Some((0, 1, 6)));
        assert_eq!(parse_semver("0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_semver("1.3"), Some((1, 3, 0)));
        assert_eq!(parse_semver("invalid"), None);
        assert!(is_newer_version("0.1.6", "v0.1.7-preview"));
        assert!(is_newer_version("0.1.6", "v0.2.0"));
        assert!(!is_newer_version("0.1.6", "v0.1.6-preview"));
        assert!(!is_newer_version("0.1.6", "v0.1.5-preview"));
    }
}
