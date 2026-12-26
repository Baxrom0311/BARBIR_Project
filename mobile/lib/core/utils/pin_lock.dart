/// Failed-PIN rounds: 5 wrong tries lock the PIN pad, and every further round locks it for longer.
/// [round] is 0 for the first lockout.
Duration pinLockDuration(int round) {
  const steps = [30, 120, 600, 1800];
  final i = round < 0 ? 0 : (round >= steps.length ? steps.length - 1 : round);
  return Duration(seconds: steps[i]);
}

/// How long the app may stay in the background before it asks for the PIN again.
const Duration kBackgroundLockAfter = Duration(minutes: 3);

/// True when the app was away for [away] or longer (a short trip to the camera or a permission dialog
/// does not lock it).
bool shouldLockAfterBackground(
  Duration away, {
  Duration limit = kBackgroundLockAfter,
}) => away >= limit;
