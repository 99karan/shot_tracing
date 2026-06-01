import 'dart:async';
import 'dart:io';
import 'dart:isolate';
import 'dart:math' as math;
import 'dart:typed_data';

import 'package:camera/camera.dart';
import 'package:flutter/services.dart';
import 'package:tflite_flutter/tflite_flutter.dart';

import '../utils/image_utils.dart';

class DetectionResult {
  const DetectionResult({
    required this.normalizedCenter,
    required this.confidence,
  });

  final Offset normalizedCenter;
  final double confidence;
}

class BallDetector {
  BallDetector({
    this.modelAssetPath = 'assets/models/golf_model.tflite',
    this.inputSize = 320,
    this.confidenceThreshold = 0.5,
    this.sportsBallClassIndex = 32,
  });

  final String modelAssetPath;
  final int inputSize;
  final double confidenceThreshold;
  final int sportsBallClassIndex;

  Isolate? _isolate;
  SendPort? _commandPort;

  bool _initialized = false;
  bool _modelLoaded = false;

  bool get isModelLoaded => _modelLoaded;

  Future<void> initialize() async {
    if (_initialized) {
      return;
    }

    final modelPath = await _extractModelToTempFile(modelAssetPath);

    final bootstrapPort = ReceivePort();
    _isolate = await Isolate.spawn<Map<String, dynamic>>(
      _detectorIsolateEntry,
      <String, dynamic>{
        'bootstrapPort': bootstrapPort.sendPort,
        'modelPath': modelPath,
        'inputSize': inputSize,
        'confidenceThreshold': confidenceThreshold,
        'classIndex': sportsBallClassIndex,
      },
    );

    _commandPort = await bootstrapPort.first as SendPort;
    bootstrapPort.close();

    final readyPort = ReceivePort();
    _commandPort!.send(<String, dynamic>{
      'type': 'ready',
      'replyTo': readyPort.sendPort,
    });

    final readyMessage = await readyPort.first as Map<dynamic, dynamic>;
    readyPort.close();

    _modelLoaded = readyMessage['modelLoaded'] == true;
    _initialized = true;
  }

  Future<DetectionResult?> detectFrame(
    CameraImage image, {
    required bool isFrontCamera,
    required int sensorOrientation,
  }) async {
    if (!_initialized || _commandPort == null || image.planes.isEmpty) {
      return null;
    }

    final format = image.format.group;
    if (format != ImageFormatGroup.yuv420 &&
        format != ImageFormatGroup.bgra8888) {
      return null;
    }

    final responsePort = ReceivePort();

    _commandPort!.send(<String, dynamic>{
      'type': 'detect',
      'replyTo': responsePort.sendPort,
      'format': format.name,
      'width': image.width,
      'height': image.height,
      'sensorRotation': sensorOrientation,
      'isFrontCamera': isFrontCamera,
      'plane0': image.planes[0].bytes,
      'plane0RowStride': image.planes[0].bytesPerRow,
      'plane1': image.planes.length > 1 ? image.planes[1].bytes : Uint8List(0),
      'plane1RowStride': image.planes.length > 1
          ? image.planes[1].bytesPerRow
          : 0,
      'plane1PixelStride': image.planes.length > 1
          ? (image.planes[1].bytesPerPixel ?? 1)
          : 1,
      'plane2': image.planes.length > 2 ? image.planes[2].bytes : Uint8List(0),
    });

    dynamic response;
    try {
      response = await responsePort.first.timeout(
        const Duration(milliseconds: 220),
      );
    } on TimeoutException {
      responsePort.close();
      return null;
    }

    responsePort.close();

    if (response is! Map<dynamic, dynamic> || response['found'] != true) {
      return null;
    }

    return DetectionResult(
      normalizedCenter: Offset(
        (response['x'] as num).toDouble(),
        (response['y'] as num).toDouble(),
      ),
      confidence: (response['score'] as num).toDouble(),
    );
  }

  Future<void> dispose() async {
    if (_commandPort != null) {
      _commandPort!.send(<String, dynamic>{'type': 'close'});
    }

    _isolate?.kill(priority: Isolate.immediate);
    _isolate = null;
    _commandPort = null;
    _initialized = false;
  }

