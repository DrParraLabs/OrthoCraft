# Anotador Independiente de Puntos M–D (`tools/md_labeler`)

Herramienta 100% aparte de OrthoCraft (cero vault, cero pacientes, cero compilación Rust, cero `pip install`).

## Uso rápido

```bash
python3 tools/md_labeler/serve.py \
  --stls ~/Downloads/test_stls \
  --out ~/Downloads/md_labels
```

Se abrirá en el navegador (`http://127.0.0.1:8765/`):
- **Clic** en el STL: fija `Mesial` → `Distal` del FDI activo y avanza automáticamente al siguiente diente.
- **Arrastrar punto ámbar**: ajusta cualquier extremo sobre la superficie 3D del STL.
- **Flechas `←` / `→`**: cambia de STL.
- **`Cmd/Ctrl + S`** o **Guardar y siguiente**: guarda `<caso>.json` en `--out`.
