enum ShotEvent { none, shotDetected, ballStopped }

class ShotData {
  const ShotData({
    required this.shotCount,
    required this.currentShotDistanceMeters,
    required this.lastShotDistanceMeters,
    required this.shotInProgress,
    required this.recentEvent,
  });

  factory ShotData.initial() {
    return const ShotData(
      shotCount: 0,
      currentShotDistanceMeters: 0,
      lastShotDistanceMeters: null,
      shotInProgress: false,
      recentEvent: ShotEvent.none,
    );
  }

  final int shotCount;
  final double currentShotDistanceMeters;
  final double? lastShotDistanceMeters;
  final bool shotInProgress;
  final ShotEvent recentEvent;

  ShotData copyWith({
    int? shotCount,
    double? currentShotDistanceMeters,
    double? lastShotDistanceMeters,
    bool? clearLastShotDistance,
    bool? shotInProgress,
    ShotEvent? recentEvent,
  }) {
    return ShotData(
      shotCount: shotCount ?? this.shotCount,
      currentShotDistanceMeters:
          currentShotDistanceMeters ?? this.currentShotDistanceMeters,
      lastShotDistanceMeters: (clearLastShotDistance ?? false)
          ? null
          : (lastShotDistanceMeters ?? this.lastShotDistanceMeters),
      shotInProgress: shotInProgress ?? this.shotInProgress,
      recentEvent: recentEvent ?? this.recentEvent,
    );
  }

  String get recentEventLabel {
    switch (recentEvent) {
      case ShotEvent.shotDetected:
        return 'SHOT DETECTED';
      case ShotEvent.ballStopped:
        return 'BALL STOPPED';
      case ShotEvent.none:
        return '';
    }
  }
}
