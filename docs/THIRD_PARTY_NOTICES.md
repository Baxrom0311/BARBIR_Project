# Uchinchi tomon kutubxonalari (Third-party notices)

Bari Biz! (BARIBR / SAVDO PRO) quyidagi ochiq kodli kutubxonalardan foydalanadi. Ro'yxat asosiy (to'g'ridan-to'g'ri) bog'liqliklarni va litsenziya jihatidan e'tiborli bilvosita bog'liqliklarni o'z ichiga oladi. Har bir kutubxonaning to'liq litsenziya matni uning manba repozitoriyasida.

Bu hujjat huquqiy maslahat emas.

Qanday tuzilgan (2026-12-28): litsenziyalar manifestlardan o'qildi: Rust uchun `desktop/Cargo.lock` dagi versiyalar va ularning `Cargo.toml` dagi `license` maydoni, Go uchun `backend/go.mod` dagi versiyalar va modullarning `LICENSE` fayli, Flutter uchun `mobile/pubspec.lock` dagi versiyalar va paketlarning `LICENSE` fayli. Belgilar: **[T]** manifest yoki LICENSE fayli o'qildi, **[N]** o'qilmadi (umumiy ma'lumotga asoslangan, tekshirish kerak), **noma'lum** aniqlanmadi.

## 1. Slint (desktop GUI): Royalty-free litsenziya va atribusiya

