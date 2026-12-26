#!/usr/bin/env python3
"""Export Tai-Hsien/MeshSegNet (iMeshSegNet 17-class, MIT) checkpoint to ONNX for OrthoCraft.

Usage:
    git clone https://github.com/Tai-Hsien/MeshSegNet.git /tmp/MeshSegNet
    python3 scripts/export_imeshsegnet_onnx.py \
        --repo /tmp/MeshSegNet \
        --checkpoint /tmp/MeshSegNet/checkpoints/iMeshSegNet_17_classes_teeth3ds.tar \
        --output imeshsegnet_17.onnx
"""
import argparse
import sys
from pathlib import Path

import torch


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", required=True, help="Path to cloned Tai-Hsien/MeshSegNet repo")
    parser.add_argument("--checkpoint", required=True, help="Path to .tar checkpoint")
    parser.add_argument("--output", default="imeshsegnet_17.onnx", help="Output ONNX path")
    parser.add_argument("--num-cells", type=int, default=10000, help="Dummy face count for export")
    args = parser.parse_args()

    sys.path.insert(0, str(Path(args.repo).resolve()))
    from meshsegnet.imeshsegnet import iMeshSegNet  # type: ignore

    model = iMeshSegNet(num_classes=17, num_channels=15, with_dropout=False)
    ckpt = torch.load(args.checkpoint, map_location="cpu", weights_only=False)
    state_dict = ckpt.get("model_state_dict", ckpt)
    model.load_state_dict(state_dict, strict=False)
    model.eval()

    dummy = torch.randn(1, 15, args.num_cells, dtype=torch.float32)
    torch.onnx.export(
        model,
        dummy,
        args.output,
        input_names=["features"],
        output_names=["probs"],
        dynamic_axes={"features": {2: "num_faces"}, "probs": {1: "num_faces"}},
        opset_version=18,
        external_data=False,
    )
    print(f"Exported {args.output} successfully.")


if __name__ == "__main__":
    main()
