#!/usr/bin/env bash
# Import a base64-encoded PKCS#12 code-signing certificate into a fresh keychain and print the
# SHA-1 fingerprint of the imported identity, for use as `CODESIGN_IDENTITY` in
# `scripts/bundle-macos-app.sh`.
#
# Usage:
#   MACOS_SIGNING_CERT_P12=<base64> MACOS_SIGNING_CERT_PASSWORD=<password> \
#     scripts/import-macos-signing-identity.sh <keychain-path>
#
# The keychain is created at <keychain-path>, unlocked with a random password, kept unlocked for
# six hours and added to the user search list so `codesign` can use the private key without a
# prompt. Neither the certificate nor any password is printed. Remove it when done:
# `security delete-keychain <keychain-path>`.
set -euo pipefail

keychain_path="${1:?keychain path required}"
p12_base64="${MACOS_SIGNING_CERT_P12:?MACOS_SIGNING_CERT_P12 is required}"
p12_password="${MACOS_SIGNING_CERT_PASSWORD:?MACOS_SIGNING_CERT_PASSWORD is required}"

cert_path="$keychain_path.p12"
keychain_password=$(uuidgen)
trap 'rm -f "$cert_path"' EXIT

printf '%s' "$p12_base64" | base64 --decode >"$cert_path"
security create-keychain -p "$keychain_password" "$keychain_path"
security set-keychain-settings -lut 21600 "$keychain_path"
security import "$cert_path" -P "$p12_password" -T /usr/bin/codesign -f pkcs12 -k "$keychain_path"
security set-key-partition-list -S apple-tool:,apple: -s -k "$keychain_password" "$keychain_path" >/dev/null
search_list=()
while IFS= read -r keychain; do
  search_list+=("$keychain")
done < <(security list-keychains -d user | sed -e 's/^[[:space:]]*//' -e 's/"//g')
security list-keychains -d user -s "$keychain_path" "${search_list[@]}"

identity=$(security find-identity -p codesigning "$keychain_path" | sed -nE 's/^ *[0-9]+\) ([0-9A-F]{40}) .*/\1/p')
if [[ ! "$identity" =~ ^[0-9A-F]{40}$ ]]; then
  echo "error: expected exactly one code-signing identity in $keychain_path, got: ${identity:-none}" >&2
  exit 1
fi
echo "$identity"