  Future<String?> _extractModelToTempFile(String assetPath) async {
    try {
      final modelBytes = await rootBundle.load(assetPath);
      final modelFile = File(
        '${Directory.systemTemp.path}/shot_tracing_golf_model.tflite',
      );
      await modelFile.writeAsBytes(
        modelBytes.buffer.asUint8List(),
        flush: true,
      );
      return modelFile.path;
    } catch (_) {
      return null;
    }
  }
}

void _detectorIsolateEntry(Map<String, dynamic> config) async {
  final bootstrapPort = config['bootstrapPort'] as SendPort;
  final modelPath = config['modelPath'] as String?;
  final inputSize = config['inputSize'] as int;
  final confidenceThreshold = (config['confidenceThreshold'] as num).toDouble();
  final classIndex = config['classIndex'] as int;

  Interpreter? interpreter;
  List<int>? outputShape;

  if (modelPath != null && File(modelPath).existsSync()) {
    try {
      final options = InterpreterOptions()..threads = 2;
      interpreter = Interpreter.fromFile(File(modelPath), options: options);
      outputShape = interpreter.getOutputTensor(0).shape;
    } catch (_) {
      interpreter = null;
      outputShape = null;
    }
  }

  final commandPort = ReceivePort();
  bootstrapPort.send(commandPort.sendPort);

  await for (final dynamic rawMessage in commandPort) {
    if (rawMessage is! Map<dynamic, dynamic>) {
      continue;
    }

    final type = rawMessage['type'];

    if (type == 'close') {
      interpreter?.close();
      commandPort.close();
      break;
    }

    final replyTo = rawMessage['replyTo'] as SendPort?;

    if (type == 'ready') {
      replyTo?.send(<String, dynamic>{'modelLoaded': interpreter != null});
      continue;
    }

    if (type != 'detect' || replyTo == null) {
      continue;
    }

    final format =
        (rawMessage['format'] as String?) ?? ImageFormatGroup.yuv420.name;
    final width = rawMessage['width'] as int;
    final height = rawMessage['height'] as int;
    final sensorRotation = (rawMessage['sensorRotation'] as int?) ?? 0;
    final isFrontCamera = rawMessage['isFrontCamera'] == true;

    final plane0 = rawMessage['plane0'] as Uint8List;
    final plane0RowStride = rawMessage['plane0RowStride'] as int;

    final Float32List inputTensor;
    Map<String, dynamic>? candidate;

    if (format == ImageFormatGroup.bgra8888.name || format == 'bgra8888') {
      inputTensor = ImageUtils.bgra8888ToNormalizedRgb(
        sourceWidth: width,
        sourceHeight: height,
        outputWidth: inputSize,
        outputHeight: inputSize,
        bgraPlane: plane0,
        bytesPerRow: plane0RowStride,
      );

      if (interpreter != null && outputShape != null) {
        candidate = _runModelInference(
          interpreter: interpreter,
          outputShape: outputShape,
          inputTensor: inputTensor,
          inputSize: inputSize,
          classIndex: classIndex,
          confidenceThreshold: confidenceThreshold,
        );
      }

      candidate ??= _fallbackFromBgra(
        bgraPlane: plane0,
        width: width,
        height: height,
        bytesPerRow: plane0RowStride,
      );
    } else {
      final plane1 = rawMessage['plane1'] as Uint8List;
      final plane2 = rawMessage['plane2'] as Uint8List;
      final plane1RowStride = rawMessage['plane1RowStride'] as int;
      final plane1PixelStride = rawMessage['plane1PixelStride'] as int;

      inputTensor = ImageUtils.yuv420ToNormalizedRgb(
        sourceWidth: width,
        sourceHeight: height,
        outputWidth: inputSize,
        outputHeight: inputSize,
        yPlane: plane0,
        uPlane: plane1,
        vPlane: plane2,
        yRowStride: plane0RowStride,
        uvRowStride: plane1RowStride,
        uvPixelStride: plane1PixelStride,
      );

      if (interpreter != null && outputShape != null) {
        candidate = _runModelInference(
          interpreter: interpreter,
          outputShape: outputShape,
          inputTensor: inputTensor,
          inputSize: inputSize,
          classIndex: classIndex,
          confidenceThreshold: confidenceThreshold,
        );
      }

      candidate ??= _fallbackFromYPlane(
        yPlane: plane0,
        width: width,
        height: height,
        rowStride: plane0RowStride,
      );
    }

    if (candidate == null ||
        (candidate['score'] as double) < confidenceThreshold) {
      replyTo.send(<String, dynamic>{'found': false});
      continue;
    }

    final rotatedPoint = ImageUtils.rotateAndMirrorNormalizedPoint(
      rawNormalizedPoint: Offset(
        candidate['x'] as double,
        candidate['y'] as double,
      ),
      sensorRotation: sensorRotation,
      isFrontCamera: isFrontCamera,
    );

    replyTo.send(<String, dynamic>{
      'found': true,
      'x': rotatedPoint.dx,
      'y': rotatedPoint.dy,
      'score': candidate['score'],
    });
  }
}

