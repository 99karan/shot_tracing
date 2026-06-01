import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../models/ball_position.dart';

class TrailPainter extends CustomPainter {
  const TrailPainter({
    required this.rawTrail,
    required this.smoothedTrail,
    this.trailColor = const Color(0xFFFFD700),
  });

  final List<BallPosition> rawTrail;
  final List<Offset> smoothedTrail;
  final Color trailColor;

  @override
  void paint(Canvas canvas, Size size) {
    if (rawTrail.length < 2) {
      return;
    }

    final points = smoothedTrail.length >= 2
        ? smoothedTrail
        : rawTrail.map((point) => point.offset).toList(growable: false);

    if (points.length < 2) {
      return;
    }

    for (var i = 1; i < points.length; i++) {
      final t = i / (points.length - 1);
      final fade = (t * t).clamp(0.0, 1.0);

      final start = points[i - 1];
      final end = points[i];
      final control = Offset(
        (start.dx + end.dx) * 0.5,
        (start.dy + end.dy) * 0.5,
      );

      final segment = Path()
        ..moveTo(start.dx, start.dy)
        ..quadraticBezierTo(control.dx, control.dy, end.dx, end.dy);

      final coreWidth = 1.2 + (4.4 * t);
      final middleWidth = coreWidth + 4.5;
      final outerWidth = coreWidth + 10.0;

      final outerPaint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..blendMode = BlendMode.plus
        ..color = trailColor.withValues(alpha: 0.12 * fade)
        ..strokeWidth = outerWidth
        ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 12);

      final middlePaint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..blendMode = BlendMode.plus
        ..color = trailColor.withValues(alpha: 0.24 * fade)
        ..strokeWidth = middleWidth
        ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 6);

      final corePaint = Paint()
        ..style = PaintingStyle.stroke
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..blendMode = BlendMode.plus
        ..color = trailColor.withValues(alpha: 0.95 * fade)
        ..strokeWidth = coreWidth;

      canvas.drawPath(segment, outerPaint);
      canvas.drawPath(segment, middlePaint);
      canvas.drawPath(segment, corePaint);
    }
  }

  @override
  bool shouldRepaint(covariant TrailPainter oldDelegate) {
    return !listEquals(oldDelegate.smoothedTrail, smoothedTrail) ||
        !listEquals(oldDelegate.rawTrail, rawTrail) ||
        oldDelegate.trailColor != trailColor;
  }
}
