import 'dart:async';
import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import '../../core/theme/app_theme.dart';

/// What a continuous-mode scan reports back to the camera screen (shown in the strip above the buttons).
class ScanFeedback {
  const ScanFeedback(this.message, {this.ok = true, this.onUndo});

  /// One short line, for example `Coca-Cola 1.5L  +1 dona`.
  final String message;

  /// False = the code was not accepted (unknown product, duplicate): shown in red, not counted.
  final bool ok;

  /// Takes the scan back. Null = nothing to undo.
  final FutureOr<void> Function()? onUndo;
}

/// Called for every accepted code of a continuous scan; the camera stays open.
typedef ScanHandler = FutureOr<ScanFeedback?> Function(String code);

/// Ignores the SAME code repeated within [cooldown] (the bottle is still in front of the camera).
class ScanDebouncer {
  ScanDebouncer({this.cooldown = const Duration(milliseconds: 1500)});

  final Duration cooldown;
  String? _last;
  DateTime? _at;

  /// True when [code] at [now] should be handled; records it.
  bool accept(String code, DateTime now) {
    final at = _at;
    if (_last == code && at != null && now.difference(at) < cooldown) {
      return false;
    }
    _last = code;
    _at = now;
    return true;
  }
}

/// Platform-adaptive, ultra-fast Barcode, QR & GS1 DataMatrix (Asl Belgisi) scanner.
/// - Instant camera startup with restricted target formats (3x faster decode, zero lag)
/// - Reliable flashlight (torch) synced directly with live camera state + big thumb toggle
/// - Instant "tik" audio click + tactile haptic vibration + green lock flash on every scan
/// - Clean AppLifecycle pause/resume handling so camera NEVER freezes or goes black
/// - Uzbek error recovery screen if camera permission is denied or hardware is busy
class BarcodeScannerScreen extends StatefulWidget {
  const BarcodeScannerScreen({
    super.key,
    this.title = 'Shtrix-kodni skanerlang',
    this.isPairingQr = false,
    this.onScan,
    this.doneLabel = 'TAYYOR',
  });

  final String title;
  final bool isPairingQr;

  /// Continuous mode: every scan is handed to this callback and the camera stays open until the user
  /// taps the done button (the screen then pops with null). Without it the screen pops with the first code.
  final ScanHandler? onScan;
  final String doneLabel;

  @override
  State<BarcodeScannerScreen> createState() => _BarcodeScannerScreenState();
}

