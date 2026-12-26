import 'dart:typed_data';

import 'package:flutter/material.dart';
import 'package:image_picker/image_picker.dart';

import '../../../core/services/ai_api.dart';
import '../../../core/state/app_controller.dart';
import '../../../core/theme/app_theme.dart';
import '../../../models/receipt_draft.dart';
import 'ai_consent_dialog.dart';
import 'receipt_review_screen.dart';

/// Step 1 of "Chekdan kirim (AI)": pick 1..3 photos of one document, send them, open the review.
class ReceiptEntryScreen extends StatefulWidget {
  const ReceiptEntryScreen({super.key, required this.controller});

  final AppController controller;

  @override
  State<ReceiptEntryScreen> createState() => _ReceiptEntryScreenState();
}

class _ReceiptEntryScreenState extends State<ReceiptEntryScreen> {
  final _photos = <Uint8List>[];
  final _picker = ImagePicker();
  AiUsage? _usage;
  bool _scanning = false;
  int _run = 0;
  AiResult<ReceiptDraft>? _failed;

  @override
  void initState() {
    super.initState();
    _loadUsage();
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      if (!mounted) return;
      if (!await ensureAiConsent(context, widget.controller) && mounted) {
        Navigator.of(context).pop();
      }
    });
  }

  Future<void> _loadUsage() async {
    final r = await widget.controller.fetchAiUsage();
    if (!mounted) return;
    if (r.ok) setState(() => _usage = r.value);
  }

  Future<void> _pick(ImageSource source) async {
    if (_photos.length >= kMaxReceiptImages || _scanning) return;
    try {
      // Downscale (longest side <= 2000 px) and re-encode as JPEG ~80 on the phone before upload.
      final x = await _picker.pickImage(
        source: source,
        maxWidth: 2000,
        maxHeight: 2000,
        imageQuality: 80,
        requestFullMetadata: false,
      );
      if (x == null) return;
      final bytes = await x.readAsBytes();
      if (!mounted) return;
      if (bytes.length > kMaxReceiptImageBytes) {
        _snack(aiErrorMessage(AiError.imageTooLarge));
        return;
      }
      setState(() {
        _photos.add(bytes);
        _failed = null;
      });
    } catch (_) {
      if (mounted) _snack("Rasmni olib bo'lmadi. Kamera ruxsatini tekshiring");
    }
  }

  void _snack(String m) => ScaffoldMessenger.of(context).showSnackBar(
    SnackBar(content: Text(m), backgroundColor: BariBizColors.danger),
  );

  Future<void> _scan() async {
    if (_photos.isEmpty || _scanning) return;
    if (!await ensureAiConsent(context, widget.controller)) return;
    if (!mounted) return;
    final run = ++_run;
    setState(() {
      _scanning = true;
      _failed = null;
    });
    final r = await widget.controller.scanReceipt([
      for (final p in _photos) AiImage(p, mime: sniffImageMime(p)),
    ]);
    if (!mounted || run != _run) return; // cancelled
    if (r.usage != null) _usage = r.usage;
    if (!r.ok) {
      if (r.error == AiError.consentRequired) {
        setState(() => _scanning = false);
        await _scan(); // re-asks the dialog; sends nothing if declined
        return;
      }
      setState(() {
        _scanning = false;
        _failed = r;
      });
      return;
    }
    setState(() => _scanning = false);
    final approved = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) =>
            ReceiptReviewScreen(controller: widget.controller, draft: r.value!),
      ),
    );
    if (!mounted) return;
    if (approved == true) {
      Navigator.of(context).pop(true);
    } else {
      _loadUsage();
    }
  }

  void _cancel() {
    _run++;
    setState(() => _scanning = false);
  }

  @override
  Widget build(BuildContext context) {
    final cs = Theme.of(context).colorScheme;
    final exhausted = _usage?.exhausted ?? false;
    final full = _photos.length >= kMaxReceiptImages;
    return Scaffold(
      appBar: AppBar(
        title: const Text(
          'Chekdan kirim (AI)',
          style: TextStyle(fontWeight: FontWeight.w900),
        ),
      ),
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (_usage != null)
            Text(
              _usage!.label,
              key: const Key('ai_usage'),
              style: TextStyle(
                fontWeight: FontWeight.w800,
                color: exhausted ? BariBizColors.danger : cs.onSurfaceVariant,
              ),
            ),
          const SizedBox(height: 8),
          Container(
            padding: const EdgeInsets.all(10),
            decoration: BoxDecoration(
              color: BariBizColors.omborOrange.withValues(alpha: 0.1),
              borderRadius: BorderRadius.circular(10),
            ),
            child: const Text(
              "Chek yoki nakladnoy rasmini oling (1-3 ta). Rasm tashqi AI xizmatiga yuboriladi. "
              "Natija faqat taklif: siz tekshirib tasdiqlamaguncha omborga hech narsa yozilmaydi.",
              style: TextStyle(fontSize: 12.5),
            ),
          ),
          const SizedBox(height: 12),
          if (_photos.isNotEmpty)
            SizedBox(
              height: 120,
              child: ListView.separated(
                scrollDirection: Axis.horizontal,
                itemCount: _photos.length,
                separatorBuilder: (_, _) => const SizedBox(width: 8),
                itemBuilder: (_, i) => Stack(
                  children: [
                    ClipRRect(
                      borderRadius: BorderRadius.circular(10),
                      child: Image.memory(
                        _photos[i],
                        width: 90,
                        height: 120,
                        fit: BoxFit.cover,
                      ),
                    ),
                    if (!_scanning)
                      Positioned(
                        top: 0,
                        right: 0,
                        child: IconButton.filled(
                          visualDensity: VisualDensity.compact,
                          iconSize: 16,
                          tooltip: "Rasmni olib tashlash",
                          onPressed: () => setState(() => _photos.removeAt(i)),
                          icon: const Icon(Icons.close_rounded),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          const SizedBox(height: 12),
          Row(
            children: [
              Expanded(
                child: OutlinedButton.icon(
                  onPressed: full || _scanning
                      ? null
                      : () => _pick(ImageSource.camera),
                  icon: const Icon(Icons.photo_camera_outlined),
                  label: const Text('Kamera'),
                ),
              ),
              const SizedBox(width: 8),
              Expanded(
                child: OutlinedButton.icon(
                  onPressed: full || _scanning
                      ? null
                      : () => _pick(ImageSource.gallery),
                  icon: const Icon(Icons.photo_library_outlined),
                  label: const Text('Galereya'),
                ),
              ),
            ],
          ),
          if (full)
            const Padding(
              padding: EdgeInsets.only(top: 6),
              child: Text(
                "Eng ko'pi bilan 3 ta rasm",
                style: TextStyle(fontSize: 12),
              ),
            ),
          const SizedBox(height: 16),
          if (_failed != null) _errorBox(_failed!),
          if (_scanning)
            Column(
              children: [
                const LinearProgressIndicator(),
                const SizedBox(height: 8),
                const Text(
                  "Chek o'qilmoqda...",
                  style: TextStyle(fontWeight: FontWeight.w800),
                ),
                TextButton(
                  onPressed: _cancel,
                  child: const Text('Bekor qilish'),
                ),
              ],
            )
          else
            FilledButton.icon(
              style: FilledButton.styleFrom(
                backgroundColor: BariBizColors.omborOrange,
                foregroundColor: Colors.white,
                minimumSize: const Size.fromHeight(50),
              ),
              onPressed: _photos.isEmpty || exhausted ? null : _scan,
              icon: const Icon(Icons.auto_awesome_rounded),
              label: Text(_failed != null ? "Qayta urinish" : "O'qish"),
            ),
          if (exhausted)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(
                aiErrorMessage(AiError.quotaExceeded, usage: _usage),
                style: const TextStyle(
                  color: BariBizColors.danger,
                  fontWeight: FontWeight.w700,
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _errorBox(AiResult<ReceiptDraft> r) {
    return Container(
      margin: const EdgeInsets.only(bottom: 10),
      padding: const EdgeInsets.all(10),
      decoration: BoxDecoration(
        color: BariBizColors.danger.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: BariBizColors.danger.withValues(alpha: 0.4)),
      ),
      child: Text(
        r.message,
        key: const Key('ai_error'),
        style: const TextStyle(
          color: BariBizColors.danger,
          fontWeight: FontWeight.w700,
        ),
      ),
    );
  }
}
