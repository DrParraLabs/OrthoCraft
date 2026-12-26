# DentalCraft — patrón de comparación para OrthoCraft

Revisado 2026-12-26. Proyecto de referencia (no dependencia): app Rust de ortodoncia
(alineadores) de un solo desarrollador (dnviti, Italia). Repos quietos desde el
2026-11-28 — sirve como patrón técnico/documental, no como comunidad activa.

- Repo: https://github.com/dnviti/dentalcraft (superproyecto con submódulos)
- Sitio: https://dentalcraft.app/ · Docs: https://dnviti.github.io/dentalcraft-docs/
- Licencia: **PolyForm Noncommercial License 1.0.0** (source-available, no open
  source) — la misma figura que OrthoCraft quiere (no comercial). La MIT a secas
  permitiría uso comercial.

## Patrones que vale la pena copiar

1. **Tres capas con dependencia en un solo sentido**: engine headless
   (`dentalcraft-core`: meshes, geometría, modelo de caso, I/O, MCP) → módulo
   (`dentalcraft-aligners`) → app (`dentalcraft-app`, shell delgada sobre el core).
   El engine se testea sin GPU ni ventana.
2. **Paridad GUI = CLI = MCP**: cada acción de la interfaz es también un comando
   de la CLI y del servidor MCP, para que scripts y agentes de IA ejecuten los
   mismos pasos. (OrthoCraft trabaja con agente OpenBot: esto calza directo.)
3. **Defaults numéricos con fuente citada**: el módulo declara cada valor por
   defecto junto a su paper/fuente (`evidence.rs`), y mantiene un `SOURCES.md`
   con la bibliografía completa por área (ortodoncia, geometría, datasets,
   licencias). En software clínico esto da trazabilidad.
4. **Golden tests contra un oráculo**: el add-on de Blender original quedó
   read-only como referencia validada; tests comparan la salida Rust contra él.
5. **Disclaimer médico estricto y visible**: «no es dispositivo médico, sin CE ni
   FDA, no usar en pacientes ni para decisiones clínicas» en README, manual,
   arquitectura y un NOTICE.md. Gratis de copiar y cubre mucho.
6. **Toolchain pineado**: `rust-toolchain.toml` y versiones exactas de egui/eframe
   en todos los repos, que suben de versión juntos.

## Estado verificado (2026-12-26)

- Repos creados 2026-10-31; último commit de código 2026-11-28 en core, aligners
  y app; el superproyecto solo tuvo un push el 2026-12-10 sin commits nuevos.
- Versión: 0.2.0-alpha.16 (módulo Aligners 0.2.0-alpha.14, engine 0.3.0-alpha.10).
- Sin build de macOS (existe código, nadie lo ha corrido en Mac).