class _BarcodeScannerScreenState extends State<BarcodeScannerScreen>
    with WidgetsBindingObserver, SingleTickerProviderStateMixin {
  MobileScannerController? _scannerController;
  final TextEditingController _hidCtrl = TextEditingController();
  late final AnimationController _laserAnim;

  bool _handled = false;
  bool _flashSuccess = false;
  bool _torchBusy = false;

  // Continuous mode state.
  final ScanDebouncer _debouncer = ScanDebouncer();
  bool _scanBusy = false;
  int _scanCount = 0;
  ScanFeedback? _feedback;

  bool get _continuous => widget.onScan != null;

  bool get _supportsLiveCamera =>
      !kIsWeb &&
      (defaultTargetPlatform == TargetPlatform.android ||
          defaultTargetPlatform == TargetPlatform.iOS);

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _laserAnim = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 1600),
    )..repeat(reverse: true);

    if (_supportsLiveCamera) {
      _scannerController = MobileScannerController(
        facing: CameraFacing.back,
        cameraResolution: const Size(1280, 720),
        detectionSpeed: DetectionSpeed.normal,
        detectionTimeoutMs: 250,
        torchEnabled: false,
        autoStart: true,
        formats: widget.isPairingQr
            ? const [BarcodeFormat.qrCode]
            : const [
                BarcodeFormat.ean13,
                BarcodeFormat.ean8,
                BarcodeFormat.upcA,
                BarcodeFormat.upcE,
                BarcodeFormat.code128,
                BarcodeFormat.code39,
                BarcodeFormat.dataMatrix,
                BarcodeFormat.qrCode,
              ],
      );
    }
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final ctrl = _scannerController;
    if (ctrl == null || _handled || !ctrl.value.hasCameraPermission) return;
    switch (state) {
      case AppLifecycleState.resumed:
        if (!ctrl.value.isRunning && !ctrl.value.isStarting) {
          unawaited(ctrl.start());
        }
      case AppLifecycleState.paused:
      case AppLifecycleState.hidden:
      case AppLifecycleState.detached:
        if (ctrl.value.isRunning) {
          unawaited(ctrl.stop());
        }
      case AppLifecycleState.inactive:
        // Ignore transient inactive (permission dialogs, gesture bars, IME)
        break;
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _laserAnim.dispose();
    final ctrl = _scannerController;
    if (ctrl != null) {
      unawaited(ctrl.dispose());
    }
    _hidCtrl.dispose();
    super.dispose();
  }

  Future<void> _retryCamera() async {
    final ctrl = _scannerController;
    if (ctrl == null) return;
    try {
      await ctrl.stop();
    } catch (_) {}
    try {
      await ctrl.start();
    } catch (_) {}
  }

  Future<void> _toggleTorch() async {
    final ctrl = _scannerController;
    if (ctrl == null || _torchBusy) return;
    _torchBusy = true;
    try {
      await ctrl.toggleTorch();
      HapticFeedback.selectionClick();
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text("Fonar (chiroq) ushbu qurilmada yoqilmadi"),
            backgroundColor: BariBizColors.omborOrange,
          ),
        );
      }
    } finally {
      _torchBusy = false;
    }
  }

  /// Continuous mode: hands one code to the caller and shows what happened; never leaves the screen.
  Future<void> _handleContinuous(String raw) async {
    if (_scanBusy || !_debouncer.accept(raw, DateTime.now())) return;
    _scanBusy = true;
    HapticFeedback.heavyImpact();
    SystemSound.play(SystemSoundType.click);
    if (mounted) setState(() => _flashSuccess = true);
    ScanFeedback? fb;
    try {
      fb = await widget.onScan!(raw);
    } catch (e) {
      fb = ScanFeedback(
        e.toString().replaceFirst('Exception: ', ''),
        ok: false,
      );
    }
    if (!mounted) {
      _scanBusy = false;
      return;
    }
    final shown = fb;
    final counted = shown == null || shown.ok;
    setState(() {
      _feedback = shown;
      if (counted) _scanCount++;
    });
    await Future<void>.delayed(const Duration(milliseconds: 150));
    if (mounted) setState(() => _flashSuccess = false);
    _scanBusy = false;
  }

  Future<void> _undoLast() async {
    final fb = _feedback;
    if (fb == null || fb.onUndo == null) return;
    setState(() {
      _feedback = null;
      if (fb.ok && _scanCount > 0) _scanCount--;
    });
    await fb.onUndo!();
  }

  Widget _feedbackStrip() {
    final fb = _feedback;
    if (fb == null) return const SizedBox.shrink();
    final color = fb.ok ? BariBizColors.kassaEmerald : BariBizColors.danger;
    return Container(
      key: const Key('scan-feedback'),
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.only(left: 12, top: 4, bottom: 4, right: 4),
      decoration: BoxDecoration(
        color: Colors.black.withValues(alpha: 0.8),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: color, width: 1.5),
      ),
      child: Row(
        children: [
          Icon(
            fb.ok ? Icons.check_circle_rounded : Icons.error_outline_rounded,
            size: 20,
            color: color,
          ),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              fb.message,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(
                color: Colors.white,
                fontSize: 13,
                fontWeight: FontWeight.w700,
              ),
            ),
          ),
          if (fb.onUndo != null)
            TextButton(
              key: const Key('scan-undo'),
              onPressed: _undoLast,
              child: const Text(
                'BEKOR',
                style: TextStyle(
                  color: BariBizColors.omborOrange,
                  fontWeight: FontWeight.w900,
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _doneButton() {
    return FilledButton.icon(
      key: const Key('scan-done'),
      style: FilledButton.styleFrom(
        backgroundColor: BariBizColors.omborOrange,
        foregroundColor: Colors.white,
        minimumSize: const Size.fromHeight(52),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(16)),
      ),
      onPressed: () => Navigator.of(context).pop(),
      icon: const Icon(Icons.check_rounded),
      label: Text(
        '${widget.doneLabel} ($_scanCount)',
        style: const TextStyle(fontWeight: FontWeight.w900),
      ),
    );
  }

  Future<void> _onDetect(BarcodeCapture capture) async {
    if (_handled) return;
    if (_continuous) {
      for (final barcode in capture.barcodes) {
        final raw = barcode.rawValue?.trim();
        if (raw != null && raw.isNotEmpty) {
          await _handleContinuous(raw);
          return;
        }
      }
      return;
    }
    for (final barcode in capture.barcodes) {
      final raw = barcode.rawValue?.trim();
      if (raw != null && raw.isNotEmpty) {
        _handled = true;

        // Instant crisp "tik" sound + strong tactile haptic feedback + green lock
        HapticFeedback.heavyImpact();
        SystemSound.play(SystemSoundType.click);
        if (mounted) {
          setState(() => _flashSuccess = true);
        }

        await Future<void>.delayed(const Duration(milliseconds: 85));
        if (mounted) {
          Navigator.of(context).pop(raw);
        }
        return;
      }
    }
  }

  Future<void> _enterManually() async {
    final textCtrl = TextEditingController();
    final result = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Shtrix-kodni qo\'lda kiriting'),
        content: TextField(
          controller: textCtrl,
          autofocus: true,
          keyboardType: TextInputType.text,
          decoration: const InputDecoration(
            hintText: 'Masalan: 4780012345678',
          ),
          onSubmitted: (v) => Navigator.of(ctx).pop(v.trim()),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Bekor qilish'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: BariBizColors.omborOrange,
              foregroundColor: Colors.white,
            ),
            onPressed: () => Navigator.of(ctx).pop(textCtrl.text.trim()),
            child: const Text('Topish'),
          ),
        ],
      ),
    );
    textCtrl.dispose();
    if (!mounted) return;
    if (result != null && result.isNotEmpty) {
      if (_continuous) {
        await _handleContinuous(result);
        return;
      }
      _handled = true;
      Navigator.of(context).pop(result);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (!_supportsLiveCamera) {
      return Scaffold(
        appBar: AppBar(title: Text(widget.title)),
        body: Center(
          child: SingleChildScrollView(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 460),
            child: Card(
              margin: const EdgeInsets.all(24),
              child: Padding(
                padding: const EdgeInsets.all(24),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    const Icon(
                      Icons.qr_code_scanner,
                      size: 64,
                      color: BariBizColors.omborOrange,
                    ),
                    const SizedBox(height: 12),
                    const Text(
                      'USB Shtrix-kod / DataMatrix Skaner',
                      style: TextStyle(
                        fontSize: 18,
                        fontWeight: FontWeight.w800,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Text(
                      'USB skaner bilan shtrix-kodni o\'qing yoki kodni qo\'lda kiriting va Enter bosing.',
                      textAlign: TextAlign.center,
                      style: TextStyle(
                        fontSize: 13,
                        color: Theme.of(context).colorScheme.onSurfaceVariant,
                      ),
                    ),
                    const SizedBox(height: 18),
                    TextField(
                      controller: _hidCtrl,
                      autofocus: true,
                      decoration: const InputDecoration(
                        labelText: 'Shtrix-kod / Asl Belgisi',
                        hintText: '4780012345678',
                        prefixIcon: Icon(Icons.barcode_reader),
                      ),
                      onSubmitted: (v) {
                        final code = v.trim();
                        if (code.isEmpty) return;
                        if (_continuous) {
                          _hidCtrl.clear();
                          _handleContinuous(code);
                        } else {
                          Navigator.of(context).pop(code);
                        }
                      },
                    ),
                    const SizedBox(height: 16),
                    FilledButton.icon(
                      style: FilledButton.styleFrom(
                        backgroundColor: BariBizColors.omborOrange,
                        foregroundColor: Colors.white,
                        minimumSize: const Size.fromHeight(48),
                      ),
                      onPressed: () {
                        final code = _hidCtrl.text.trim();
                        if (code.isEmpty) return;
                        if (_continuous) {
                          _hidCtrl.clear();
                          _handleContinuous(code);
                        } else {
                          Navigator.of(context).pop(code);
                        }
                      },
                      icon: const Icon(Icons.check),
                      label: const Text('TOPISH'),
                    ),
                    if (_continuous) ...[
                      const SizedBox(height: 12),
                      _feedbackStrip(),
                      _doneButton(),
                    ],
                  ],
                ),
              ),
            ),
          ),
          ),
        ),
      );
    }

    final ctrl = _scannerController!;
    final frameWidth = widget.isPairingQr ? 256.0 : 284.0;
    final frameHeight = widget.isPairingQr ? 256.0 : 186.0;
    final accentColor = _flashSuccess
        ? BariBizColors.kassaEmerald
        : (widget.isPairingQr
            ? BariBizColors.kassaEmerald
            : BariBizColors.omborOrange);

    return Scaffold(
      backgroundColor: Colors.black,
      appBar: AppBar(
        backgroundColor: Colors.black,
        foregroundColor: Colors.white,
        elevation: 0,
        title: Text(
          widget.title,
          style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w800),
        ),
        actions: [
          ValueListenableBuilder<MobileScannerState>(
            valueListenable: ctrl,
            builder: (_, state, _) {
              final isOn = state.torchState == TorchState.on;
              final unavailable =
                  state.isRunning && state.torchState == TorchState.unavailable;
              return IconButton(
                tooltip: 'Fonar (Chiroq)',
                onPressed: unavailable ? null : _toggleTorch,
                icon: Icon(
                  isOn ? Icons.flash_on_rounded : Icons.flash_off_rounded,
                  color: isOn ? Colors.amber : Colors.white,
                ),
              );
            },
          ),
          IconButton(
            tooltip: 'Qo\'lda kiritish',
            icon: const Icon(Icons.keyboard_alt_outlined),
            onPressed: _enterManually,
          ),
        ],
      ),
      body: Stack(
        fit: StackFit.expand,
        children: [
          MobileScanner(
            controller: ctrl,
            tapToFocus: true,
            onDetect: _onDetect,
            placeholderBuilder: (_) => const Center(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  CircularProgressIndicator(color: BariBizColors.omborOrange),
                  SizedBox(height: 12),
                  Text(
                    'Kamera ochilmoqda...',
                    style: TextStyle(
                      color: Colors.white70,
                      fontSize: 13,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ],
              ),
            ),
            errorBuilder: (_, error) {
              final msg = switch (error.errorCode) {
                MobileScannerErrorCode.permissionDenied =>
                  'Kamera ruxsati berilmagan. Telefon sozlamalaridan ruxsat bering.',
                MobileScannerErrorCode.unsupported =>
                  'Ushbu qurilmada kamera skaneri qo\'llab-quvvatlanmaydi.',
                _ => 'Kamera band yoki ochilmadi. Qayta urinib ko\'ring.',
              };
              return Center(
                child: Padding(
                  padding: const EdgeInsets.all(28),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      const Icon(
                        Icons.videocam_off_rounded,
                        size: 52,
                        color: BariBizColors.omborOrange,
                      ),
                      const SizedBox(height: 12),
                      Text(
                        msg,
                        textAlign: TextAlign.center,
                        style: const TextStyle(
                          color: Colors.white,
                          fontSize: 14,
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const SizedBox(height: 16),
                      Wrap(
                        spacing: 10,
                        runSpacing: 10,
                        alignment: WrapAlignment.center,
                        children: [
                          FilledButton.icon(
                            style: FilledButton.styleFrom(
                              backgroundColor: BariBizColors.omborOrange,
                              foregroundColor: Colors.white,
                            ),
                            onPressed: _retryCamera,
                            icon: const Icon(Icons.refresh_rounded),
                            label: const Text('Qayta urinish'),
                          ),
                          OutlinedButton.icon(
                            style: OutlinedButton.styleFrom(
                              foregroundColor: Colors.white,
                              side: const BorderSide(color: Colors.white38),
                            ),
                            onPressed: _enterManually,
                            icon: const Icon(Icons.keyboard_alt_outlined),
                            label: const Text("Qo'lda kiritish"),
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              );
            },
          ),

          // Target Viewfinder Frame + Animated Laser Line (IgnorePointer so tapToFocus works!)
          IgnorePointer(
            child: Center(
              child: AnimatedContainer(
                duration: const Duration(milliseconds: 90),
                width: frameWidth,
                height: frameHeight,
                decoration: BoxDecoration(
                  color: _flashSuccess
                      ? BariBizColors.kassaEmerald.withValues(alpha: 0.22)
                      : Colors.transparent,
                  borderRadius: BorderRadius.circular(18),
                  border: Border.all(
                    color: accentColor,
                    width: _flashSuccess ? 4 : 3,
                  ),
                ),
                child: ClipRRect(
                  borderRadius: BorderRadius.circular(15),
                  child: AnimatedBuilder(
                    animation: _laserAnim,
                    builder: (_, _) {
                      return Align(
                        alignment: Alignment(0, -0.82 + _laserAnim.value * 1.64),
                        child: Container(
                          height: 2.5,
                          margin: const EdgeInsets.symmetric(horizontal: 12),
                          decoration: BoxDecoration(
                            color: accentColor.withValues(alpha: 0.9),
                            borderRadius: BorderRadius.circular(2),
                            boxShadow: [
                              BoxShadow(
                                color: accentColor.withValues(alpha: 0.7),
                                blurRadius: 8,
                              ),
                            ],
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ),
            ),
          ),

          // Bottom Quick Controls (Big Flashlight Button + Manual Input + Hint)
          Positioned(
            left: 18,
            right: 18,
            bottom: 24,
            child: SafeArea(
              top: false,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  if (_continuous) ...[
                    _feedbackStrip(),
                    _doneButton(),
                    const SizedBox(height: 10),
                  ],
                  Row(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      ValueListenableBuilder<MobileScannerState>(
                        valueListenable: ctrl,
                        builder: (_, state, _) {
                          final isOn = state.torchState == TorchState.on;
                          return FilledButton.icon(
                            style: FilledButton.styleFrom(
                              backgroundColor: isOn
                                  ? Colors.amber
                                  : Colors.black.withValues(alpha: 0.72),
                              foregroundColor:
                                  isOn ? Colors.black : Colors.white,
                              side: BorderSide(
                                color: isOn ? Colors.amber : Colors.white24,
                              ),
                              padding: const EdgeInsets.symmetric(
                                horizontal: 18,
                                vertical: 11,
                              ),
                              shape: RoundedRectangleBorder(
                                borderRadius: BorderRadius.circular(24),
                              ),
                            ),
                            onPressed: _toggleTorch,
                            icon: Icon(
                              isOn
                                  ? Icons.flashlight_on_rounded
                                  : Icons.flashlight_off_rounded,
                              size: 19,
                            ),
                            label: Text(
                              isOn ? 'Fonar yonib turibdi' : 'Fonar yoqish',
                              style: const TextStyle(
                                fontSize: 13,
                                fontWeight: FontWeight.w800,
                              ),
                            ),
                          );
                        },
                      ),
                      const SizedBox(width: 10),
                      FilledButton.icon(
                        style: FilledButton.styleFrom(
                          backgroundColor: Colors.black.withValues(alpha: 0.72),
                          foregroundColor: Colors.white,
                          side: const BorderSide(color: Colors.white24),
                          padding: const EdgeInsets.symmetric(
                            horizontal: 16,
                            vertical: 11,
                          ),
                          shape: RoundedRectangleBorder(
                            borderRadius: BorderRadius.circular(24),
                          ),
                        ),
                        onPressed: _enterManually,
                        icon: const Icon(Icons.keyboard_alt_outlined, size: 18),
                        label: const Text(
                          "Qo'lda",
                          style: TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w800,
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 14,
                      vertical: 10,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.black.withValues(alpha: 0.72),
                      borderRadius: BorderRadius.circular(14),
                      border: Border.all(
                        color: accentColor.withValues(alpha: 0.45),
                      ),
                    ),
                    child: Text(
                      widget.isPairingQr
                          ? 'Kompyuterdagi Bari Biz! QR-kodini ramkaga qarating'
                          : 'Shtrix-kod (EAN-13), blok kodi yoki Asl Belgisi (DataMatrix) ni ramkaga qarating',
                      textAlign: TextAlign.center,
                      style: const TextStyle(
                        color: Colors.white,
                        fontSize: 12.5,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
