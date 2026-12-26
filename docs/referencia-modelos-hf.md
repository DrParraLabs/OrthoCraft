# Referencia: features de WebCeph ↔ modelos de Hugging Face

Compilado 2026-12-26 (dos pasadas por el hub de Hugging Face; licencias verificadas
en la ficha de cada modelo). Sirve como benchmark de features para OrthoCraft y
como registro de modelos candidatos. WebCeph (AssembleCircle, Corea) es web +
IA en la nube (AWS) por suscripción; OrthoCraft es la apuesta inversa: local y
sin costo.

## Ya integrados en OrthoCraft (fuente: SOURCES.md / NOTICE.md del repo)

- **CEPHA29** — `MuhammadNabeelSh/cephalometry-landmarks`: HRNet-W32 entrenado en
  Aariz CEPHA29, 29 landmarks cefalométricos laterales, ONNX int8, **CC-BY-4.0**.
  Se descarga a petición del usuario; no se incluye en el repo.
- **MeshSegNet (compatible)** — pesos `.onnx` aportados por el usuario para
  segmentación 3D de coronas en escaneos intraorales, vía ONNX Runtime.
  Código de referencia MIT (Lian et al., IEEE TMI 2020).
- **YuNet** — `opencv/face_detection_yunet` (`face_detection_yunet_2023mar.onnx`, ~230 KB, **MIT**):
  detector facial + 5 landmarks (ojos, nariz, comisuras labiales) para nivelar
  automáticamente la línea interpupilar y recortar fotografías clínicas extraorales.
  Descarga a petición del usuario; no se incluye en el repo.
- **CLIP ViT-B/32 Vision INT8** — `Xenova/clip-vit-base-patch32` (`onnx/vision_model_int8.onnx`, ~88 MB, **MIT**):
  encoder visual zero-shot para clasificar y seleccionar automáticamente las 8 vistas
  clínicas ortodóncicas desde una carpeta de fotografías. Descarga a petición del
  usuario; no se incluye en el repo.

## Candidatos verificados en Hugging Face

| Modelo | Qué hace | Licencia | Notas |
|---|---|---|---|
| `cwlachap/hrnet-cephalometric-landmark-detection` | Landmarks cefalométricos laterales, HRNet-W32, dataset ISBI | MIT | 19 landmarks (CEPHA29 ya cubre con 29); alternativa de respaldo |
| `VBoussot/DentalSegmentator-KonfAI` | Segmentación CBCT/CT: maxilar, mandíbula, dientes sup/inf, canal mandibular (nnU-Net) | CC-BY-4.0 | El modelo dental más descargado del hub (~3.900). Candidato si OrthoCraft toca CBCT |
| `kartikbathla/ptv3-dental-landmark-detector` | Landmarks 3D en nubes de puntos dentales (Point Transformer v3) | CC BY-NC 4.0 | No comercial; exige crédito |
| `Tournesol-Saturday/railNet-tooth-segmentation-in-CBCT-image` | Segmentación de dientes en CBCT | Apache-2.0 | Chico (60 descargas); auditar antes de usar |
| Familia `lamm-mit/Cephalo-*` | VLM que lee la telerradiografía y redacta el análisis en texto (Phi-3 Vision, Llama-3.2-11B Vision, Idefics2) | Apache-2.0 | Alfa/beta; NO entrega coordenadas precisas; 4–12B, pesado para local. Posible capa de "comentario del análisis" |
| `promitbhattacharjee/dental-panoramic-xray-segmentation` | Segmentación de dientes en panorámica | sin declarar | 332 descargas; verificar licencia antes de cualquier uso |

## Datasets útiles (entrenar / validar)

- `YongchengYAO/Ceph-Biometrics-400` — 400 cefalogramas laterales con landmarks
  (paper de localización automática). **CC BY-NC 4.0**.
- `emad2001/DeLR-Cephalometric-ConvNeXtV2` — dataset cefalométrico.
- `healthcare-biomedical-ai/Orthodontic-Cephalometric-Measurement-and-Diagnostic-Consistency-Benchmark`
  — benchmark de consistencia de mediciones y diagnóstico.

## Features de WebCeph que NO son modelos (se programan, no se descargan)

Confirmado en dos pasadas: no existe modelo publicado para esto; es geometría
clásica sobre los landmarks:

- **Superposición automática** (incl. maxilar y mandíbula por separado y múltiple):
  registro/alineación por landmarks e ICP.
- **VTO/STO**: deformación del perfil guiada por landmarks y factores de tejido
  blando; salida en imagen/video.
- **Face Simulation**: morphing de la foto clínica anclado al perfil simulado.
- **Cefalometría PA/frontal con landmarks sugeridos**: sin modelo en el hub;
  habría que entrenar o marcar manual asistido.
- **Timelapse de progreso**: composición de imágenes/video, sin IA.

## Benchmark de features WebCeph (resumen)

