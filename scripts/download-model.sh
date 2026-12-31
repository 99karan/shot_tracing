#!/bin/sh
# Downloads the ball/person detector used by Golf Tracer:
# YOLOX-M trained on COCO (Apache-2.0, https://github.com/Megvii-BaseDetection/YOLOX).
set -eu
cd "$(dirname "$0")/.."
mkdir -p models
out=models/yolox_m.onnx
url=https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_m.onnx
sha=21ff6cfdeb53b013bac2249599e55f00bff3cfdfdab37ed7a4620818c1d15b3f
if [ ! -f "$out" ]; then
    echo "Downloading $url"
    curl -fL --progress-bar -o "$out.part" "$url"
    mv "$out.part" "$out"
fi
echo "$sha  $out" | shasum -a 256 -c -
