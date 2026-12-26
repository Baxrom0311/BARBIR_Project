import 'package:flutter/widgets.dart';

/// Root navigator of the app. The controller uses it to close every open screen when the app locks, so
/// the PIN screen is never hidden underneath a screen the previous user left open.
final GlobalKey<NavigatorState> appNavigatorKey = GlobalKey<NavigatorState>();