Núcleo (plan gratuito): trazado automático IA, análisis cefalométricos varios,
Analysis/Measurement Wizards (análisis a medida del usuario), VTO/STO,
superposición automática, Face Simulation, Case Room + galería, reporte PDF.
Pagado (Plus US$9,99 / Premium US$14,99 / Elite US$19,99 al mes): timelapse,
landmarks extra, exportar coordenadas y movimientos a Excel, logo propio en el
PDF, comparación entre etapas, visores PA/frontal/lateral con guías (Premium+),
oclusograma y orden automático de fotos por IA (Elite).

---

## Anexo 2026-12-26 — Barrido exhaustivo de Hugging Face (vía Juanito)

Segundo barrido, esta vez exhaustivo vía la API pública del Hub (~100 términos,
937 repos únicos revisados). Solo se lista lo **verificado vía API** (id exacto,
licencia de la tarjeta/tags y archivos reales del repo). Nota de contexto:
OrthoCraft **no tiene módulo de radiografía panorámica/periapical** (su 2D es
solo cefalometría lateral); los hallazgos panorámicos serían módulo nuevo.

### Candidatos nuevos o recién verificados

| # | Modelo | Tarea → módulo | Formato | Licencia | Tamaño | Descargas |
|---|--------|---------------|---------|----------|--------|-----------|
| 1 | `Xenova/modnet` | Matting de retrato sin trimap → roadmap de fondo/alineación facial en Fotografía clínica | ONNX nativo (fp32 25,9 MB; quantizado 6,6 MB) | Apache-2.0 ✅ | 6,6–25,9 MB | 148.994 |
| 2 | `litert-community/MediaPipe-FaceLandmarker` | 468 landmarks faciales 3D + blendshapes → alineación facial / análisis de sonrisa (Fotografía). Complemento de YuNet (solo bbox + 5 pts) | `.task` MediaPipe (3,8 MB) — **no es ONNX suelto**: exige runtime MediaPipe/LiteRT, integración cara en Rust | Apache-2.0 ✅ | 3,8 MB | 35.043 |
| 3 | `ZhengPeng7/BiRefNet-matting` / `BiRefNet_HR-matting` | Matting de alta calidad (bordes/pelo) → Fotografía | Solo safetensors (885 / 445 MB) — exportable a ONNX (existen exports comunitarios) | MIT ✅ (tarjeta) | 445–885 MB | 51.410 / 45.963 |
| 4 | `MuhammadNabeelSh/cephalometry-landmarks` (mismo repo de CEPHA29) | **Nuevas variantes en el repo**: `landmarks-md19.int8.onnx`, `landmarks-md29.int8.onnx`, `landmarks-md29b.int8.onnx` → alternativas de landmarks cefalométricos listas para A/B contra CEPHA29 sin tocar inferencia | ONNX int8 nativo, 29,7 MB c/u (cepha29 fp32: 114 MB) | CC-BY-4.0 ✅ | 29,7 MB | — |
| 5 | `Waheed007/dental-teeth-yolo26s-seg` | Segmentación de instancias dentales **con numeración FDI 11–48** en panorámica (mAP50 0,94 en su test) → módulo nuevo Panorámica | ONNX nativo (fp32 41,9 MB; fp16 21,1 MB), entrada `[1,3,512,1024]` | ⚠️ **AGPL-3.0** (Ultralytics): no embeber sin revisión legal; referencia/evaluación interna sí | 21–42 MB | 175 |
| 6 | `vimassaru/teeth-seg-upernet-convnext-tiny` | Segmentación semántica por clase FDI en panorámica (mIoU 0,787) → módulo nuevo Panorámica | Safetensors (transformers), repo ~242 MB; sin ONNX (exportable) | MIT ✅ (tarjeta mínima auto-generada; dataset no documentado ⚠️) | no indicado | 23 |
| 7 | `liodon-ai/dental-panoramic-detector` | Detección YOLO11n en panorámica: caries, lesión periapical, impactado (mAP50 0,62; 9.928 imágenes DENTEX+OralXrays) → módulo nuevo Panorámica (screening) | ONNX nativo `best.onnx` 10,6 MB | ⚠️ **CC-BY-NC-4.0** — compatible con PolyForm NC actual; cierra uso comercial futuro | 10,6 MB | 456 |
| 8 | `kenantabak/yolo26s-dental-xray-pathology-detection-tr` | Detección panorámica 4 clases: caries, obturación, incluido, implante (mAP50 79,8%) → módulo nuevo Panorámica | ONNX nativo `best.onnx` 38,1 MB | CC-BY-4.0 ✅ en tarjeta, ⚠️ pero pesos Ultralytics (framework AGPL) — ambigüedad típica | 38,1 MB | 244 |
| 9 | `jonathandinu/face-parsing` | Parsing facial Segformer (piel, ojos, labios, boca, pelo…) → análisis de sonrisa/labios (Fotografía) | ONNX nativo (fp32 340 MB; quantizado 89,4 MB) | ⚠️ **Solo investigación/educación no comercial** (heredado de CelebAMask-HQ). El port `Xenova/face-parsing` (mismos ONNX) no declara licencia | 89–340 MB | 278.323 |
| 10 | `diarizeapp/ben2-matting-onnx` | BEN2, remoción de fondo → Fotografía | ONNX fp16, 211,6 MB | Apache-2.0 según tarjeta; re-verificar licencia upstream de BEN2 antes de integrar ⚠️ | 211,6 MB | 118 |
| 11 | `Bhess7/orthodontic-classifier` | ResNet18 que clasifica **fotos dentales** en 8 condiciones ortodóncicas (crossbite, crowding, deepbite, open bite, overbite, spacing, underbite, sin tratamiento); accuracy declarada 72,7% → Fotografía / triage. **Limítrofe**: dataset «custom» sin documentar | Solo `.pth` (44,8 MB); export trivial a ONNX (ResNet18) | MIT ✅ | 44,8 MB | 20 |
| 12 | `ZQL9711/RMBG-2-Matting` | RMBG-2.0 (BiRefNet de BRIA) → Fotografía | ONNX varios (fp16 513 MB, int8 366 MB…) | ⚠️ «other» = licencia BRIA RMBG-2.0: solo no comercial, acuerdo para comercial. Repo de 5,4 GB | 366–1.024 MB | 200 |
| 13 | `facebook/sapiens2-matting-1b` | Matting Sapiens 1B → Fotografía | Solo safetensors, 6,2 GB/archivo | ⚠️ «other» (investigación Meta, no comercial). **Descartable en la práctica** por tamaño en app desktop local | ~12,3 GB repo | 8.429 |

