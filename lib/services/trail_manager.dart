import 'dart:ui';

import '../models/ball_position.dart';
import '../models/shot_data.dart';
import '../utils/math_utils.dart';

class TrailSnapshot {
  const TrailSnapshot({
    required this.rawPoints,
    required this.smoothedPoints,
    required this.currentBall,
    required this.shotData,
    required this.transientMessage,
  });

  final List<BallPosition> rawPoints;
  final List<Offset> smoothedPoints;
  final BallPosition? currentBall;
  final ShotData shotData;
  final String? transientMessage;
}

class TrailManager {
  TrailManager({
    this.maxTrailPoints = 25,
    this.metersPerPixel = 0.0125,
    this.stopTimeout = const Duration(milliseconds: 500),
    this.lostTrackingTimeout = const Duration(milliseconds: 250),
    this.syntheticPointInterval = const Duration(milliseconds: 33),
    this.eventVisibleDuration = const Duration(milliseconds: 900),
    this.shotStartThresholdPx = 10,
    this.stationaryThresholdPx = 1.6,
    this.distanceAccumulationThresholdPx = 1.0,
  });

  final int maxTrailPoints;
  final double metersPerPixel;
  final Duration stopTimeout;
  final Duration lostTrackingTimeout;
  final Duration syntheticPointInterval;
  final Duration eventVisibleDuration;
  final double shotStartThresholdPx;
  final double stationaryThresholdPx;
  final double distanceAccumulationThresholdPx;

  final List<BallPosition> _rawTrail = <BallPosition>[];

  ShotData _shotData = ShotData.initial();
  double _currentShotDistancePx = 0;

  Offset? _lastVelocity;
  DateTime? _lastDetectionTime;
  DateTime? _lastMovementTime;
  DateTime? _lastSyntheticTime;

  String? _transientMessage;
  DateTime? _transientMessageUntil;

  TrailSnapshot get snapshot {
    final points = _rawTrail
        .map((point) => point.offset)
        .toList(growable: false);

    return TrailSnapshot(
      rawPoints: List<BallPosition>.unmodifiable(_rawTrail),
      smoothedPoints: MathUtils.smoothPoints(points, subdivisions: 5),
      currentBall: _rawTrail.isEmpty ? null : _rawTrail.last,
      shotData: _shotData,
      transientMessage: _transientMessage,
    );
  }

  void addDetection({
    required Offset point,
    required double confidence,
    required DateTime timestamp,
  }) {
    _clearExpiredMessage(timestamp);

    final smoothedPoint = _smoothIncomingPoint(point);

    if (_rawTrail.isNotEmpty) {
      final previousPoint = _rawTrail.last.offset;
      final movement = MathUtils.distance(previousPoint, smoothedPoint);
      final velocityVector = smoothedPoint - previousPoint;

      if (movement >= stationaryThresholdPx) {
        _lastMovementTime = timestamp;
        _lastVelocity = velocityVector;
      }

      final shouldStartShot =
          !_shotData.shotInProgress && movement >= shotStartThresholdPx;
      if (shouldStartShot) {
        _startShot(timestamp);
      }

      if (_shotData.shotInProgress &&
          movement >= distanceAccumulationThresholdPx) {
        _currentShotDistancePx += movement;
        _shotData = _shotData.copyWith(
          currentShotDistanceMeters: _currentShotDistancePx * metersPerPixel,
        );
      }
    } else {
      _lastMovementTime = timestamp;
    }

    _appendPoint(
      smoothedPoint,
      confidence: confidence,
      timestamp: timestamp,
      isPredicted: false,
    );

    _lastDetectionTime = timestamp;
    _lastSyntheticTime = null;

    if (_shotData.shotInProgress &&
        _lastMovementTime != null &&
        timestamp.difference(_lastMovementTime!) >= stopTimeout) {
      _endShot(timestamp);
    }
  }

