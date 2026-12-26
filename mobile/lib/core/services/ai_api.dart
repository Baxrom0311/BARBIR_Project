import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:http/http.dart' as http;

import '../../models/product.dart';
import '../../models/receipt_draft.dart';
import 'sync_logic.dart';

/// Bump to make every shop consent again before photos go to the external AI service.
const String kAiConsentVersion = 'ai-v1';

const int kMaxReceiptImages = 3;
const int kMaxReceiptImageBytes = 8 * 1024 * 1024;

class AiImage {
  const AiImage(this.bytes, {this.mime = 'image/jpeg'});
  final Uint8List bytes;
  final String mime;
}

enum AiError {
  invalidImage,
  tooManyImages,
  imageTooLarge,
  quotaExceeded,
  rateLimited,
  notConfigured,
  providerFailed,
  timeout,
  network,
  sessionRevoked,
  unauthorized,
  badResponse,
  consentRequired,
  balanceEmpty,
  keyInvalid,
}

/// Uzbek text for every error (quota text needs the usage block).
String aiErrorMessage(AiError e, {AiUsage? usage, int? retryAfterSec}) {
  switch (e) {
    case AiError.quotaExceeded:
      final u = usage;
      return u == null
          ? 'Oylik AI limiti tugadi. Tarifni yangilang.'
          : 'Oylik AI limiti tugadi (${u.scansUsed}/${u.scansLimit}). Tarifni yangilang.';
    case AiError.notConfigured:
      return 'AI hozircha ulanmagan';
    case AiError.rateLimited:
      return retryAfterSec == null
          ? "Juda ko'p so'rov. Birozdan keyin qayta urinib ko'ring"
          : "Juda ko'p so'rov. $retryAfterSec soniyadan keyin qayta urinib ko'ring";
    case AiError.invalidImage:
      return "Rasm o'qilmadi. Boshqa rasm tanlang";
    case AiError.tooManyImages:
      return "Bitta hujjat uchun ko'pi bilan $kMaxReceiptImages ta rasm";
    case AiError.imageTooLarge:
      return 'Rasm juda katta (8 MB dan oshmasin)';
    case AiError.providerFailed:
      return "AI xizmati javob bermadi. Qayta urinib ko'ring";
    case AiError.timeout:
      return "Javob kechikdi. Qayta urinib ko'ring";
    case AiError.network:
      return "Internet yo'q yoki server bilan aloqa uzildi. Qayta urinib ko'ring";
    case AiError.sessionRevoked:
      return kSessionRevokedMessage;
    case AiError.unauthorized:
      return "Ruxsat yo'q. Qurilmani qayta ulang";
    case AiError.consentRequired:
      return "AI xizmatiga yuborish uchun rozilik kerak";
    case AiError.balanceEmpty:
      return "AI hisobida mablag' tugadi. Administratorga xabar bering";
    case AiError.keyInvalid:
      return "AI kaliti noto'g'ri. Administratorga xabar bering";
    case AiError.badResponse:
      return "Server noto'g'ri javob berdi. Qayta urinib ko'ring";
  }
}

/// Errors where the user can simply try again with the same photos.
bool aiErrorRetryable(AiError e) =>
    e == AiError.timeout ||
    e == AiError.network ||
    e == AiError.providerFailed ||
    e == AiError.badResponse ||
    e == AiError.rateLimited;

class AiResult<T> {
  const AiResult.ok(this.value, {this.usage})
    : error = null,
      retryAfterSec = null;
  const AiResult.fail(this.error, {this.usage, this.retryAfterSec})
    : value = null;

  final T? value;
  final AiError? error;
  final AiUsage? usage;
  final int? retryAfterSec;

  bool get ok => error == null;

  String get message =>
      aiErrorMessage(error!, usage: usage, retryAfterSec: retryAfterSec);
}

Map<String, String> _headers(String token, String deviceId) => {
  'Content-Type': 'application/json; charset=utf-8',
  'Accept': 'application/json',
  'X-Device-ID': deviceId,
  if (token.trim().isNotEmpty) 'Authorization': 'Bearer ${token.trim()}',
};

String _base(String baseUrl) => baseUrl.trim().replaceAll(RegExp(r'/+$'), '');

String? _errorCode(String body) {
  try {
    final j = jsonDecode(body);
    return j is Map ? j['error']?.toString() : null;
  } on Object {
    return null;
  }
}

AiUsage? _usageOf(String body) {
  try {
    final j = jsonDecode(body);
    if (j is! Map) return null;
    return AiUsage.fromJson(j['usage'] ?? j);
  } on Object {
    return null;
  }
}

/// Maps a server error body code (`ai_balance_empty` 402, `ai_key_invalid` 502, `ai_rate_limited` 429,
/// `ai_timeout` 504) to an [AiError]; null for any other code.
AiError? aiErrorFromCode(String? code) => switch (code) {
  'ai_balance_empty' => AiError.balanceEmpty,
  'ai_key_invalid' => AiError.keyInvalid,
  'ai_rate_limited' => AiError.rateLimited,
  'ai_timeout' => AiError.timeout,
  _ => null,
};

