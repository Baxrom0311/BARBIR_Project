// Fill in real contacts when known. Empty values hide the contact block.
export const CONTACT = {
  phone: '+998935580311',
  telegram: '@Baxrom0311',
  email: '',
}
export const SITE_URL = 'https://baribiz.uz/'
// Kassa (Windows) installer. The file is not in the repo: the deploy copies the CI artifact "BariBiz-Setup"
// to /srv/baribiz-site/yuklab-olish/ (BariBiz-Setup.exe + BariBiz-Setup.json), see docs/ops/README.md.
// Empty = "ask support" with the contacts above.
export const KASSA_DOWNLOAD_URL = '/yuklab-olish/BariBiz-Setup.exe'
// Manifest written by scripts/build_installer.ps1: {"version","file","sha256","size"}.
export const KASSA_MANIFEST_URL = '/yuklab-olish/BariBiz-Setup.json'
// Page with the download button, checksum, requirements and install steps.
export const KASSA_DOWNLOAD_PAGE = '/yuklab-olish'
