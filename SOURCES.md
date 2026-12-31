# SOURCES — Clinical, Geometric & ML Bibliography

Every default numerical constant and algorithm in OrthoCraft is traced to its primary published source.

## 1. Orthodontics (Models & Arch Analysis)

- **Bolton Analysis (Anterior 6: 77.2 ± 1.65%, Overall 12: 91.3 ± 1.91%)**
  - Bolton WA. *Disharmony in tooth size and its relation to the analysis and treatment of malocclusion*. Angle Orthod. 1958;28(3):113–130.
  - Bolton WA. *The clinical application of a tooth-size analysis*. Am J Orthod. 1962;48(7):504–529.
- **Mixed Dentition Space Prediction (Tanaka–Johnston, Moyers, Nance Leeway)**
  - Tanaka MM, Johnston LE. *The prediction of the size of unerupted canines and premolars in a contemporary orthodontic population*. J Am Dent Assoc. 1974;88(4):798–801.
  - Moyers RE. *Handbook of Orthodontics* (4th ed.). Year Book Medical Publishers; 1988. (Combined-sex prediction tables for `19.5–25.5 mm`, 50th/75th/85th percentiles).
  - Nance HN. *The limitations of orthodontic treatment. I. Mixed dentition diagnosis and treatment*. Am J Orthod Oral Surg. 1947;33(4):177–223. (Mean leeway space: `+0.9 mm` maxillary, `+1.7 mm` mandibular per side).
- **Arch Length Discrepancy / Crowding Severity Thresholds**
  - Proffit WR, Fields HW, Larson B, Sarver DM. *Contemporary Orthodontics* (6th ed.). Elsevier; 2019. (Mild: −1 to −4 mm; Moderate: −4 to −7 mm; Severe: < −7 mm).
- **Crown Tip, Torque & Root Axis Norms (3D Alignment Simulator)**
  - Andrews LF. *The six keys to normal occlusion*. Am J Orthod. 1972;62(3):296–309. (Normative mesiodistal angulation/tip and buccolingual inclination/torque for non-orthodontic normal dentition).
  - Nelson SJ. *Wheeler's Dental Anatomy, Physiology, and Occlusion* (10th ed.). Elsevier; 2015. (Mean anatomical root lengths per FDI tooth for estimated root apex projection).

## 2. 2D Cephalometry

- **Chilean-Latin Norms (`CL`)**
  - Wang, Quiroz, Velasco, Morales, Vicuña, Concha & Oyonarte. *Cephalometric characteristics in Chilean Latino population with normal occlusion and harmonic profiles in permanent dentition. A retrospective study*. Int J Morphol. 2023;41(4):1020–1026. (n = 72, ages 10–20: SNA 81.6 ± 3.6°, SNB 79.0 ± 3.4°, ANB 2.7 ± 1.9°, SN–GoGn 32.3 ± 4.4°, Facial Axis 90.7 ± 3.8°, U1–PP 112.9 ± 4.4°, L1–A-Pog 3.8 ± 1.8 mm).
  - Montt, Miquel & Oyonarte. *Características cefalométricas en jóvenes con oclusión normal y perfil armónico en población chilena*. Int J Morphol. 2015;33(1):237–244.
- **Steiner Analysis**
  - Steiner CC. *Cephalometrics for you and me*. Am J Orthod. 1953;39(10):729–755.
  - Steiner CC. *Cephalometrics in clinical practice*. Angle Orthod. 1959;29(1):8–29.
- **Ricketts Analysis**
  - Ricketts RM. *A foundation for cephalometric communication*. Am J Orthod. 1960;46(5):330–357.
  - Ricketts RM. *Perspectives in the clinical application of cephalometrics*. Angle Orthod. 1981;51(2):115–150.
- **Björk–Jarabak Polygon**
  - Jarabak JR, Fizzell JA. *Technique and Treatment with Light-Wire Edgewise Appliances* (2nd ed.). Mosby; 1972. (Saddle 123 ± 5°, Articular 143 ± 6°, Gonial 128 ± 7°, Sum 396 ± 6°).
- **McNamara Analysis (1984)**
  - McNamara JA Jr. *A method of cephalometric evaluation*. Am J Orthod. 1984;86(6):449–469. (`A–N perp.`, `Pog–N perp.`, `Co–A`, `Co–Gn`, `ANS–Me`).
- **Tweed Diagnostic Triangle & Wits Appraisal**
  - Tweed CH. *The Frankfort-Mandibular Incisor Angle (FMIA) in orthodontic diagnosis, treatment planning and prognosis*. Angle Orthod. 1954;24(3):121–169. (`FMA`, `IMPA`, `FMIA`).
  - Jacobson A. *The "Wits" appraisal of jaw disharmony*. Am J Orthod. 1975;67(2):125–138. (`AO–BO` projected onto occlusal plane).