Map<String, dynamic>? _runModelInference({
  required Interpreter interpreter,
  required List<int> outputShape,
  required Float32List inputTensor,
  required int inputSize,
  required int classIndex,
  required double confidenceThreshold,
}) {
  final outputLength = outputShape.fold<int>(
    1,
    (product, value) => product * value,
  );
  final outputTensor = Float32List(outputLength);

  interpreter.run(inputTensor, outputTensor);

  return _parseYoloOutput(
    output: outputTensor,
    shape: outputShape,
    classIndex: classIndex,
    confidenceThreshold: confidenceThreshold,
    inputSize: inputSize,
  );
}

Map<String, dynamic>? _parseYoloOutput({
  required Float32List output,
  required List<int> shape,
  required int classIndex,
  required double confidenceThreshold,
  required int inputSize,
}) {
  if (shape.length != 3) {
    return null;
  }

  final secondDim = shape[1];
  final thirdDim = shape[2];

  if (thirdDim == 6) {
    return _parseNmsRows(
      output: output,
      rows: secondDim,
      channels: thirdDim,
      classIndex: classIndex,
      confidenceThreshold: confidenceThreshold,
      inputSize: inputSize,
    );
  }

  final channelsFirst = secondDim <= 256;
  final boxes = channelsFirst ? thirdDim : secondDim;
  final channels = channelsFirst ? secondDim : thirdDim;

  if (channels < 6) {
    return null;
  }

  final classStart = channels >= 84 ? channels - 80 : 4;
  final classChannel = classStart + classIndex;
  if (classChannel >= channels) {
    return null;
  }

  final objectnessChannel = classStart == 5 ? 4 : -1;

  var bestScore = 0.0;
  var bestCx = 0.0;
  var bestCy = 0.0;
  var bestW = 0.0;
  var bestH = 0.0;

  for (var box = 0; box < boxes; box++) {
    final cx = _valueAt(
      output,
      channelsFirst: channelsFirst,
      boxes: boxes,
      channels: channels,
      box: box,
      channel: 0,
    );
    final cy = _valueAt(
      output,
      channelsFirst: channelsFirst,
      boxes: boxes,
      channels: channels,
      box: box,
      channel: 1,
    );
    final w = _valueAt(
      output,
      channelsFirst: channelsFirst,
      boxes: boxes,
      channels: channels,
      box: box,
      channel: 2,
    );
    final h = _valueAt(
      output,
      channelsFirst: channelsFirst,
      boxes: boxes,
      channels: channels,
      box: box,
      channel: 3,
    );

    final classLogit = _valueAt(
      output,
      channelsFirst: channelsFirst,
      boxes: boxes,
      channels: channels,
      box: box,
      channel: classChannel,
    );

    final classConfidence = _probability(classLogit);

    final objectness = objectnessChannel == -1
        ? 1.0
        : _probability(
            _valueAt(
              output,
              channelsFirst: channelsFirst,
              boxes: boxes,
              channels: channels,
              box: box,
              channel: objectnessChannel,
            ),
          );

    final score = classConfidence * objectness;
    if (score < confidenceThreshold || score <= bestScore) {
      continue;
    }

    bestScore = score;
    bestCx = cx;
    bestCy = cy;
    bestW = w;
    bestH = h;
  }

  if (bestScore < confidenceThreshold) {
    return null;
  }

  final normalizedCx = _normalizeCoordinate(bestCx, inputSize).clamp(0.0, 1.0);
  final normalizedCy = _normalizeCoordinate(bestCy, inputSize).clamp(0.0, 1.0);
  final normalizedW = _normalizeSize(bestW, inputSize).clamp(0.0, 1.0);
  final normalizedH = _normalizeSize(bestH, inputSize).clamp(0.0, 1.0);

  final area = normalizedW * normalizedH;
  if (area > 0.35 || area < 0.00002) {
    return null;
  }

  return <String, dynamic>{
    'x': normalizedCx,
    'y': normalizedCy,
    'score': bestScore,
  };
}

