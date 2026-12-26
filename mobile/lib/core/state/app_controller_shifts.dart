// ignore_for_file: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
part of 'app_controller.dart';

/// Owner shifts ("Smenalar"). A revoked session is handled like everywhere else.
extension AppControllerShifts on AppController {
  Future<ShiftsResult<T>> _shWatch<T>(Future<ShiftsResult<T>> call) async {
    final r = await call;
    if (r.error == ShiftsError.sessionRevoked) await handleSessionRevoked();
    return r;
  }

  /// Adapter used by the Smenalar screens.
  ShiftsSource get shiftsSource => _ControllerShiftsSource(this);

  Future<ShiftsResult<ShiftsPage>> fetchShifts({
    String? status,
    String? cursor,
  }) => _shWatch(
    fetchShiftsRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
      status: status,
      cursor: cursor,
    ),
  );

  Future<ShiftsResult<ShiftsSummary>> fetchShiftsSummary() => _shWatch(
    fetchShiftsSummaryRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
    ),
  );

  /// `GET /reports/today`; a failure means "use the shifts-based approximation".
  Future<ShiftsResult<TodayReport>> fetchTodayReport() => _shWatch(
    fetchTodayReportRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
    ),
  );

  Future<ShiftsResult<ShiftView>> fetchShiftDetail(String id) => _shWatch(
    fetchShiftDetailRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
      shiftId: id,
    ),
  );

  Future<ShiftsResult<ShiftView>> acceptShiftHandover(
    String id,
    int receivedCash,
  ) => _shWatch(
    acceptHandoverRequest(
      client: _httpClient,
      baseUrl: _aiBase,
      token: syncToken,
      deviceId: deviceId,
      shiftId: id,
      receivedCash: receivedCash,
    ),
  );
}

class _ControllerShiftsSource implements ShiftsSource {
  _ControllerShiftsSource(this._c);
  final AppController _c;

  @override
  Future<ShiftsResult<ShiftsPage>> fetchShifts({
    String? status,
    String? cursor,
  }) => _c.fetchShifts(status: status, cursor: cursor);
  @override
  Future<ShiftsResult<ShiftsSummary>> fetchShiftsSummary() =>
      _c.fetchShiftsSummary();
  @override
  Future<ShiftsResult<ShiftView>> fetchShiftDetail(String id) =>
      _c.fetchShiftDetail(id);
  @override
  Future<ShiftsResult<ShiftView>> acceptHandover(String id, int receivedCash) =>
      _c.acceptShiftHandover(id, receivedCash);
}
