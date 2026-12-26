#!/usr/bin/env bash
# Signs a BariBiz.exe release for the in-app updater (Ed25519, needs OpenSSL 3.x).
#
#   scripts/sign_update.sh <BariBiz.exe> <version> [private-key.pem]
#
# The private key comes from the 3rd argument or, if absent, from the UPDATE_SIGNING_KEY environment
# variable (PEM text; this is how the GitHub workflow passes the repository secret).
# Writes next to the exe:
#   <exe>.sha256   "<sha256 hex>  <file name>"      (the updater reads the first word)
#   <exe>.sig      base64 of the raw 64 byte Ed25519 signature over the text "<sha256 hex>:<version>"
# The matching public key goes into UPDATE_PUBKEY in desktop/src/updater.rs (see docs/RELEASING.md).
set -euo pipefail

exe="${1:?usage: sign_update.sh <BariBiz.exe> <version> [private-key.pem]}"
version="${2:?usage: sign_update.sh <BariBiz.exe> <version> [private-key.pem]}"
version="${version#v}"
key="${3:-}"
keytmp=""
msg=""
cleanup() {
  [ -n "$keytmp" ] && rm -f "$keytmp"
  [ -n "$msg" ] && rm -f "$msg" "${msg}.sig"
  return 0
}
trap cleanup EXIT

if [ -z "$key" ]; then
  if [ -z "${UPDATE_SIGNING_KEY:-}" ]; then
    echo "sign_update.sh: no private key (3rd argument or UPDATE_SIGNING_KEY)" >&2
    exit 2
  fi
  keytmp="$(mktemp)"
  printf '%s\n' "$UPDATE_SIGNING_KEY" > "$keytmp"
  key="$keytmp"
fi

sha="$(openssl dgst -sha256 -r "$exe" | cut -d' ' -f1 | tr 'A-Z' 'a-z')"
printf '%s  %s\n' "$sha" "$(basename "$exe")" > "${exe}.sha256"

msg="$(mktemp)"
printf '%s:%s' "$sha" "$version" > "$msg"
openssl pkeyutl -sign -inkey "$key" -rawin -in "$msg" -out "${msg}.sig"
openssl base64 -A -in "${msg}.sig" > "${exe}.sig"
echo "signed ${exe} version=${version} sha256=${sha}"
