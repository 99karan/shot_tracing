import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui';

class ImageUtils {
  const ImageUtils._();

  static Float32List yuv420ToNormalizedRgb({
    required int sourceWidth,
    required int sourceHeight,
    required int outputWidth,
    required int outputHeight,
    required Uint8List yPlane,
    required Uint8List uPlane,
    required Uint8List vPlane,
    required int yRowStride,
    required int uvRowStride,
    required int uvPixelStride,
  }) {
    final output = Float32List(outputWidth * outputHeight * 3);
    var outputIndex = 0;

    for (var y = 0; y < outputHeight; y++) {
      final sourceY = (y * sourceHeight ~/ outputHeight).clamp(
        0,
        sourceHeight - 1,
      );
      final yRow = sourceY * yRowStride;
      final uvRow = (sourceY >> 1) * uvRowStride;

      for (var x = 0; x < outputWidth; x++) {
        final sourceX = (x * sourceWidth ~/ outputWidth).clamp(
          0,
          sourceWidth - 1,
        );
        final yIndex = yRow + sourceX;
        final uvIndex = uvRow + ((sourceX >> 1) * uvPixelStride);

        final yp = yPlane[yIndex];
        final up = uPlane[uvIndex];
        final vp = vPlane[uvIndex];

        final c = yp - 16;
        final d = up - 128;
        final e = vp - 128;

        var r = (298 * c + 409 * e + 128) >> 8;
        var g = (298 * c - 100 * d - 208 * e + 128) >> 8;
        var b = (298 * c + 516 * d + 128) >> 8;

        if (r < 0) {
          r = 0;
        } else if (r > 255) {
          r = 255;
        }

        if (g < 0) {
          g = 0;
        } else if (g > 255) {
          g = 255;
        }

        if (b < 0) {
          b = 0;
        } else if (b > 255) {
          b = 255;
        }

        output[outputIndex++] = r / 255.0;
        output[outputIndex++] = g / 255.0;
        output[outputIndex++] = b / 255.0;
      }
    }

    return output;
  }

  static Float32List bgra8888ToNormalizedRgb({
    required int sourceWidth,
    required int sourceHeight,
    required int outputWidth,
    required int outputHeight,
    required Uint8List bgraPlane,
    required int bytesPerRow,
  }) {
    final output = Float32List(outputWidth * outputHeight * 3);
    var outputIndex = 0;

    for (var y = 0; y < outputHeight; y++) {
      final sourceY = (y * sourceHeight ~/ outputHeight).clamp(
        0,
        sourceHeight - 1,
      );
      final sourceRow = sourceY * bytesPerRow;

      for (var x = 0; x < outputWidth; x++) {
        final sourceX = (x * sourceWidth ~/ outputWidth).clamp(
          0,
          sourceWidth - 1,
        );
        final pixelIndex = sourceRow + (sourceX * 4);

        final b = bgraPlane[pixelIndex];
        final g = bgraPlane[pixelIndex + 1];
        final r = bgraPlane[pixelIndex + 2];

        output[outputIndex++] = r / 255.0;
        output[outputIndex++] = g / 255.0;
        output[outputIndex++] = b / 255.0;
      }
    }

    return output;
  }

  static Offset rotateAndMirrorNormalizedPoint({
    required Offset rawNormalizedPoint,
    required int sensorRotation,
    required bool isFrontCamera,
  }) {
    final x = rawNormalizedPoint.dx;
    final y = rawNormalizedPoint.dy;

    double rotatedX;
    double rotatedY;

    switch (sensorRotation % 360) {
      case 90:
        rotatedX = y;
        rotatedY = 1.0 - x;
      case 180:
        rotatedX = 1.0 - x;
        rotatedY = 1.0 - y;
      case 270:
        rotatedX = 1.0 - y;
        rotatedY = x;
      default:
        rotatedX = x;
        rotatedY = y;
    }

    if (isFrontCamera) {
      rotatedX = 1.0 - rotatedX;
    }

    return Offset(rotatedX.clamp(0.0, 1.0), rotatedY.clamp(0.0, 1.0));
  }

  static Size orientedImageSize({
    required int sourceWidth,
    required int sourceHeight,
    required int sensorRotation,
  }) {
    final normalizedRotation = sensorRotation % 360;
    if (normalizedRotation == 90 || normalizedRotation == 270) {
      return Size(sourceHeight.toDouble(), sourceWidth.toDouble());
    }
    return Size(sourceWidth.toDouble(), sourceHeight.toDouble());
  }

  static Offset mapNormalizedToCanvas({
    required Offset normalizedPoint,
    required Size sourceSize,
    required Size canvasSize,
  }) {
    final sourceX = normalizedPoint.dx.clamp(0.0, 1.0) * sourceSize.width;
    final sourceY = normalizedPoint.dy.clamp(0.0, 1.0) * sourceSize.height;

    final scale = math.max(
      canvasSize.width / sourceSize.width,
      canvasSize.height / sourceSize.height,
    );

    final scaledWidth = sourceSize.width * scale;
    final scaledHeight = sourceSize.height * scale;

    final dx = (canvasSize.width - scaledWidth) / 2;
    final dy = (canvasSize.height - scaledHeight) / 2;

    return Offset(sourceX * scale + dx, sourceY * scale + dy);
  }
}
