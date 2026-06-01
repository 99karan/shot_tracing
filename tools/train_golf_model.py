#!/usr/bin/env python3
"""Train a YOLOv8 golf-ball detector from a dataset yaml file."""

from __future__ import annotations

import argparse
from pathlib import Path

import torch
from ultralytics import YOLO


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--data",
        required=True,
        help="Path to YOLO dataset yaml file.",
    )
    parser.add_argument(
        "--base-model",
        default="yolov8n.pt",
        help="Pretrained YOLO checkpoint to fine-tune.",
    )
    parser.add_argument(
        "--imgsz",
        type=int,
        default=640,
        help="Training image size.",
    )
    parser.add_argument(
        "--epochs",
        type=int,
        default=120,
        help="Number of training epochs.",
    )
    parser.add_argument(
        "--batch",
        type=int,
        default=16,
        help="Batch size.",
    )
    parser.add_argument(
        "--project",
        default="runs/golf",
        help="Output project directory.",
    )
    parser.add_argument(
        "--name",
        default="yolov8n_golf_ball",
        help="Run name under project directory.",
    )
    return parser.parse_args()


def main() -> None:
    args = parse_args()

    data_path = Path(args.data)
    if not data_path.exists():
        raise FileNotFoundError(f"Dataset yaml not found: {data_path}")

    model = None
    try:
        model = YOLO(args.base_model)
    except Exception as error:
        if args.base_model.endswith(".pt"):
            print(
                "Warning: could not load pretrained checkpoint "
                f"'{args.base_model}' ({error}). Falling back to yolov8n.yaml."
            )
            model = YOLO("yolov8n.yaml")
        else:
            raise

    model.train(
        data=str(data_path),
        imgsz=args.imgsz,
        epochs=args.epochs,
        batch=args.batch,
        project=args.project,
        name=args.name,
        device=0 if torch.cuda.is_available() else "cpu",
        workers=4,
        close_mosaic=15,
        hsv_h=0.005,
        hsv_s=0.4,
        hsv_v=0.25,
        scale=0.5,
        fliplr=0.2,
    )

    best_weights = Path(args.project) / args.name / "weights" / "best.pt"
    print(f"Training complete. Best weights: {best_weights}")


if __name__ == "__main__":
    main()