- Slint 1.19.0 (`slint`, `slint-build`, `i-slint-*`) uchta litsenziyada tarqatiladi: `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` [T].
- Bari Biz! desktop ilovasi Slint'ni **Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0** asosida ishlatadi.
- Bu litsenziya atribusiya talab qiladi. Biz uni shunday bajaramiz: Ombor -> Sozlamalar -> **Dastur haqida** bo'limida Slint'ning standart `AboutSlint` vidjeti ko'rsatiladi (`desktop/ui/screens/analytics_settings_tab.slint`).
- Litsenziya matni: https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md
- Eslatma: Royalty-free litsenziya embedded tizimlarni istisno qiladi. Oddiy Windows monoblok (umumiy maqsadli kompyuter) desktop deb hisoblanadi, bu bizning talqinimiz. Dastur apparat bilan birga "kassa apparati" sifatida sotilsa, Slint bilan aniqlashtirish kerak (`docs/research/pos-opensource.md`, 4.3-bo'lim).

## 2. Desktop (Rust, `desktop/`)

| Kutubxona | Versiya | Litsenziya | |
|---|---|---|---|
| slint, slint-build | 1.19.0 | GPL-3.0-only OR Slint Royalty-free 2.0 OR Slint Software 3.0 (Royalty-free 2.0 asosida) | [T] |
| rusqlite | 0.32.1 | MIT | [T] |
| libsqlite3-sys (SQLite ichida) | 0.30.1 | MIT; SQLite o'zi public domain | [T] |
| tokio | 1.54.1 | MIT | [T] |
| reqwest (rustls-tls) | 0.12.28 | MIT OR Apache-2.0 | [T] |
| hyper | 1.12.0 | MIT | [T] |
| rustls | 0.23.46 | Apache-2.0 OR ISC OR MIT | [T] |
| rustls-webpki | 0.103.x | ISC | [T] |
| ring | 0.17.14 | Apache-2.0 AND ISC | [T] |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 | [T] |
| serde, serde_json | 1.0.229 / 1.0.154 | MIT OR Apache-2.0 | [T] |
| uuid | 1.29.3 | Apache-2.0 OR MIT | [T] |
| chrono | 0.4.45 | MIT OR Apache-2.0 | [T] |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | [T] |
| tracing, tracing-subscriber | 0.1.44 / 0.3.23 | MIT | [T] |
| **serialport** | 4.10.1 | **MPL-2.0** | [T] |
| qrcode | 0.14.1 | MIT OR Apache-2.0 | [T] |
| ed25519-dalek, curve25519-dalek | 2.2.0 / 4.1.3 | BSD-3-Clause | [T] |
| sha2 | 0.10.9 | MIT OR Apache-2.0 | [T] |
| base64 | 0.22.1 | MIT OR Apache-2.0 | [T] |
| windows (faqat Windows) | 0.58.0 | MIT OR Apache-2.0 | [N] |
| skia-safe (Slint renderer) | 0.157.0 | MIT | [T] |
| femtovg (Slint renderer) | 0.28.0 | MIT OR Apache-2.0 | [T] |
| winit (Slint oyna tizimi) | 0.30.13 | Apache-2.0 | [T] |
| i-slint-backend-testing (faqat testlar) | 1.19.0 | Slint bilan bir xil | [T] |

**serialport (MPL-2.0).** Biz serialport kodini o'zgartirmaymiz. MPL-2.0 bo'yicha binar tarqatilganda MPL fayllarining manba kodi qayerdan olinishini bildirish kerak. Manba kodi: https://github.com/serialport/serialport-rs (versiya 4.10.1, crates.io: https://crates.io/crates/serialport/4.10.1). Bu havola dasturning "Dastur haqida" bo'limida ham ko'rsatiladi.

**Bilvosita bog'liqliklar.** `desktop/Cargo.lock` dagi 646 paket ichida MIT/Apache'dan boshqa litsenziyalilari: BSD-2/BSD-3 (tiny-skia, subtle, arrayref, bindgen va boshqalar), ISC (libloading, untrusted), Zlib (slotmap, foldhash, zlib-rs), BSL-1.0 (clipboard-win, error-code), Unicode-3.0 (icu_*, zerovec, yoke, tinystr va boshqalar), CDLA-Permissive-2.0 (webpki-roots), MPL-2.0 (faqat serialport) [T: mahalliy crates.io keshidan]. GPL/LGPL faqat muqobil variant sifatida uchraydi (masalan `r-efi`: `MIT OR Apache-2.0 OR LGPL-2.1-or-later`), majburiy emas. Bir nechta paket mahalliy keshda yo'q edi, ular tekshirilmadi. Avtomatik nazorat uchun CI'ga `cargo deny check licenses` qo'shish tavsiya etiladi.

**Shriftlar.** Slint ichiga o'rnatilgan shriftlar bo'lishi mumkin (masalan, zaxira shrift). Ularning litsenziyasi bu hujjatda tekshirilmadi: **noma'lum**.

## 3. Backend (Go, `backend/`)

| Modul | Versiya | Litsenziya | |
|---|---|---|---|
| github.com/jackc/pgx/v5 | v5.7.2 | MIT | [T] |
| github.com/jackc/puddle/v2 | v2.2.2 | MIT | [T] |
| github.com/jackc/pgpassfile | v1.0.0 | MIT | [T] |
| github.com/jackc/pgservicefile | v0.0.0-20240606120523 | MIT | [T] |
| gopkg.in/telebot.v3 | v3.3.8 | MIT | [T] |
| gopkg.in/yaml.v3 | v3.0.1 | MIT va Apache-2.0 (fayllarga qarab) | [T] |
| filippo.io/age | v1.2.1 | BSD-3-Clause | [T] |
| github.com/skip2/go-qrcode | v0.0.0-20200617195104 | MIT | [T] |
| golang.org/x/crypto | v0.31.0 | BSD-3-Clause | [T] |
| golang.org/x/sync, x/text | v0.10.0 / v0.21.0 | BSD-3-Clause | [T] |
| golang.org/x/sys | v0.28.0 | BSD-3-Clause | [N] |
| Go standart kutubxonasi | 1.22+ | BSD-3-Clause | [N] |

Backend server sifatida ishlaydi va foydalanuvchilarga binar tarqatilmaydi. Shunga qaramay atribusiya shu yerda saqlanadi.

## 4. Mobil ilova (Flutter, `mobile/`)

| Paket | Versiya | Litsenziya | |
|---|---|---|---|
| Flutter SDK, Dart SDK | — | BSD-3-Clause | [N] |
| http | 1.6.0 | BSD-3-Clause | [T] |
| shared_preferences | 2.5.6 | BSD-3-Clause | [T: 2.5.5 LICENSE o'qildi] |
| flutter_secure_storage | 9.2.4 | BSD-3-Clause | [T] |
| mobile_scanner | 7.5.0 | BSD-3-Clause | [T] |
| device_info_plus | 11.5.0 | BSD-3-Clause | [T] |
| image_picker | 1.1.2 | BSD-3-Clause (Flutter Authors) | [T] |
| cupertino_icons | 1.0.9 | MIT | [T] |

**mobile_scanner eslatmasi.** Android'da mobile_scanner odatda Google ML Kit barcode scanning'dan foydalanadi. ML Kit ochiq kodli emas, u Google'ning ML Kit shartlari asosida beriladi. iOS'da Apple Vision ishlatiladi [N]. Ilova do'konlarga chiqarilganda bu shartlarni tekshirish kerak.

Flutter ilovasida `showLicensePage` (yoki `LicenseRegistry`) orqali barcha paketlarning litsenziyalari avtomatik yig'iladi. Mobil ilovada litsenziyalar sahifasini ochish imkoniyati bor-yo'qligi bu hujjatda tekshirilmadi.

## 5. Web panel (`web/`)

Asosiy paketlar: vue, vue-router, @unhead/vue, vite-ssg, tailwindcss (bularning hammasi odatda MIT) [N]. `web/package.json` da litsenziyalar alohida tekshirilmadi.

## Yangilash

Bog'liqlik qo'shilganda yoki yangilanganda shu faylni va "Dastur haqida" bo'limidagi qisqa ro'yxatni (`desktop/ui/screens/analytics_settings_tab.slint`, 8-bo'lim) yangilang.
