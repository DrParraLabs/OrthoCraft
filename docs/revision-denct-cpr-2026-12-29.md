# Revisión: DenCT (CPR / panorámica) aplicado al módulo DICOM de OrthoCraft

**Fecha:** 2026-12-29 · **Autor:** Juanito (revisión externa) · **Para:** Antigravity
**Alcance:** `crates/orthocraft-dicom/src/lib.rs` y su uso en `crates/orthocraft-app/src/dicom_ui.rs`
**Referencia estudiada:** DenCT — `github.com/ZoliQua/Dental-CBCT-Viewer` (v1.5.0, MIT, © Zoltán Dul),
archivos `src/core/archCurve.ts`, `src/core/archDetect.ts`, `src/core/cprMath.ts`, `src/core/cprEngine.ts`.

> **Licencia — leer primero.** DenCT es MIT. Este documento transmite el *método* (algoritmos
> estándar de reformación planar curva, CPR) para reimplementarlo en Rust. No copiar código
> TypeScript traducido línea a línea. Si algún fragmento se adaptara directamente, hay que
> agregar la atribución MIT de Zoltán Dul en `NOTICE.md`. En cualquier caso, registrar DenCT
> como referencia de diseño en `SOURCES.md`.

---

## 1. Qué hace DenCT (resumen del método)

DenCT es un visor CBCT web (React + Cornerstone3D + vtk.js) con planificación de implantes.
Su panorámica funciona así:

1. **Curva de arco**: spline Catmull-Rom sobre **9 puntos de control** (plantilla en U por
   defecto, editable por arrastre o dibujable clic a clic).
2. **Remuestreo uniforme por longitud de arco** antes de muestrear: elimina la distorsión
   horizontal que produce el espaciado irregular de los puntos de control.
3. **Auto-arco heurístico (sin ML)**: MIP de una losa axial delgada → mapa de «hueso» →
   centroide ponderado → barrido radial de rayos conservando el radio del peak de hueso →
   suavizado → remuestreo a los 9 puntos de control. Es una sugerencia inicial editable.
4. **Reconstrucción**: por cada columna (posición sobre el arco) y cada fila Z, muestrea a
   través del grosor de la losa **siguiendo la normal de la curva, en pasos de 1,0 mm**, con
   interpolación trilineal, y combina con **MIP o promedio** (dos modos de proyección).
5. **Cortes transversales** perpendiculares a la curva, con inclinación (tilt) limitada a
   **±30°** — el código documenta por qué: con más inclinación, el rango vertical de muestreo
   recortaría anatomía en silencio en los extremos del corte.
6. **Detalles de borde**: la interpolación trilineal «clampa» la coordenada un epsilon dentro
   del volumen en el plano límite (si no, aparece un borde oscuro de 1 px en panorámica y
   cortes); fuera del volumen devuelve el centinela de aire (−1024 HU); las curvas degeneradas
   (puntos coincidentes) no lanzan errores.
7. **Rendimiento**: lee los arreglos de píxeles de cada corte directamente en vez del acceso
   genérico por vóxel de Cornerstone (la panorámica lee decenas de millones de vóxeles).
8. **Límite declarado por ellos (M6)**: el muestreo asume matriz de dirección identidad
   (volumen axial alineado a los ejes). Un volumen oblicuo se muestrearía mal.

La matemática pura está separada del acceso al volumen y es unit-testeable — el mismo
espíritu con que `orthocraft-dicom` separa `lib.rs` de la UI.

---

## 2. Estado actual de OrthoCraft (verificado en el código, v0.1.5-preview)

Lo que **ya está bien** y no hay que tocar (equivalente a DenCT):

- `eval_catmull_rom_2d` — Catmull-Rom 2D con extremos reflejados (DenCT clampa los extremos;
  reflejar es igual o mejor).
- `reconstruct_panoramic_mip_rgba` **ya remuestrea por longitud de arco física** y produce
  una panorámica isotrópica (ancho = largo del arco / spacing Z, clamp 64–1200 px). Bien.
- Las normales se calculan por diferencias centrales sobre la curva densa. Bien.
- `sample_mm` — trilineal con clamp del índice superior en el borde; fuera del volumen
  devuelve −1000. Funcionalmente equivalente al tratamiento de borde de DenCT.
- El volumen vive en un `Vec<i16>` contiguo: el «camino rápido» que DenCT tuvo que
  reimplementar sobre Cornerstone aquí ya es el diseño natural. Nada que hacer.

Diferencias reales, en orden de importancia:

### P1 — El muestreo de la losa usa 7 pasos fijos, sin importar el grosor

En `reconstruct_panoramic_mip_rgba`:

```rust
let slab_steps = 7usize;
```

La UI permite grosores de 1 a 24 mm (`pano_slab_mm`, slider «Grosor OPG»). Con 24 mm, 7 pasos
muestrean cada ~3,4–4 mm a través de la losa: cualquier estructura más fina que eso
(corticales, raíces, conducto dentario) puede **caer entre dos muestras y desaparecer del
MIP**, o aparecer con aliasing en franjas. Con el grosor por defecto (8 mm) el paso es
~1,3 mm — aceptable, pero el error crece justo cuando el usuario pide una losa gruesa.

DenCT muestrea cada **1,0 mm**: `numSlab = round(slabWidth / 1.0)`.

