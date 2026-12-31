# Golf Tracer

A desktop app, written in Rust, that adds a shot tracer to a golf video. Open a clip, and it finds the ball, detects the moment of impact, follows the flight, and draws the path. You can restyle the line while it plays, then export an MP4 with the original sound.

## Features

- **Automatic tracking:** no clicking on the ball or marking the impact frame.
- **Live preview:** play, scrub, step frame by frame, or slow down to 0.1×.
- **Adjustable tracer:** colour, width, glow, a circle around the ball, and a line that either grows with the ball or shows the whole path from impact.
- **MP4 export:** H.264 video at full resolution, with the original audio.
- **Command line mode:** trace a video without opening the window.

## Requirements

| Requirement | Notes |
|---|---|
| macOS | Developed on macOS. Linux and Windows are untested. |
| [Rust](https://rustup.rs) 1.96 or newer | |
| [FFmpeg](https://ffmpeg.org) | Both `ffmpeg` and `ffprobe`. Install with `brew install ffmpeg`. |
| Internet access for setup | To fetch crates, ONNX Runtime (during the first build) and the detector model. |

## Getting started

```sh
git clone -b rust-tracer https://github.com/99karan/shot_tracing.git
cd shot_tracing

# download the detector model (about 100 MB, checksum verified)
./scripts/download-model.sh

cargo run --release
```

The app still runs without the model, but it can then only search by ball colour (yellow or white), which is less reliable.

## Using the app

1. Drop a video onto the window, or press <kbd>⌘O</kbd>. Supported formats: `mp4`, `mov`, `m4v`, `avi`, `mkv`, `webm` and `mts`.
2. Wait while it reads the video and tracks the shot. Playback then starts just before impact.
3. Adjust the tracer in the side panel.
4. Press <kbd>⌘E</kbd> to export.

If a shot is missed, choose the ball's colour (yellow or white) in the side panel and press **Track again**.

| Key | Action |
|---|---|
| <kbd>Space</kbd> | Play or pause |
| <kbd>←</kbd> <kbd>→</kbd> | Step one frame |
| <kbd>Home</kbd> / <kbd>End</kbd> | Jump to the start or end |
| <kbd>⌘O</kbd> | Open a video |
| <kbd>⌘E</kbd> | Export the video |
| <kbd>Esc</kbd> | Cancel the current step |

### Command line

```sh
cargo run --release -- swing.mov              # writes swing_tracked.mp4 next to the input
cargo run --release -- swing.mov output.mp4   # or choose the output path
```

This uses the default tracer style. If no shot is found, it says so and still writes the video, without a tracer.

## Filming tips

- Film from behind or beside the golfer.
- Have the ball on the ground and in view before the swing.
- Keep the golfer in the picture.
- Use one shot per clip.
- A steady camera helps. Slight handheld shake is tolerated.

## How it works

1. **Prepare:** FFmpeg splits the video into full-size frames for tracking and smaller ones for playback.
2. **Find the ball at rest:** a [YOLOX-M](https://github.com/Megvii-BaseDetection/YOLOX) model finds the golfer, then looks for balls around their feet.
3. **Find impact:** each resting ball's appearance is compared with its spot in every frame. The hit is where it leaves and does not come back.
4. **Follow the flight:** a ball in the air is too small and blurred for the model, so it is followed using motion and colour, predicting where it should be in each new frame.
5. **Draw and export:** the path is smoothed into a curve, painted onto each frame, and encoded with FFmpeg.

If the model finds no shot, a colour-only search of the whole video is used instead.

## Project layout

| File | Purpose |
|---|---|
| [`src/main.rs`](src/main.rs) | Entry point and command line mode |
| [`src/app.rs`](src/app.rs) | The window, built with [egui](https://github.com/emilk/egui) |
| [`src/pipeline.rs`](src/pipeline.rs) | Prepare, track and export steps, run in the background |
| [`src/detector.rs`](src/detector.rs) | YOLOX inference through ONNX Runtime |
| [`src/ball.rs`](src/ball.rs) | Resting ball candidates and impact detection |
| [`src/track.rs`](src/track.rs) | Colour and motion detection, flight tracking |
| [`src/render.rs`](src/render.rs) | Tracer drawing |

## Development

```sh
cargo test
```

| Environment variable | Effect |
|---|---|
| `GOLF_TRACER_MODEL` | Path to the model file, if it is not in `models/` |
| `GOLF_DEBUG` | Print ball candidates, impact frames and tracked points |
| `GOLF_OPEN` | Open this video when the window starts |
| `GOLF_SCREENSHOT` | Save a screenshot of the window to this PNG path, then quit |

## Credits

The detector is YOLOX-M trained on COCO, released by Megvii under the Apache-2.0 licence. The model file is downloaded from their releases and is not stored in this repository.
