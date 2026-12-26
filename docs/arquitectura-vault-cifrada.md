# Arquitectura propuesta: Biblioteca Cifrada `OrthoCraft.ortholibrary` (estilo Apple Library / iCloud)

Documento de diseño para la futura migración de `orthocraft-vault` a una biblioteca clínica cifrada de extremo a extremo (Zero-Knowledge), compatible con respaldo y sincronización mediante iCloud Drive / Dropbox / Syncthing sin riesgo de corrupción de SQLite.

## 1. Objetivos y requisitos clínicos

- **Privacidad total en disco y nube (Zero-Knowledge)**: ningún dato identificable de pacientes (nombres, notas, landmarks, STL, radiografías ni fotografías) queda en texto plano en disco ni en carpetas sincronizadas.
- **Compatibilidad regulatoria**: alineado con buenas prácticas de privacidad clínica (HIPAA / Ley 19.628 y Ley 21.719 de Protección de Datos Personales en Chile).
- **UX transparente en macOS**: un único paquete (`OrthoCraft.ortholibrary`) en Finder con desbloqueo automático vía **macOS Keychain** (Secure Enclave / Touch ID) y **Clave de Recuperación** para abrir en un segundo equipo.
- **Sincronización segura sin corrupción de SQLite**: evitar sincronizar un `.db` vivo (y sus archivos `-wal`/`-shm`) a través de iCloud Drive.

## 2. Por qué NO sincronizar SQLite directamente por iCloud Drive

iCloud Drive sincroniza a nivel de archivos completos con resolución *Last-Write-Wins*, mientras SQLite escribe páginas binarias secuenciales entre `vault.db`, `vault.db-wal` y `vault.db-shm`. Si dos equipos editan o iCloud sube el `.db` desfasado del `-wal`, la base se corrompe (`SQLITE_CORRUPT`) o sobrescribe cambios de otro paciente.

## 3. Diseño de almacenamiento (`OrthoCraft.ortholibrary`)

En macOS, al declarar un UTI que conforma a `com.apple.package` (`LSTypeIsPackage = YES` en `Info.plist` de `OrthoCraft.app`), el directorio se muestra en Finder como un único documento:

```text
OrthoCraft.ortholibrary/
├── vault.header.json             # Versión de formato, salt Argon2id y Master Key envuelta
├── records/
│   └── <patient_uuid>/
│       ├── patient.json.enc      # Metadatos del paciente (cifrado AEAD)
│       └── <visit_uuid>.json.enc # Snapshot de visita: referencias a objects, ceph, Bolton, fotos
└── objects/
    └── <sha256>.enc              # Blobs inmutables cifrados (STL, Rx, fotos, caché .seg)
```

### Reglas de sincronización segura
1. **Escrituras atómicas**: todo `.enc` se escribe en archivo temporal en la misma carpeta y se reemplaza con `rename` atómico.
2. **Objetos inmutables direccionados por contenido (`objects/<sha256>.enc`)**: nunca se modifican in-place; eliminan conflictos de escritura y evitan subir archivos duplicados.
3. **Índice SQLite efímero local**: el índice rápido para búsquedas vive fuera del paquete (ej. `~/Library/Caches/OrthoCraft/index.db`) y se reconstruye automáticamente desde `records/**/*.enc` cuando aparecen cambios sincronizados desde otro Mac.

## 4. Esquema criptográfico (100% Rust, MIT / Apache-2.0)

| Componente | Crate propuesto | Rol |
|---|---|---|
| Cifrado autenticado (AEAD) | `chacha20poly1305` (`XChaCha20-Poly1305`) | Cifrar cada `*.enc` con nonce aleatorio de 192 bits + AAD (`patient_uuid` / `object_hash`) |
| Derivación de clave | `argon2` (`Argon2id`) | Derivar *Key Encryption Key (KEK)* desde contraseña o Clave de Recuperación |
| Llave del sistema operativo | `keyring` (`apple-native`) | Guardar la *Master Key* (256 bits) en macOS Keychain (desbloqueo transparente / Touch ID) |
| Aleatoriedad criptográfica | `rand` / `getrandom` (`OsRng`) | Generación de Master Key, salts y nonces |

### Flujo de llaves y memoria
1. Al crear la biblioteca, OrthoCraft genera una **Master Key** aleatoria de 256 bits.
2. La Master Key se guarda en **macOS Keychain** (`service = "org.orthocraft.vault"`) y además se envuelve (*key wrapping*) en `vault.header.json` usando la **Clave de Recuperación** (formato legible tipo Apple `XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`, derivada con Argon2id).
3. Al abrir un paciente, los STL, radiografías, cachés `.seg` y fotografías se descifran **directamente en RAM** (sin escribir archivos temporales en claro en disco).
   - *Nota macOS `.heic`*: al descifrar fotos HEIC, convertir en memoria o almacenar internamente en el vault como PNG/WebP cifrado para no depender de archivos temporales en `/tmp`.

## 5. Plan de implementación por etapas

### Etapa 1 — Cifrado local del Vault + Keychain + Clave de Recuperación
- Implementar el módulo criptográfico en `orthocraft-vault` (`XChaCha20-Poly1305` + `Argon2id` + `keyring`).
- Migrar `patients/` y snapshots al formato `records/` + `objects/` cifrados.
- Añadir asistente inicial para mostrar/copiar la Clave de Recuperación y opción de desbloqueo en un segundo equipo.
- Tests unitarios y de regresión: cifrado/descifrado, detección de manipulación (tag AEAD inválido), migración de vault existente y recuperación con Clave de Recuperación.

### Etapa 2 — Paquete `.ortholibrary` + Selector de ubicación (Local / iCloud Drive)
- Permitir al usuario elegir o cambiar la ubicación de `OrthoCraft.ortholibrary` (carpeta local, disco externo o `~/Library/Mobile Documents/com~apple~CloudDocs/`).
- Reconstrucción incremental del índice SQLite en caché local (`~/Library/Caches/OrthoCraft/index.db`) al detectar archivos nuevos o actualizados.
- Script de empaquetado `OrthoCraft.app` con `Info.plist` declarando el UTI `org.orthocraft.library` (`com.apple.package`, `LSTypeIsPackage = YES`) y firma para acceso limpio a Keychain.