**Verificados del barrido anterior (sin cambios):** `VBoussot/DentalSegmentator-KonfAI`
(CC-BY-4.0, safetensors 123 MB, sin ONNX — sigue siendo EL candidato CBCT);
`cwlachap/hrnet-cephalometric-landmark-detection` (MIT, solo `.pth` 347 MB, sin ONNX);
`Tournesol-Saturday/railNet-tooth-segmentation-in-CBCT-image` (Apache-2.0, `.pth`;
repo inflado con CBCT de ejemplo de ~717 MB c/u); `kartikbathla/ptv3-dental-landmark-detector`
(CC-BY-NC-4.0, único de landmarks 3D en malla/puntos); `lamm-mit/Cephalo-*`
(Apache-2.0, VLM alpha/beta, sin coordenadas precisas).

**Descartados tras verificar:** pilotos ToothFairy sin tarjeta útil, U-Nets panorámicos
sin licencia declarada, segmentadores AGPL solo `.pt` sin métricas, decenas de
fine-tunes LLM «dental» (QA clínico, fuera de alcance) y clasificadores ViT sobre
datasets «teeth» sin procedencia.

### Categorías sin nada usable (huecos confirmados)

- **Segmentación de mallas STL / escaneos intraorales más allá de MeshSegNet: cero.**
  No existe en HF un segundo modelo publicado de segmentación de coronas en malla.
- **Landmarks 3D en malla / cefalometría 3D (Q3DC):** solo kartikbathla PTv3 (NC).
- **Cefalometría frontal/PA:** cero modelos. Solo lateral.
- **Cefalometría lateral más allá de HRNet:** nada nuevo con ONNX; solo CEPHA29
  (+ variantes md19/md29/md29b) y cwlachap (sin ONNX).
- **CBCT:** solo los 3 conocidos; nada independiente para canal mandibular/senos
  (DentalSegmentator ya incluye el canal).
- **Simulador de resultados / setup / alineadores por etapas:** cero. Seguirá
  siendo geometría programada.
- **Segmentación de dientes en foto intraoral:** casi vacío (un Keras sin tarjeta
  seria y el clasificador #11). No hay segmentador publicable.

### Top 3 a evaluar primero

1. **`Xenova/modnet`** — ítem explícito del roadmap (fondo en fotografía) con ONNX
   listo de 6,6 MB, Apache-2.0 y 149k descargas: integración casi gratis en el
   runtime ONNX existente.
2. **Variantes `md19`/`md29`/`md29b` de `MuhammadNabeelSh/cephalometry-landmarks`** —
   mismo pipeline y licencia que CEPHA29 ya integrado; A/B de una tarde.
3. **`VBoussot/DentalSegmentator-KonfAI`** — único candidato CBCT serio
   (CC-BY-4.0); trabajo previo: exportar de safetensors/KonfAI a ONNX.

### Nota de licencias

Cuidado con la «trampa Ultralytics»: varios YOLO dentales declaran CC-BY/MIT en
la tarjeta pero el framework es AGPL-3.0. Y con los matting «famosos» (RMBG-2.0,
Sapiens, face-parsing/CelebAMask): licencias de investigación/no comerciales —
calzan con el PolyForm NC actual, pero deben registrarse en NOTICE/SOURCES como
NC-only **antes** de cualquier integración, igual que se hizo con CEPHA29.