**Arreglo:** derivar los pasos del grosor, p. ej. `slab_steps = ceil(slab_mm / 1.0)` con un
mínimo de 1 (y considerar paso = spacing del volumen si este fuera menor que 1 mm).
Costo: lineal en el número de pasos; la panorámica es una imagen 2D acotada (≤1200 columnas),
sigue siendo barato.

### P2 — Solo hay proyección MIP; falta el modo promedio

DenCT ofrece `projection: 'MIP' | 'mean'`. El promedio produce una panorámica más suave,
menos dominada por metal y corticales, a menudo más legible para anatomía general. Es un
cambio menor sobre el mismo bucle de muestreo: acumular suma en vez de máximo y dividir por
el número de pasos.

**Arreglo:** agregar un parámetro de modo de proyección a la reconstrucción y un toggle en la
UI junto al slider de grosor. Mantener MIP como predeterminado.

### P3 — No hay auto-arco: la curva por defecto es una plantilla fija

`default_panoramic_curve_mm` genera 7 puntos de una herradura paramétrica centrada en
(50 %, 56 %) del FOV con radios fijos (30 % / 32 % del tamaño). Si el paciente no está
centrado en el FOV o su arco es asimétrico, la curva inicial cae fuera del arco real y el
usuario debe arrastrar los 7 puntos a mano.

**Arreglo (el aporte mayor de DenCT):** implementar la heurística de `archDetect.ts` como
función pura en `orthocraft-dicom`:

1. MIP de una losa axial delgada alrededor del plano oclusal estimado → mapa 2D de hueso
   (umbral sobre HU).
2. Centroide ponderado de los vóxeles sobre el umbral → centro del arco.
3. Barrido radial desde el centro sobre el arco anterior; por rayo, marchar hacia afuera y
   conservar el radio del peak de hueso (la banda alveolar/dentaria).
4. Suavizar la banda trazada y remuestrearla a N puntos de control (7, para calzar con la
   curva actual).
5. Devolver los puntos en mm, en el orden derecha → frente → izquierda que ya usa la app.

Sin ML, sin modelos nuevos, sin licencias adicionales — calza con la filosofía de fallback
geométrico del proyecto (cf. segmentación geométrica). El resultado es una *sugerencia*
editable, y si la heurística falla (edéntulo total, artefacto metálico severo) se cae a la
plantilla actual. Botón en UI: «Auto-arco» junto a «Restablecer curva OPG».

### P4 — Verificar el corte transversal contra el criterio de DenCT

`reconstruct_cross_section_rgba` y `panoramic_curve_point_and_normal` ya existen. Verificar:

- Que el plano sea perpendicular a la curva usando la misma curva remuestreada por arco.
- Si se agrega inclinación (tilt) en el futuro, limitarla a ±30° y documentar el porqué en
  el código (recorte silencioso de anatomía), como hace DenCT.

### P5 — Limitación compartida: cosenos directores (no es tarea, es registro)

DenCT documenta su límite M6 (dirección identidad asumida). OrthoCraft está en la misma
situación: el cargador no aplica `ImageOrientationPatient` al muestreo. Para CBCT axial
adquirido es correcto hoy, pero queda registrado como deuda conocida: si algún día se
soportan volúmenes oblicuos o con gantry tilt, hay que aplicar la matriz de dirección en
`sample_mm`. **No implementar ahora**; dejar el comentario en el código donde corresponda.

---

## 3. Fuera de alcance (no portar de DenCT)

- Planificación de implantes, distancias a nervio/seno, calidad ósea Misch, guías
  quirúrgicas STL: es implantología, fuera del foco ortodóncico de OrthoCraft.
- Registro escaneo↔CBCT por fiduciales radiopacos: interesante a futuro, pero OrthoCraft ya
  tiene su ruta ICP (`align_stl_to_cbct`); no mezclar en esta pasada.
- Cualquier pieza del stack web (Cornerstone, vtk.js, React): no aplica a Rust/egui/wgpu.

---

## 4. Criterios de aceptación

1. **P1**: con el CBCT de prueba (volumen 341³), una panorámica con losa de 24 mm ya no
   pierde estructuras finas visibles con losa de 8 mm en la misma curva; test unitario que
   verifique que el número de pasos crece con el grosor.
2. **P2**: el modo promedio produce una imagen visiblemente distinta y más suave que MIP con
   la misma curva/grosor; MIP sigue siendo el predeterminado.
3. **P3**: «Auto-arco» sobre el volumen de prueba deja la curva sobre la banda dentaria sin
   arrastrar ningún punto (verificación visual), y con un volumen sintético desplazado del
   centro la curva sigue al arco en vez de quedar en la plantilla centrada. Si la heurística
   no encuentra banda, se mantiene la plantilla actual y no hay error visible.
4. Sin regresiones: `cargo test` completo en verde, incluidos los tests DICOM existentes
   (`demo_cbct_slices_and_panoramic_render`, `airway_cross_section_and_surface_points_work`).
5. `SOURCES.md` registra DenCT como referencia de diseño del CPR; `NOTICE.md` solo cambia si
   se adaptó código (no debería hacer falta).

## 5. Orden sugerido

P1 (bug de calidad, arreglo chico) → P2 (extensión natural del mismo bucle) → P3 (feature,
la de mayor valor) → P4/P5 (verificación y registro, sin código nuevo salvo comentarios).
