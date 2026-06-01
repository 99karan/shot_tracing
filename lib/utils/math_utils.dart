import 'dart:math' as math;
import 'dart:ui';

class MathUtils {
  const MathUtils._();

  static double distance(Offset a, Offset b) {
    return (a - b).distance;
  }

  static double pathLength(List<Offset> points) {
    if (points.length < 2) {
      return 0;
    }

    var total = 0.0;
    for (var i = 1; i < points.length; i++) {
      total += distance(points[i - 1], points[i]);
    }
    return total;
  }

  static double clamp01(double value) {
    if (value < 0) {
      return 0;
    }
    if (value > 1) {
      return 1;
    }
    return value;
  }

  static double lerpDouble(double a, double b, double t) {
    return a + (b - a) * t;
  }

  static List<Offset> smoothPoints(
    List<Offset> points, {
    int subdivisions = 4,
  }) {
    if (points.length < 3) {
      return List<Offset>.from(points);
    }

    final safeSubdivisions = math.max(2, subdivisions);
    final smoothed = <Offset>[];

    for (var i = 0; i < points.length - 1; i++) {
      final p0 = i == 0 ? points[i] : points[i - 1];
      final p1 = points[i];
      final p2 = points[i + 1];
      final p3 = i + 2 < points.length ? points[i + 2] : points[i + 1];

      for (var j = 0; j < safeSubdivisions; j++) {
        final t = j / safeSubdivisions;
        final t2 = t * t;
        final t3 = t2 * t;

        final x =
            0.5 *
            ((2 * p1.dx) +
                (-p0.dx + p2.dx) * t +
                (2 * p0.dx - 5 * p1.dx + 4 * p2.dx - p3.dx) * t2 +
                (-p0.dx + 3 * p1.dx - 3 * p2.dx + p3.dx) * t3);

        final y =
            0.5 *
            ((2 * p1.dy) +
                (-p0.dy + p2.dy) * t +
                (2 * p0.dy - 5 * p1.dy + 4 * p2.dy - p3.dy) * t2 +
                (-p0.dy + 3 * p1.dy - 3 * p2.dy + p3.dy) * t3);

        smoothed.add(Offset(x, y));
      }
    }

    smoothed.add(points.last);
    return smoothed;
  }
}
