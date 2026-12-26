import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/theme/app_theme.dart';
import '../../core/utils/formatters.dart';
import '../../models/product.dart';

class WriteoffResult {
  const WriteoffResult({required this.qtyBase, required this.reason});

  final int qtyBase;
  final String reason;
}

class WriteoffSheet extends StatefulWidget {
  const WriteoffSheet({super.key, required this.product});

  final Product product;

  @override
  State<WriteoffSheet> createState() => _WriteoffSheetState();
}

class _WriteoffSheetState extends State<WriteoffSheet> {
  late final _qtyCtrl = TextEditingController(
    text: widget.product.isWeighed ? '' : '1',
  );
  final _reasonCtrl = TextEditingController(text: "Singan / muddati o'tgan");
  String? _errorMsg;

  @override
  void dispose() {
    _qtyCtrl.dispose();
    _reasonCtrl.dispose();
    super.dispose();
  }

  void _submit() {
    final weighed = widget.product.isWeighed;
    final parsedQty = weighed
        ? (parseKgToGrams(_qtyCtrl.text) ?? 0)
        : (int.tryParse(_qtyCtrl.text.trim()) ?? 0);
    final q = parsedQty < 0 ? 0 : parsedQty;
    if (q <= 0) {
      setState(
        () => _errorMsg = "Spisaniye miqdori 0 dan katta bo'lishi kerak",
      );
      return;
    }
    if (weighed && q > kMaxWeighedGrams) {
      setState(() => _errorMsg = weighedLimitMessage(widget.product.unit));
      return;
    }
    if (q > widget.product.stockQty) {
      setState(
        () => _errorMsg =
            "Omborda faqat ${widget.product.formatQty(widget.product.stockQty)} qoldiq bor!",
      );
      return;
    }
    Navigator.of(context)
        .pop(WriteoffResult(qtyBase: q, reason: _reasonCtrl.text.trim()));
  }

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: EdgeInsets.only(
        left: 16,
        right: 16,
        top: 14,
        bottom: MediaQuery.of(context).viewInsets.bottom + 20,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Chiqim / Spisaniye: ${widget.product.name}',
            style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w800),
          ),
          Text(
            'Mavjud qoldiq: ${widget.product.formatQty(widget.product.stockQty)}',
            style: TextStyle(
              fontSize: 12,
              color: Theme.of(context).colorScheme.onSurfaceVariant,
            ),
          ),
          if (_errorMsg != null) ...[
            const SizedBox(height: 8),
            Text(
              _errorMsg!,
              style: const TextStyle(
                fontSize: 12,
                fontWeight: FontWeight.w700,
                color: BariBizColors.danger,
              ),
            ),
          ],
          const SizedBox(height: 12),
          TextField(
            controller: _qtyCtrl,
            keyboardType: widget.product.isWeighed
                ? const TextInputType.numberWithOptions(decimal: true)
                : TextInputType.number,
            inputFormatters: [
              widget.product.isWeighed
                  ? FilteringTextInputFormatter.allow(RegExp(r'[0-9.,]'))
                  : FilteringTextInputFormatter.digitsOnly,
              LengthLimitingTextInputFormatter(
                widget.product.isWeighed ? 13 : 6,
              ),
            ],
            decoration: InputDecoration(
              labelText: widget.product.isWeighed
                  ? 'Miqdor (${widget.product.unit})'
                  : 'Miqdor (dona)',
            ),
            onChanged: (_) {
              if (_errorMsg != null) setState(() => _errorMsg = null);
            },
          ),
          const SizedBox(height: 10),
          TextField(
            controller: _reasonCtrl,
            decoration: const InputDecoration(labelText: 'Sabab'),
          ),
          const SizedBox(height: 14),
          FilledButton.icon(
            style: FilledButton.styleFrom(
              backgroundColor: BariBizColors.danger,
              foregroundColor: Colors.white,
              minimumSize: const Size.fromHeight(48),
            ),
            onPressed: widget.product.stockQty <= 0 ? null : _submit,
            icon: const Icon(Icons.remove_circle_outline),
            label: const Text(
              'SPISANIYE QILISH',
              style: TextStyle(fontWeight: FontWeight.w800),
            ),
          ),
        ],
      ),
    );
  }
}