/// Short Uzbek message for a failed AI response (status + raw body), or null when the code is unknown.
String? aiServerErrorMessage(int status, String body, {int? retryAfterSec}) {
  final e =
      aiErrorFromCode(_errorCode(body)) ??
      (status == 402 ? AiError.balanceEmpty : null);
  return e == null ? null : aiErrorMessage(e, retryAfterSec: retryAfterSec);
}

AiResult<T> _failure<T>(http.Response r) {
  final byCode = aiErrorFromCode(_errorCode(r.body));
  if (byCode != null && byCode != AiError.rateLimited) {
    return AiResult.fail(byCode);
  }
  switch (r.statusCode) {
    case 402:
      return const AiResult.fail(AiError.balanceEmpty);
    case 400:
      return AiResult.fail(switch (_errorCode(r.body)) {
        'too_many_images' => AiError.tooManyImages,
        'image_too_large' => AiError.imageTooLarge,
        'ai_consent_required' => AiError.consentRequired,
        _ => AiError.invalidImage,
      });
    case 401:
      return AiResult.fail(
        isSessionRevokedBody(r.body)
            ? AiError.sessionRevoked
            : AiError.unauthorized,
      );
    case 403:
      return const AiResult.fail(AiError.unauthorized);
    case 429:
      if (_errorCode(r.body) == 'ai_quota_exceeded') {
        return AiResult.fail(AiError.quotaExceeded, usage: _usageOf(r.body));
      }
      return AiResult.fail(
        AiError.rateLimited,
        retryAfterSec: int.tryParse(r.headers['retry-after'] ?? ''),
      );
    case 503:
      return const AiResult.fail(AiError.notConfigured);
    case 504:
      return const AiResult.fail(AiError.timeout);
    case 502:
      return const AiResult.fail(AiError.providerFailed);
    default:
      return const AiResult.fail(AiError.providerFailed);
  }
}

Future<AiResult<T>> _guard<T>(Future<AiResult<T>> Function() call) async {
  try {
    return await call();
  } on TimeoutException {
    return const AiResult.fail(AiError.timeout);
  } on SocketException {
    return const AiResult.fail(AiError.network);
  } on http.ClientException {
    return const AiResult.fail(AiError.network);
  } on FormatException {
    return const AiResult.fail(AiError.badResponse);
  }
}

/// `POST /api/v1/ai/receipt`. Nothing is stored locally; the draft is only a proposal.
Future<AiResult<ReceiptDraft>> scanReceiptRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
  required List<AiImage> images,
  required List<Product> products,
  required String? consent,
  Duration timeout = const Duration(seconds: 70),
}) async {
  // No consent, nothing leaves the phone.
  if (consent == null || consent.isEmpty) {
    return const AiResult.fail(AiError.consentRequired);
  }
  if (images.isEmpty) return const AiResult.fail(AiError.invalidImage);
  if (images.length > kMaxReceiptImages) {
    return const AiResult.fail(AiError.tooManyImages);
  }
  if (images.any((i) => i.bytes.length > kMaxReceiptImageBytes)) {
    return const AiResult.fail(AiError.imageTooLarge);
  }
  return _guard(() async {
    final resp = await client
        .post(
          Uri.parse('${_base(baseUrl)}/api/v1/ai/receipt'),
          headers: _headers(token, deviceId),
          body: jsonEncode({
            'consent': consent,
            'images': [
              for (final i in images)
                {'mime': i.mime, 'data_base64': base64Encode(i.bytes)},
            ],
          }),
        )
        .timeout(timeout);
    if (resp.statusCode != 200) return _failure<ReceiptDraft>(resp);
    final draft = ReceiptDraft.parse(resp.body, products);
    if (draft == null) return const AiResult.fail(AiError.badResponse);
    return AiResult.ok(draft, usage: draft.usage);
  });
}

/// `GET /api/v1/ai/usage`.
Future<AiResult<AiUsage>> fetchAiUsageRequest({
  required http.Client client,
  required String baseUrl,
  required String token,
  required String deviceId,
}) {
  return _guard(() async {
    final resp = await client
        .get(
          Uri.parse('${_base(baseUrl)}/api/v1/ai/usage'),
          headers: _headers(token, deviceId),
        )
        .timeout(const Duration(seconds: 8));
    if (resp.statusCode != 200) return _failure<AiUsage>(resp);
    final u = _usageOf(resp.body);
    if (u == null) return const AiResult.fail(AiError.badResponse);
    return AiResult.ok(u, usage: u);
  });
}

/// `image/png` when the bytes start with the PNG signature, else `image/jpeg`.
String sniffImageMime(Uint8List b) {
  if (b.length > 4 &&
      b[0] == 0x89 &&
      b[1] == 0x50 &&
      b[2] == 0x4E &&
      b[3] == 0x47) {
    return 'image/png';
  }
  return 'image/jpeg';
}
