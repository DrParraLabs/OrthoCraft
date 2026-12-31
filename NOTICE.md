# NOTICE — Medical Disclaimer & Third-Party Attributions

## Medical Disclaimer

**OrthoCraft is NOT a medical device.**

- It has **no** regulatory clearance or certification (no CE mark, no FDA 510(k), no ISP/local health-authority approval).
- It is provided strictly for **research, educational, and non-commercial prototyping purposes**.
- **Do NOT use OrthoCraft for clinical diagnosis, treatment planning, or patient-care decisions** without independent verification by a qualified clinician using certified clinical instruments.
- All processing runs **100% locally on this machine**; OrthoCraft never uploads data to external servers. When a case is created for a patient, OrthoCraft stores that patient's records (visits, images, landmarks, calibrations, photo edits, and 3D metrics) in a local encrypted vault (`XChaCha20-Poly1305` + `Argon2id` + OS Keychain) on this computer's disk, including automatic saving of work in progress for the active patient. Legacy pre-encryption vaults are migrated to encrypted storage upon opening/saving with an explicit warning when unencrypted records or media are detected. No patient data leaves this machine.

## Third-Party Model & Dataset Attributions

- **CEPHA29 (`landmarks-cepha29.int8.onnx`)**: Optional external ONNX model downloaded on user request from Hugging Face (`MuhammadNabeelSh/cephalometry-landmarks`, HRNet-W32 trained on the Aariz CEPHA29 dataset). Licensed under **CC-BY-4.0**. Not bundled in this repository.
- **MeshSegNet-compatible ONNX models**: Optional user-supplied `.onnx` weights loaded locally at runtime via ONNX Runtime (`ort`). Original MeshSegNet reference code by Chunfeng Lian & Tai-Hsien Wu (MIT).
- **YuNet (`face_detection_yunet_2023mar.onnx`)**: Optional external ONNX face & 5-landmark detector downloaded on user request from Hugging Face (`opencv/face_detection_yunet`, OpenCV Zoo). Licensed under **MIT**. Used for non-destructive extraoral eye-line straightening and portrait cropping. Not bundled in this repository.
- **CLIP ViT-B/32 Vision INT8 (`vision_model_int8.onnx`)**: Optional external ONNX image encoder downloaded on user request from Hugging Face (`Xenova/clip-vit-base-patch32`, OpenAI CLIP ViT-B/32). Licensed under **MIT**. Used for local zero-shot classification of clinical orthodontic photographs into standard views. Not bundled in this repository.
- **MODNet Portrait Matting (`modnet_portrait_int8.onnx`)**: Optional external ONNX portrait segmentation model downloaded on user request from Hugging Face (`Xenova/modnet`, Ke et al. 2022). Licensed under **Apache-2.0**. Used for non-destructive uniform clinical studio backgrounds on extraoral portraits. Not bundled in this repository.
- **Dental Panoramic Detector (`dental-panoramic-detector.onnx`)**: Optional external ONNX YOLO11n screening model downloaded on user request from Hugging Face (`liodon-ai/dental-panoramic-detector`, trained on DENTEX + OralXrays for caries, periapical lesion, and impacted teeth screening). Licensed under **CC-BY-NC-4.0** (non-commercial research/educational use only). Not bundled in this repository.
- **3D Permanent Tooth Anatomical Atlas (Crown + Root Templates, `.glb`)**: Optional external 3D tooth meshes downloaded on user request via jsDelivr from `sameralseedbth-Dental/dental-3d-models` (v1), originally created by the **University of Dundee, School of Dentistry**. Licensed under **Creative Commons Attribution (CC BY)**. Used for crown-to-template 3D registration (`trimmed_icp`) to estimate anatomical root axes and visualize 3D roots in the alignment simulator. Not bundled in this repository.
- **Normative cephalometric data**: Published academic population references (Wang et al. 2023; Steiner 1953, 1959; Ricketts 1960, 1981; Björk & Jarabak), cited in `SOURCES.md` and `evidence.rs`.