  void handleNoDetection(DateTime timestamp) {
    _clearExpiredMessage(timestamp);

    if (_lastDetectionTime == null) {
      return;
    }

    final timeSinceDetection = timestamp.difference(_lastDetectionTime!);

    if (_shotData.shotInProgress) {
      if (timeSinceDetection <= lostTrackingTimeout) {
        _appendPredictedPoint(timestamp);
      } else if (timeSinceDetection >= stopTimeout) {
        _endShot(timestamp);
      }
    } else if (timeSinceDetection >= stopTimeout) {
      _rawTrail.clear();
    }
  }

  void reset() {
    _rawTrail.clear();
    _shotData = ShotData.initial();
    _currentShotDistancePx = 0;
    _lastVelocity = null;
    _lastDetectionTime = null;
    _lastMovementTime = null;
    _lastSyntheticTime = null;
    _transientMessage = null;
    _transientMessageUntil = null;
  }

  void _startShot(DateTime timestamp) {
    _currentShotDistancePx = 0;
    _shotData = _shotData.copyWith(
      shotCount: _shotData.shotCount + 1,
      shotInProgress: true,
      currentShotDistanceMeters: 0,
      recentEvent: ShotEvent.shotDetected,
    );

    _setTransientMessage('SHOT DETECTED', timestamp);
  }

  void _endShot(DateTime timestamp) {
    final estimatedDistanceMeters = _currentShotDistancePx * metersPerPixel;

    _shotData = _shotData.copyWith(
      shotInProgress: false,
      currentShotDistanceMeters: 0,
      lastShotDistanceMeters: estimatedDistanceMeters,
      recentEvent: ShotEvent.ballStopped,
    );

    _setTransientMessage('BALL STOPPED', timestamp);

    _currentShotDistancePx = 0;
    _rawTrail.clear();
    _lastVelocity = null;
    _lastMovementTime = null;
    _lastSyntheticTime = null;
    _lastDetectionTime = timestamp;
  }

  Offset _smoothIncomingPoint(Offset incomingPoint) {
    if (_rawTrail.isEmpty) {
      return incomingPoint;
    }

    return Offset.lerp(_rawTrail.last.offset, incomingPoint, 0.72) ??
        incomingPoint;
  }

  void _appendPredictedPoint(DateTime timestamp) {
    if (_rawTrail.isEmpty || _lastVelocity == null) {
      return;
    }

    if (_lastSyntheticTime != null &&
        timestamp.difference(_lastSyntheticTime!) < syntheticPointInterval) {
      return;
    }

    final predictedPoint = _rawTrail.last.offset + (_lastVelocity! * 0.85);

    _appendPoint(
      predictedPoint,
      confidence: 0.01,
      timestamp: timestamp,
      isPredicted: true,
    );

    _lastSyntheticTime = timestamp;
  }

  void _appendPoint(
    Offset point, {
    required double confidence,
    required DateTime timestamp,
    required bool isPredicted,
  }) {
    _rawTrail.add(
      BallPosition(
        x: point.dx,
        y: point.dy,
        timestampMs: timestamp.millisecondsSinceEpoch,
        confidence: confidence,
        opacity: 1,
        isPredicted: isPredicted,
      ),
    );

    if (_rawTrail.length > maxTrailPoints) {
      _rawTrail.removeAt(0);
    }

    _rebuildOpacities();
  }

  void _rebuildOpacities() {
    if (_rawTrail.isEmpty) {
      return;
    }

    if (_rawTrail.length == 1) {
      _rawTrail[0] = _rawTrail[0].copyWith(opacity: 1);
      return;
    }

    for (var i = 0; i < _rawTrail.length; i++) {
      final opacity = i / (_rawTrail.length - 1);
      _rawTrail[i] = _rawTrail[i].copyWith(opacity: MathUtils.clamp01(opacity));
    }
  }

  void _setTransientMessage(String message, DateTime timestamp) {
    _transientMessage = message;
    _transientMessageUntil = timestamp.add(eventVisibleDuration);
  }

  void _clearExpiredMessage(DateTime timestamp) {
    if (_transientMessageUntil == null ||
        timestamp.isBefore(_transientMessageUntil!)) {
      return;
    }

    _transientMessage = null;
    _transientMessageUntil = null;

    if (_shotData.recentEvent != ShotEvent.none) {
      _shotData = _shotData.copyWith(recentEvent: ShotEvent.none);
    }
  }
}
