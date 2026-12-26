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
