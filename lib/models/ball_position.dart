import 'dart:ui';

class BallPosition {
  const BallPosition({
    required this.x,
    required this.y,
    required this.timestampMs,
    required this.confidence,
    required this.opacity,
    this.isPredicted = false,
  });

  final double x;
  final double y;
  final int timestampMs;
  final double confidence;
  final double opacity;
  final bool isPredicted;

  Offset get offset => Offset(x, y);

  BallPosition copyWith({
    double? x,
    double? y,
    int? timestampMs,
    double? confidence,
    double? opacity,
    bool? isPredicted,
  }) {
    return BallPosition(
      x: x ?? this.x,
      y: y ?? this.y,
      timestampMs: timestampMs ?? this.timestampMs,
      confidence: confidence ?? this.confidence,
      opacity: opacity ?? this.opacity,
      isPredicted: isPredicted ?? this.isPredicted,
    );
  }
}
