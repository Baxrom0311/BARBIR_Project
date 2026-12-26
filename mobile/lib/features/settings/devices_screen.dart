import 'package:flutter/material.dart';

import '../../core/services/device_api.dart';
import '../../core/state/app_controller.dart';
import '../../core/theme/app_theme.dart';
import 'qr_actions.dart';

/// "Qurilmalar": devices signed in to this shop, with remote disconnect and logout.
class DevicesScreen extends StatefulWidget {
  const DevicesScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<DevicesScreen> createState() => _DevicesScreenState();
}

class _DevicesScreenState extends State<DevicesScreen> {
  List<DeviceSession> _sessions = const [];
  bool _loading = true;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() => _error = null);
    final r = await widget.controller.loadSessions();
    if (!mounted) return;
    if (r.error == DeviceApiError.sessionRevoked) {
      Navigator.of(context).popUntil((route) => route.isFirst);
      return;
    }
    setState(() {
      _loading = false;
      if (r.ok) {
        _sessions = r.value ?? const [];
      } else {
        _error = deviceApiMessage(r.error!);
      }
    });
  }

  Future<bool> _confirm(String title, String body, String action) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(title),
        content: Text(body),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Bekor qilish'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: BariBizColors.danger,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(action),
          ),
        ],
      ),
    );
    return ok == true;
  }

  void _report<T>(DeviceApiResult<T> r, String okText) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        backgroundColor: r.ok
            ? BariBizColors.kassaEmerald
            : BariBizColors.danger,
        content: Text(r.ok ? okText : deviceApiMessage(r.error!)),
      ),
    );
  }

  Future<void> _revoke(DeviceSession s) async {
    final name = s.deviceName.isEmpty ? 'qurilma' : s.deviceName;
    if (!await _confirm(
      'Qurilmani uzish',
      '«$name» tizimdan chiqariladi.',
      'Uzish',
    )) {
      return;
    }
    final r = await widget.controller.revokeSession(s.id);
    _report(r, 'Qurilma uzildi');
    if (r.ok) await _load();
  }

  Future<void> _revokeOthers() async {
    if (!await _confirm(
      'Boshqalarini uzish',
      'Bu qurilmadan boshqa barcha qurilmalar tizimdan chiqariladi.',
      'Uzish',
    )) {
      return;
    }
    final r = await widget.controller.revokeOthers();
    _report(r, 'Boshqa qurilmalar uzildi');
    if (r.ok) await _load();
  }

  Future<void> _logout() async {
    final queued = widget.controller.outbox.length;
    final warn = queued > 0
        ? '\n\nYuborilmagan $queued ta amal telefonda qoladi.'
        : '';
    if (!await _confirm(
      'Chiqish',
      'Bu qurilma tizimdan chiqariladi.$warn',
      'Chiqish',
    )) {
      return;
    }
    await widget.controller.logoutThisDevice();
    if (!mounted) return;
    Navigator.of(context).popUntil((route) => route.isFirst);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Qurilmalar')),
      body: RefreshIndicator(
        onRefresh: _load,
        child: ListView(
          physics: const AlwaysScrollableScrollPhysics(),
          padding: const EdgeInsets.all(14),
          children: [
            if (_loading)
              const Padding(
                padding: EdgeInsets.all(32),
                child: Center(child: CircularProgressIndicator()),
              ),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.only(bottom: 10),
                child: Text(
                  _error!,
                  style: const TextStyle(
                    color: BariBizColors.danger,
                    fontWeight: FontWeight.w700,
                  ),
                ),
              ),
            for (final s in _sessions) _tile(s),
            const SizedBox(height: 12),
            OutlinedButton.icon(
              onPressed: _loading ? null : _revokeOthers,
              icon: const Icon(Icons.devices_other_rounded),
              label: const Text('Boshqalarini uzish'),
              style: OutlinedButton.styleFrom(
                minimumSize: const Size.fromHeight(46),
              ),
            ),
            const SizedBox(height: 8),
            FilledButton.icon(
              onPressed: _logout,
              icon: const Icon(Icons.logout_rounded),
              label: const Text('Chiqish'),
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.danger,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(46),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _tile(DeviceSession s) {
    final isPos = s.kind == 'pos';
    final title = s.deviceName.isEmpty ? 'Qurilma' : s.deviceName;
    return Card(
      margin: const EdgeInsets.only(bottom: 8),
      child: ListTile(
        leading: Icon(
          isPos ? Icons.desktop_windows_outlined : Icons.smartphone_rounded,
          color: BariBizColors.omborOrange,
        ),
        title: Row(
          children: [
            Flexible(
              child: Text(
                title,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontWeight: FontWeight.w800),
              ),
            ),
            if (s.current) ...[
              const SizedBox(width: 6),
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
                decoration: BoxDecoration(
                  color: BariBizColors.kassaEmerald,
                  borderRadius: BorderRadius.circular(8),
                ),
                child: const Text(
                  'Siz',
                  style: TextStyle(
                    color: Colors.white,
                    fontSize: 11,
                    fontWeight: FontWeight.w800,
                  ),
                ),
              ),
            ],
          ],
        ),
        subtitle: Text(
          '${isPos ? 'Kassa' : 'Telefon'} • ${viaLabel(s.via)} • '
          '${formatLastSeen(s.lastSeen)}\n${s.ipMasked}',
        ),
        isThreeLine: true,
        trailing: (s.current || s.legacy)
            ? null
            : TextButton(
                onPressed: () => _revoke(s),
                child: const Text(
                  'Uzish',
                  style: TextStyle(color: BariBizColors.danger),
                ),
              ),
      ),
    );
  }
}