Map<String, dynamic>? _parseNmsRows({
  required Float32List output,
  required int rows,
  required int channels,
  required int classIndex,
  required double confidenceThreshold,
  required int inputSize,
}) {
  var bestScore = 0.0;
  var bestCenterX = 0.0;
  var bestCenterY = 0.0;

  for (var row = 0; row < rows; row++) {
    final index = row * channels;

    final x1 = output[index];
    final y1 = output[index + 1];
    final x2 = output[index + 2];
    final y2 = output[index + 3];
    final score = _probability(output[index + 4]);
    final detectedClass = output[index + 5].round();

    if (detectedClass != classIndex ||
        score < confidenceThreshold ||
        score <= bestScore) {
      continue;
    }

    bestScore = score;
    bestCenterX = (x1 + x2) * 0.5;
    bestCenterY = (y1 + y2) * 0.5;
  }

  if (bestScore < confidenceThreshold) {
    return null;
  }

  return <String, dynamic>{
    'x': _normalizeCoordinate(bestCenterX, inputSize).clamp(0.0, 1.0),
    'y': _normalizeCoordinate(bestCenterY, inputSize).clamp(0.0, 1.0),
    'score': bestScore,
  };
}

Map<String, dynamic>? _fallbackFromYPlane({
  required Uint8List yPlane,
  required int width,
  required int height,
  required int rowStride,
}) {
  var bestLuma = 0;
  var bestX = -1;
  var bestY = -1;

  for (var y = 0; y < height; y += 3) {
    final rowIndex = y * rowStride;

    for (var x = 0; x < width; x += 3) {
      final luma = yPlane[rowIndex + x];
      if (luma > bestLuma) {
        bestLuma = luma;
        bestX = x;
        bestY = y;
      }
    }
  }

  if (bestLuma < 225 || bestX < 0 || bestY < 0) {
    return null;
  }

  final confidence = ((bestLuma - 210) / 45.0).clamp(0.0, 1.0);

  return <String, dynamic>{
    'x': bestX / width,
    'y': bestY / height,
    'score': confidence,
  };
}

Map<String, dynamic>? _fallbackFromBgra({
  required Uint8List bgraPlane,
  required int width,
  required int height,
  required int bytesPerRow,
}) {
  var bestScore = 0.0;
  var bestX = -1;
  var bestY = -1;

  for (var y = 0; y < height; y += 3) {
    final rowIndex = y * bytesPerRow;

    for (var x = 0; x < width; x += 3) {
      final pixelIndex = rowIndex + (x * 4);
      final b = bgraPlane[pixelIndex].toDouble();
      final g = bgraPlane[pixelIndex + 1].toDouble();
      final r = bgraPlane[pixelIndex + 2].toDouble();

      final brightness = (r + g + b) / 3.0;
      final chromaDelta = (r - g).abs() + (g - b).abs() + (r - b).abs();

      final whitenessScore = brightness - (chromaDelta * 0.45);
      if (whitenessScore > bestScore) {
        bestScore = whitenessScore;
        bestX = x;
        bestY = y;
      }
    }
  }

  if (bestScore < 185 || bestX < 0 || bestY < 0) {
    return null;
  }

  final confidence = ((bestScore - 170) / 65.0).clamp(0.0, 1.0);

  return <String, dynamic>{
    'x': bestX / width,
    'y': bestY / height,
    'score': confidence,
  };
}

double _valueAt(
  Float32List output, {
  required bool channelsFirst,
  required int boxes,
  required int channels,
  required int box,
  required int channel,
}) {
  if (channelsFirst) {
    return output[(channel * boxes) + box];
  }

  return output[(box * channels) + channel];
}

double _probability(double value) {
  if (value >= 0 && value <= 1) {
    return value;
  }

  if (value > 20) {
    return 1;
  }

  if (value < -20) {
    return 0;
  }

  return 1.0 / (1.0 + math.exp(-value));
}

double _normalizeCoordinate(double value, int inputSize) {
  if (value > 1.5 || value < -0.5) {
    return value / inputSize;
  }
  return value;
}

double _normalizeSize(double value, int inputSize) {
  if (value > 1.5) {
    return value / inputSize;
  }
  return value;
}
