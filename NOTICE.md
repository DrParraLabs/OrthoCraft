# NOTICE — Medical Disclaimer & Third-Party Attributions

## Medical Disclaimer

**OrthoCraft is NOT a medical device.**

- It has **no** regulatory clearance or certification (no CE mark, no FDA 510(k), no ISP/local health-authority approval).
- It is provided strictly for **research, educational, and non-commercial prototyping purposes**.
- **Do NOT use OrthoCraft for clinical diagnosis, treatment planning, or patient-care decisions** without independent verification by a qualified clinician using certified clinical instruments.
- By default, all processing runs **100% locally in memory**; OrthoCraft does not upload data to external servers or persist patient records to disk.

## Third-Party Model & Dataset Attributions

- **CEPHA29 (`landmarks-cepha29.int8.onnx`)**: Optional external ONNX model downloaded on user request from Hugging Face (`MuhammadNabeelSh/cephalometry-landmarks`, HRNet-W32 trained on the Aariz CEPHA29 dataset). Licensed under **CC-BY-4.0**. Not bundled in this repository.
- **MeshSegNet-compatible ONNX models**: Optional user-supplied `.onnx` weights loaded locally at runtime via ONNX Runtime (`ort`). Original MeshSegNet reference code by Chunfeng Lian & Tai-Hsien Wu (MIT).
- **Normative cephalometric data**: Published academic population references (Wang et al. 2023; Steiner 1953, 1959; Ricketts 1960, 1981; Björk & Jarabak), cited in `SOURCES.md` and `evidence.rs`.
