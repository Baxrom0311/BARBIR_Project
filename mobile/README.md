# Bari Biz! — Yagona Flutter Ilova (Android + iOS + Windows Desktop)

Bari Biz! POS va Ombor tizimining yagona kodli (Single Codebase) Flutter ilovasi:
- **Windows Desktop (1024×768+):** Ikki rolli sidebar (**KASSIR — Yashil** ↔ **OMBOR / ADMIN — To‘q sariq + 4 raqamli PIN**), `F2` shtrix-kod skaneri, 2 ta parallel savat (`Chek #1 / #2`), X/Z-hisobot, Vozvrat, Cheklar tarixi va 80mm chek ko‘rinishi.
- **Android / iOS Mobil:** Kamera **EAN-13 / Blok / Asl Belgisi (DataMatrix)** skaneri bilan **Ombor Inventarizatsiyasi**, Mobil Kassa, Ombor + Tezkor Kirim, Do‘kon Egasi Nazorati.
- **100% Oflayn + Go Cloud Sync Server:** Barcha 6 ta hodisa (`product_upsert`, `sale`, `stock_intake`, `shift_close`, `writeoff`, `inventory_audit`) oflayn saqlanadi va Go Server + Telegram Bot’ga sinxronlanadi.

## Tekshirish va Ishga tushirish
```bash
cd mobile
flutter pub get
flutter analyze
flutter test

# Android emulyator / telefonda:
flutter run

# Release Android APK:
flutter build apk --release

# Windows Desktop (.exe — Visual Studio C++ Desktop workload kerak):
flutter build windows --release
```
