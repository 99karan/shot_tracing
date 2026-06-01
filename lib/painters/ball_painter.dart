import 'package:flutter/material.dart';

import '../models/ball_position.dart';

class BallPainter extends CustomPainter {
  const BallPainter({required this.ball, this.color = const Color(0xFFFFD700)});

  final BallPosition? ball;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    if (ball == null) {
      return;
    }

    final center = ball!.offset;
    final alpha = ball!.opacity.clamp(0.2, 1.0);

    final outerGlow = Paint()
      ..style = PaintingStyle.fill
      ..blendMode = BlendMode.plus
      ..color = color.withValues(alpha: 0.28 * alpha)
      ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 12);

    final middleGlow = Paint()
      ..style = PaintingStyle.fill
      ..blendMode = BlendMode.plus
      ..color = color.withValues(alpha: 0.55 * alpha)
      ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 5);

    final core = Paint()
      ..style = PaintingStyle.fill
      ..blendMode = BlendMode.srcOver
      ..color = Colors.white.withValues(alpha: 0.96 * alpha);

    canvas.drawCircle(center, 16, outerGlow);
    canvas.drawCircle(center, 8, middleGlow);
    canvas.drawCircle(center, 3.6, core);
  }

  @override
  bool shouldRepaint(covariant BallPainter oldDelegate) {
    return oldDelegate.ball != ball || oldDelegate.color != color;
  }
}
