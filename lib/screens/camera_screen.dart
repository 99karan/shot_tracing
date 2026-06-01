import 'dart:math' as math;

import 'package:camera/camera.dart';
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';

import '../models/shot_data.dart';
import '../painters/ball_painter.dart';
import '../painters/trail_painter.dart';
import '../services/ball_detector.dart';
import '../services/trail_manager.dart';
import '../utils/image_utils.dart';

class CameraScreen extends StatefulWidget {
  const CameraScreen({required this.cameras, super.key});

  final List<CameraDescription> cameras;

  @override
  State<CameraScreen> createState() => _CameraScreenState();
}

class _CameraScreenState extends State<CameraScreen>
    with SingleTickerProviderStateMixin, WidgetsBindingObserver {
  CameraController? _cameraController;
  CameraDescription? _activeCamera;

  late final BallDetector _ballDetector;
  final TrailManager _trailManager = TrailManager(maxTrailPoints: 25);

  late final Ticker _ticker;

  bool _cameraReady = false;
  bool _detectorReady = false;
  bool _isProcessingFrame = false;
  bool _isInitializingPipeline = false;
  bool _detectorInitialized = false;
  bool _isRecoveringCamera = false;
  bool _demoMode = false;

  int _frameCount = 0;
  int _targetPreviewFps = 30;

  String _detectorLabel = 'Initializing detector...';
  Size _overlaySize = Size.zero;
  DateTime? _streamStartedAt;
  DateTime? _lastFrameAt;
  DateTime? _lastRecoveryAttemptAt;
  DateTime? _demoStartedAt;
  DateTime? _lastDemoEmissionAt;

  static const Duration _demoEmitInterval = Duration(milliseconds: 33);
  static const Duration _demoMoveDuration = Duration(milliseconds: 900);
  static const Duration _demoHoldDuration = Duration(milliseconds: 700);
  static const Duration _demoIdleDuration = Duration(milliseconds: 900);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);

    _ballDetector = BallDetector();
    _ticker = createTicker(_onTick)..start();

    _initializePipeline();
  }

  Future<void> _initializePipeline() async {
    if (_isInitializingPipeline) {
      return;
    }

    if (widget.cameras.isEmpty) {
      if (mounted) {
        setState(() {
          _detectorLabel = 'No camera found on this device.';
        });
      }
      return;
    }

    _isInitializingPipeline = true;

    try {
      await _initializeCamera();

      if (!_detectorInitialized) {
        await _ballDetector.initialize();
        _detectorInitialized = true;
      }

      _detectorReady = true;
      _detectorLabel = _ballDetector.isModelLoaded
          ? 'YOLOv8 TFLite model active'
          : 'Model missing: using bright-ball fallback tracker';

      await _startImageStream();

      if (mounted) {
        setState(() {});
      }
    } catch (error) {
      _cameraReady = false;
      if (mounted) {
        setState(() {
          _detectorLabel = _buildStartupErrorMessage(error);
        });
      }
    } finally {
      _isInitializingPipeline = false;
    }
  }

  String _buildStartupErrorMessage(Object error) {
    final errorText = error.toString();
    final normalized = errorText.toLowerCase();

    if (normalized.contains('in use') ||
        normalized.contains('camera is being used') ||
        normalized.contains('max cameras in use') ||
        normalized.contains('camera unavailable')) {
      return 'Camera busy in another app. Close other camera apps and tap Retry Camera.';
    }

    if (normalized.contains('accessdenied') ||
        normalized.contains('permission')) {
      return 'Camera permission denied. Enable camera access in system settings.';
    }

    if (normalized.contains('unsupportedoperationexception')) {
      return 'Camera mode unsupported on this device. Retrying with safe settings failed.';
    }

    return 'Startup error: $errorText';
  }

  Future<void> _initializeCamera() async {
    final backCamera = widget.cameras.firstWhere(
      (camera) => camera.lensDirection == CameraLensDirection.back,
      orElse: () => widget.cameras.first,
    );

    _activeCamera = backCamera;

    CameraController buildController({
      required ResolutionPreset resolutionPreset,
    }) {
      return CameraController(backCamera, resolutionPreset, enableAudio: false);
    }

    final attempts = <ResolutionPreset>[
      ResolutionPreset.medium,
      ResolutionPreset.high,
      ResolutionPreset.low,
    ];

    CameraException? lastCameraException;

    for (final attempt in attempts) {
      try {
        final controller = buildController(resolutionPreset: attempt);

        await controller.initialize();
        _cameraController = controller;
        _targetPreviewFps = 30;
        _cameraReady = true;
        break;
      } on CameraException catch (error) {
        lastCameraException = error;
      }
    }

    if (!_cameraReady || _cameraController == null) {
      throw lastCameraException ??
          CameraException(
            'CameraInitFailed',
            'Failed to initialize camera for all fallback configurations.',
          );
    }

    try {
      await _cameraController?.setFocusMode(FocusMode.auto);
      await _cameraController?.setExposureMode(ExposureMode.auto);
    } catch (_) {
      // Some camera drivers do not allow these controls in stream mode.
    }

    if (_cameraController!.value.hasError) {
      _detectorLabel =
          'Camera error: ${_cameraController!.value.errorDescription ?? 'unknown'}';
    }
  }

  Future<void> _startImageStream() async {
    final controller = _cameraController;
    if (controller == null || !controller.value.isInitialized) {
      return;
    }

    if (controller.value.isStreamingImages) {
      return;
    }

    try {
      await controller.startImageStream(_onCameraImage);
      _streamStartedAt = DateTime.now();
      _lastFrameAt = null;
    } catch (error) {
      _detectorLabel = 'Preview only: image stream failed ($error)';
    }
  }

  Future<void> _disposeCameraController() async {
    final controller = _cameraController;
    if (controller == null) {
      return;
    }

    try {
      if (controller.value.isStreamingImages) {
        await controller.stopImageStream();
      }
    } catch (_) {
      // Ignore stream-stop errors during lifecycle transitions.
    }

    await controller.dispose();
    _cameraController = null;
    _cameraReady = false;
    _isProcessingFrame = false;
    _streamStartedAt = null;
    _lastFrameAt = null;
  }

  Future<void> _recoverCameraStream() async {
    if (_isRecoveringCamera || !mounted) {
      return;
    }

    _isRecoveringCamera = true;
    _lastRecoveryAttemptAt = DateTime.now();

    if (mounted) {
      setState(() {
        _detectorLabel =
            'Camera stream stalled. Retrying... (close other camera apps if open)';
      });
    }

    try {
      await _disposeCameraController();
      await _initializePipeline();
    } finally {
      _isRecoveringCamera = false;
    }
  }

  void _monitorStreamHealth() {
    final controller = _cameraController;
    if (controller == null ||
        !controller.value.isInitialized ||
        !controller.value.isStreamingImages) {
      return;
    }

    final now = DateTime.now();
    final streamStartedAt = _streamStartedAt;
    if (streamStartedAt == null) {
      return;
    }

    final timeSinceStreamStart = now.difference(streamStartedAt);
    final timeSinceLastFrame = _lastFrameAt == null
        ? timeSinceStreamStart
        : now.difference(_lastFrameAt!);

    final recentlyRetried =
        _lastRecoveryAttemptAt != null &&
        now.difference(_lastRecoveryAttemptAt!) < const Duration(seconds: 5);

    if (timeSinceStreamStart > const Duration(seconds: 3) &&
        timeSinceLastFrame > const Duration(seconds: 3) &&
        !recentlyRetried) {
      _recoverCameraStream();
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (!mounted) {
      return;
    }

    if (state == AppLifecycleState.inactive ||
        state == AppLifecycleState.paused ||
        state == AppLifecycleState.detached) {
      _disposeCameraController();
      return;
    }

    if (state == AppLifecycleState.resumed) {
      _initializePipeline();
    }
  }

  Future<void> _onCameraImage(CameraImage image) async {
    if (!_cameraReady ||
        !_detectorReady ||
        _isProcessingFrame ||
        !mounted ||
        _demoMode) {
      return;
    }

    _frameCount++;
    if (_frameCount.isOdd) {
      return;
    }

    _isProcessingFrame = true;
    _lastFrameAt = DateTime.now();

    try {
      final detection = await _ballDetector.detectFrame(
        image,
        isFrontCamera:
            _activeCamera?.lensDirection == CameraLensDirection.front,
        sensorOrientation: _activeCamera?.sensorOrientation ?? 0,
      );

      final now = DateTime.now();

      if (detection != null && detection.confidence >= 0.5) {
        final mappedPoint = _mapPointToCanvas(detection.normalizedCenter);

        if (mappedPoint != null) {
          _trailManager.addDetection(
            point: mappedPoint,
            confidence: detection.confidence,
            timestamp: now,
          );
        } else {
          _trailManager.handleNoDetection(now);
        }
      } else {
        _trailManager.handleNoDetection(now);
      }
    } catch (_) {
      // Keep camera stream running even if a frame fails.
    } finally {
      _isProcessingFrame = false;
    }
  }

  Offset? _mapPointToCanvas(Offset normalizedPoint) {
    final controller = _cameraController;
    if (controller == null ||
        !controller.value.isInitialized ||
        _overlaySize == Size.zero) {
      return null;
    }

    final previewSize = controller.value.previewSize;
    if (previewSize == null) {
      return null;
    }

    final sourceSize = ImageUtils.orientedImageSize(
      sourceWidth: previewSize.width.round(),
      sourceHeight: previewSize.height.round(),
      sensorRotation: _activeCamera?.sensorOrientation ?? 0,
    );

    return ImageUtils.mapNormalizedToCanvas(
      normalizedPoint: normalizedPoint,
      sourceSize: sourceSize,
      canvasSize: _overlaySize,
    );
  }

  void _onTick(Duration elapsed) {
    final now = DateTime.now();
    if (_demoMode) {
      _runDemoTick(now);
    } else {
      _trailManager.handleNoDetection(now);
      _monitorStreamHealth();
    }

    if (mounted) {
      setState(() {});
    }
  }

  void _toggleDemoMode() {
    setState(() {
      _demoMode = !_demoMode;
      _trailManager.reset();

      if (_demoMode) {
        _demoStartedAt = DateTime.now();
        _lastDemoEmissionAt = null;
        _detectorLabel = 'Demo mode active: synthetic tracking path';
      } else {
        _demoStartedAt = null;
        _lastDemoEmissionAt = null;
        _detectorLabel = _cameraReady
            ? (_ballDetector.isModelLoaded
                  ? 'YOLOv8 TFLite model active'
                  : 'Model missing: using bright-ball fallback tracker')
            : 'Camera demo disabled. Retry camera for live feed.';
      }
    });
  }

  void _runDemoTick(DateTime now) {
    final lastEmission = _lastDemoEmissionAt;
    if (lastEmission != null &&
        now.difference(lastEmission) < _demoEmitInterval) {
      return;
    }

    _lastDemoEmissionAt = now;
    _demoStartedAt ??= now;

    final canvasSize = _overlaySize == Size.zero
        ? const Size(360, 640)
        : _overlaySize;

    final totalCycleMs =
        _demoMoveDuration.inMilliseconds +
        _demoHoldDuration.inMilliseconds +
        _demoIdleDuration.inMilliseconds;
    final phaseMs =
        now.difference(_demoStartedAt!).inMilliseconds % totalCycleMs;

    final moveDurationMs = _demoMoveDuration.inMilliseconds;
    final holdDurationMs = _demoHoldDuration.inMilliseconds;

    final start = Offset(canvasSize.width * 0.12, canvasSize.height * 0.78);
    final end = Offset(canvasSize.width * 0.88, canvasSize.height * 0.44);

    if (phaseMs < moveDurationMs) {
      final progress = phaseMs / moveDurationMs;
      final x = start.dx + (end.dx - start.dx) * progress;
      final yBase = start.dy + (end.dy - start.dy) * progress;
      final arc = math.sin(progress * math.pi) * (canvasSize.height * 0.12);

      _trailManager.addDetection(
        point: Offset(x, yBase - arc),
        confidence: 0.99,
        timestamp: now,
      );
      return;
    }

    if (phaseMs < moveDurationMs + holdDurationMs) {
      _trailManager.addDetection(point: end, confidence: 0.99, timestamp: now);
      return;
    }

    _trailManager.handleNoDetection(now);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _ticker.dispose();

    _disposeCameraController();

    _ballDetector.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final snapshot = _trailManager.snapshot;
    final hasLivePreview = _cameraReady && _cameraController != null;

    return Scaffold(
      backgroundColor: Colors.black,
      body: LayoutBuilder(
        builder: (context, constraints) {
          _overlaySize = Size(constraints.maxWidth, constraints.maxHeight);

          return Stack(
            fit: StackFit.expand,
            children: <Widget>[
              hasLivePreview
                  ? _buildCameraPreview()
                  : _buildNoCameraPlaceholder(),
              CustomPaint(
                painter: TrailPainter(
                  rawTrail: snapshot.rawPoints,
                  smoothedTrail: snapshot.smoothedPoints,
                  trailColor: const Color(0xFFFFD700),
                ),
              ),
              CustomPaint(
                painter: BallPainter(
                  ball: snapshot.currentBall,
                  color: const Color(0xFFFFD700),
                ),
              ),
              _buildStatsOverlay(snapshot.shotData),
              _buildTransientEvent(snapshot.transientMessage),
              _buildStatusFooter(),
              _buildRetryCameraButton(),
              _buildDemoToggleButton(),
            ],
          );
        },
      ),
    );
  }

  Widget _buildNoCameraPlaceholder() {
    return Container(
      decoration: const BoxDecoration(
        gradient: LinearGradient(
          begin: Alignment.topCenter,
          end: Alignment.bottomCenter,
          colors: <Color>[Color(0xFF101418), Color(0xFF060708)],
        ),
      ),
      child: Center(
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 24),
          child: Text(
            _demoMode
                ? 'Demo mode is running without camera preview.'
                : _detectorLabel,
            textAlign: TextAlign.center,
            style: const TextStyle(
              color: Colors.white,
              fontSize: 15,
              fontWeight: FontWeight.w600,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildCameraPreview() {
    final controller = _cameraController!;

    if (controller.value.hasError) {
      return Center(
        child: Text(
          'Camera preview error: ${controller.value.errorDescription ?? 'unknown'}',
          textAlign: TextAlign.center,
          style: const TextStyle(color: Colors.white),
        ),
      );
    }

    final previewSize = controller.value.previewSize!;

    return SizedBox.expand(
      child: FittedBox(
        fit: BoxFit.cover,
        clipBehavior: Clip.hardEdge,
        child: SizedBox(
          width: previewSize.width,
          height: previewSize.height,
          child: CameraPreview(controller),
        ),
      ),
    );
  }

  Widget _buildStatsOverlay(ShotData shotData) {
    final lastShotText = shotData.lastShotDistanceMeters == null
        ? 'calculating...'
        : '${shotData.lastShotDistanceMeters!.toStringAsFixed(2)} m';

    final currentShotText = shotData.shotInProgress
        ? '${shotData.currentShotDistanceMeters.toStringAsFixed(2)} m'
        : '--';

    return Positioned(
      top: 52,
      left: 16,
      child: Container(
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: Colors.black.withValues(alpha: 0.48),
          borderRadius: BorderRadius.circular(12),
          border: Border.all(
            color: Colors.white.withValues(alpha: 0.2),
            width: 1,
          ),
        ),
        child: DefaultTextStyle(
          style: const TextStyle(
            color: Colors.white,
            fontSize: 14,
            fontWeight: FontWeight.w600,
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text('Shots: ${shotData.shotCount}'),
              const SizedBox(height: 4),
              Text('Last shot distance: $lastShotText'),
              const SizedBox(height: 4),
              Text('Current shot: $currentShotText'),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildTransientEvent(String? eventMessage) {
    if (eventMessage == null || eventMessage.isEmpty) {
      return const SizedBox.shrink();
    }

    return Positioned(
      top: 110,
      left: 0,
      right: 0,
      child: Center(
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
          decoration: BoxDecoration(
            color: const Color(0xFFFFD700).withValues(alpha: 0.14),
            borderRadius: BorderRadius.circular(999),
            border: Border.all(
              color: const Color(0xFFFFD700).withValues(alpha: 0.7),
            ),
          ),
          child: Text(
            eventMessage,
            style: const TextStyle(
              color: Color(0xFFFFD700),
              fontSize: 13,
              fontWeight: FontWeight.w800,
              letterSpacing: 0.6,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildStatusFooter() {
    final sourceStatus = _demoMode
        ? 'Demo synthetic feed'
        : (_cameraReady
              ? 'Live preview ${_targetPreviewFps}fps'
              : 'No live preview');
    final processingStatus = _demoMode
        ? 'Shot logic test mode'
        : 'Detection every 2nd frame';

    return Positioned(
      left: 16,
      right: 16,
      bottom: 18,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
        decoration: BoxDecoration(
          color: Colors.black.withValues(alpha: 0.42),
          borderRadius: BorderRadius.circular(10),
        ),
        child: Text(
          '$sourceStatus | $processingStatus | $_detectorLabel',
          style: const TextStyle(
            color: Colors.white,
            fontSize: 12,
            fontWeight: FontWeight.w500,
          ),
          maxLines: 2,
          overflow: TextOverflow.ellipsis,
        ),
      ),
    );
  }

  Widget _buildRetryCameraButton() {
    return Positioned(
      right: 16,
      bottom: 86,
      child: FilledButton.tonal(
        onPressed: (_isRecoveringCamera || _isInitializingPipeline)
            ? null
            : _recoverCameraStream,
        style: FilledButton.styleFrom(
          backgroundColor: Colors.black.withValues(alpha: 0.5),
          foregroundColor: Colors.white,
        ),
        child: Text(
          _isRecoveringCamera || _isInitializingPipeline
              ? 'Retrying...'
              : 'Retry Camera',
        ),
      ),
    );
  }

  Widget _buildDemoToggleButton() {
    return Positioned(
      right: 16,
      top: 52,
      child: FilledButton.tonal(
        onPressed: _toggleDemoMode,
        style: FilledButton.styleFrom(
          backgroundColor: _demoMode
              ? const Color(0xFFFFD700).withValues(alpha: 0.28)
              : Colors.black.withValues(alpha: 0.5),
          foregroundColor: Colors.white,
        ),
        child: Text(_demoMode ? 'Demo ON' : 'Demo OFF'),
      ),
    );
  }
}