- **Downs Analysis & Kim ODI / APDI**
  - Downs WB. *Variations in facial relationships: their significance in treatment and prognosis*. Am J Orthod. 1948;34(10):812–840. (Facial Angle `FH/N–Pog`, Y-Axis `FH/S–Gn`).
  - Kim YH. *Overbite depth indicator with particular reference to anterior open-bite*. Am J Orthod. 1974;65(6):586–611.
  - Kim YH, Vietas JJ. *Anteroposterior dysplasia indicator: an adjunct to cephalometric differential diagnosis*. Am J Orthod. 1978;73(6):619–633.

## 3. 3D Geometry & Mesh Registration

- **Ray-Triangle Intersection**
  - Möller T, Trumbore B. *Fast, minimum storage ray-triangle intersection*. Journal of Graphics Tools. 1997;2(1):21–28.
- **Closest Point on Triangle**
  - Ericson C. *Real-Time Collision Detection*. Morgan Kaufmann; 2004. Section 5.1.5.
- **Rigid 3D Point-Set Registration (Kabsch)**
  - Kabsch W. *A solution for the best rotation to relate two sets of vectors*. Acta Crystallogr A. 1976;32(5):922–923.
- **Trimmed ICP**
  - Chetverikov D, Svirko D, Stepanov D, Krsek P. *The Trimmed Iterative Closest Point algorithm*. ICPR 2002;3:545–548.
- **Curved Planar Reformation (CBCT Panoramic / CPR Design Reference)**
  - **DenCT** (web-based dental CBCT viewer, MIT License, Zoltán Dul). Referenced purely as a **methodological/design reference** (density-proportional slab sampling, MIP vs. Mean projection modes, heuristic radial bone-peak auto-arch estimation, arc-length resampled cross-section verification). All algorithms in `orthocraft-dicom` are independently implemented in Rust.

## 4. Optional External AI Models & Datasets

- **CEPHA29 (`landmarks-cepha29.int8.onnx`)**
  - Author: `MuhammadNabeelSh/cephalometry-landmarks` (Hugging Face), HRNet-W32 trained on Aariz CEPHA29. License: **CC-BY-4.0**.
- **MeshSegNet (3D Crown Segmentation Architecture)**
  - Lian C, Wang L, Wu TH, et al. *Deep Multi-Scale Mesh Feature Learning for Automated Labeling of Raw Dental Surfaces From 3D Intraoral Scanners*. IEEE Trans Med Imaging. 2020;39(7):2440–2450. Reference code: MIT.
- **YuNet (`face_detection_yunet_2023mar.onnx`)**
  - Author: `opencv/face_detection_yunet` (OpenCV Zoo / libfacedetection, Wu W, Peng H, Yu S. *YuNet: A Tiny Millisecond-level Face Detector*, Machine Intelligence Research 2023). License: **MIT**.
- **CLIP ViT-B/32 (`Xenova/clip-vit-base-patch32`, `vision_model_int8.onnx`)**
  - Radford A, Kim JW, Hallacy C, et al. *Learning Transferable Visual Models From Natural Language Supervision*. ICML 2021. ONNX INT8 export by `Xenova/clip-vit-base-patch32`. License: **MIT**.
- **MODNet Portrait Matting (`Xenova/modnet`, `model_quantized.onnx`)**
  - Ke Z, Sun J, Li K, Yan Q, Lau RWH. *MODNet: Real-Time Trimap-Free Portrait Matting via Objective Decomposition*. AAAI 2022. Quantized ONNX export by `Xenova/modnet` (~6.6 MB). License: **Apache-2.0**.
- **Dental Panoramic Detector (`liodon-ai/dental-panoramic-detector`, `best.onnx`)**
  - Author: `liodon-ai/dental-panoramic-detector` (Hugging Face), YOLO11n trained on DENTEX + OralXrays (9,928 panoramic radiographs: caries, periapical lesions, impacted teeth). License: **CC-BY-NC-4.0** (non-commercial use only).
- **3D Permanent Tooth Anatomical Atlas (`sameralseedbth-Dental/dental-3d-models@v1`)**
  - Author: **University of Dundee, School of Dentistry** (distributed as glTF/GLB via `sameralseedbth-Dental/dental-3d-models`). 14 permanent maxillary & mandibular crown+root anatomical meshes mirrored bilaterally for all 28 FDI permanent teeth. License: **CC BY (Creative Commons Attribution)**.
