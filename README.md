# Shot Tracing

Real-time golf ball tracking app with glowing trail graphics, camera streaming,
TFLite detection, and shot stats overlay.

## Implemented Features

- Real-time camera stream using `camera` package
- Detection pipeline on a dedicated Isolate using `tflite_flutter`
- Confidence threshold filtering (`>= 0.5`)
- Trail manager storing the latest 25 points
- Smooth trail interpolation and fading opacity
- Three-layer glowing trail painter (outer blur, middle glow, bright core)
- Bright ball marker at current detection
- Trail auto-clear when movement stops for 0.5s
- New trail starts per new shot
- Shot stats overlay:
	- Shot count
	- Current shot distance estimate
	- Last shot distance estimate
	- Event banners: `SHOT DETECTED`, `BALL STOPPED`
- Performance controls:
	- Detection on every 2nd frame
	- UI/trail redraw on display ticker (smooth updates)
- Lost-ball interpolation for short detection gaps

## Project Structure

```
lib/
	main.dart
	screens/
		camera_screen.dart
	services/
		ball_detector.dart
		trail_manager.dart
	painters/
		trail_painter.dart
		ball_painter.dart
	utils/
		image_utils.dart
		math_utils.dart
	models/
		ball_position.dart
		shot_data.dart
assets/
	models/
		golf_model.tflite
		README.md
tools/
	train_golf_model.py
	export_golf_model.py
```

## Step 1 - Environment Setup (Windows)

Run PowerShell as Administrator:

```powershell
winget install --id Git.Git -e --source winget
winget install --id Google.AndroidStudio -e --source winget
winget install --id Microsoft.OpenJDK.17 -e --source winget

mkdir C:\src
cd C:\src
git clone https://github.com/flutter/flutter.git -b stable

$env:Path += ";C:\src\flutter\bin"
setx PATH "$($env:PATH);C:\src\flutter\bin"
```

Open a new terminal:

```powershell
flutter --version
flutter doctor -v
flutter doctor --android-licenses
```

## Step 2 - Flutter Dependencies

In project root:

```bash
flutter pub get
```

Dependencies already configured in `pubspec.yaml`:

- `camera`
- `tflite_flutter`
- `image`
- `collection`

Android camera permission is set in:

- `android/app/src/main/AndroidManifest.xml`

iOS permission text is set in:

- `ios/Runner/Info.plist`

## Step 3 - Run App

List devices:

```bash
flutter devices
```

Run app on connected device:

```bash
flutter run
```

## Step 4 - Best Free Model Choice for Golf Ball

Recommended: fine-tuned **YOLOv8n** on a golf-ball dataset, then export to
TFLite.

Why: YOLOv8n gives a good speed/accuracy balance on mid-range phones and works
well with TFLite when input is reduced (e.g., 320).

### Install Python tooling

macOS/Linux:

```bash
python3 -m venv .venv
source .venv/bin/activate
pip install --upgrade pip
pip install ultralytics tensorflow
```

Windows PowerShell:

```powershell
py -m venv .venv
.venv\Scripts\Activate.ps1
python -m pip install --upgrade pip
pip install ultralytics tensorflow
```

### Train model (from dataset yaml)

```bash
python tools/train_golf_model.py --data datasets/golf_ball/data.yaml --epochs 120 --imgsz 640 --batch 16
```

### Export to TFLite and copy into assets

```bash
python tools/export_golf_model.py --weights runs/golf/yolov8n_golf_ball/weights/best.pt --imgsz 320
```

This writes the final model to:

```text
assets/models/golf_model.tflite
```

## Step 5 - Detection Pipeline Notes

Implemented in:

- `lib/services/ball_detector.dart`
- `lib/utils/image_utils.dart`

What happens per detection frame:

1. Camera frame is sent to detector isolate
2. YUV420/BGRA frame is converted and normalized
3. TFLite inference runs in isolate
4. YOLO output is parsed for class index `32` (`sports ball`)
5. If confidence < `0.5`, detection is ignored
6. Normalized point is rotated/mirrored for camera orientation

If model file is missing, fallback bright-ball tracker runs so app remains
functional while you prepare model weights.

## Step 6 - Trail Logic Notes

Implemented in:

- `lib/services/trail_manager.dart`

Behavior:

- Keeps latest 25 points
- Opacity ramps from oldest `0.0` to newest `1.0`
- Interpolates short detection gaps for smoother continuity
- Detects shot start from movement threshold
- Ends shot after 0.5s of no meaningful movement
- Clears trail at shot end

## Step 7 - Trail Rendering Notes

Implemented in:

- `lib/painters/trail_painter.dart`
- `lib/painters/ball_painter.dart`

Glow rendering layers:

1. Thick blurred outer glow (low alpha)
2. Medium glow line
3. Thin bright core line

Color used:

- `#FFD700` (bright yellow)

Smoothing:

- Path segments use `quadraticBezierTo`
- Input points are pre-smoothed by Catmull-Rom interpolation

## Step 8 - Full Pipeline Wiring

Implemented in:

- `lib/screens/camera_screen.dart`

Pipeline:

`Camera stream -> BallDetector (isolate) -> TrailManager -> CustomPainters`

UI stack:

- camera preview (bottom)
- glowing trail paint layer
- current ball paint layer
- stats + event overlays (top)

## Step 9 - Shot Stats Overlay

Overlay includes:

- `Shots: N`
- `Last shot distance: X m`
- `Current shot: X m`

Distance is estimated from trail arc-length:

```text
distance_meters = path_length_pixels * meters_per_pixel
```

Tune `metersPerPixel` in `TrailManager` for your physical setup.

## Step 10 - Performance Targets

Already applied:

- TFLite in background isolate
- Detection on every 2nd frame
- Smooth UI redraw via ticker
- FPS fallback: try 60, fallback to 30 if unsupported
- Resource disposal on exit

For slower devices:

1. Set detector `inputSize` from `320` to `256`
2. Lower camera `ResolutionPreset.high` to `ResolutionPreset.medium`
3. Keep detection interval at every 2nd or 3rd frame

## Step 11 - Golf Ball Detection Reliability Tips

For better small white ball detection:

1. Use high shutter speed (reduce motion blur)
2. Keep a static camera and fixed background
3. Add visual contrast behind flight path (darker net/backdrop)
4. Train with many tiny-ball samples and motion blur augmentation
5. Use region-of-interest cropping around likely launch zone
6. Keep ball centered horizontally when possible

When ball is lost mid-flight:

1. Interpolate for a short time window (already implemented)
2. Keep drawing predicted trail for ~250ms maximum
3. End shot only after stop timeout (already 500ms)
4. If false positives are frequent, raise confidence threshold to `0.6`

## Verification Commands

```bash
flutter analyze
flutter test
```

Both currently pass in this project.
