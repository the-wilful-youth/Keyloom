#!/bin/sh
# Creates a free, local, self-signed code-signing identity "Keyloom Local Development" in the login keychain.
# With it the designated requirement of a build is `identifier "…" and certificate leaf = H"…"` instead of
# ad-hoc `cdhash H"…"`, so a rebuild signed by the same identity satisfies the old requirement (docs/development/code-signing.md).
# Local development only: nobody else trusts this certificate, and it does not notarise anything.
# Idempotent: exits if the identity already exists. Changes no trust settings.
# Use it with: SIGN_ID="Keyloom Local Development" Scripts/bundle-app.sh
set -eu
NAME="Keyloom Local Development"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"

sha1() { security find-certificate -c "$NAME" -Z "$KEYCHAIN" | awk '/SHA-1/ {print $3; exit}'; }

if security find-certificate -c "$NAME" "$KEYCHAIN" >/dev/null 2>&1; then
  echo "identity \"$NAME\" already exists (SHA-1 $(sha1))"
  exit 0
fi

# Key material exists on disk only inside this 0700 directory, for the seconds until the import.
umask 077
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT INT TERM
PASS=$(openssl rand -hex 24) # throwaway transport password for the PKCS#12, never stored

cat >"$TMP/cert.cnf" <<EOF
[req]
distinguished_name = dn
prompt = no
x509_extensions = ext
[dn]
CN = $NAME
[ext]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
subjectKeyIdentifier = hash
EOF

openssl req -x509 -newkey rsa:3072 -nodes -days 3650 -config "$TMP/cert.cnf" \
  -keyout "$TMP/key.pem" -out "$TMP/cert.pem" 2>/dev/null
# 3DES/SHA-1 PBE: the PKCS#12 encoding that `security import` reads on every supported macOS.
openssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" -name "$NAME" \
  -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1 \
  -passout "pass:$PASS" -out "$TMP/id.p12"
# -T: codesign may use the private key without an "allow access" prompt.
security import "$TMP/id.p12" -k "$KEYCHAIN" -P "$PASS" -T /usr/bin/codesign >/dev/null
rm -f "$TMP/key.pem" "$TMP/id.p12" # the trap removes the rest

echo "created identity \"$NAME\""
echo "certificate SHA-1: $(sha1)"
echo "a build signed with it gets: designated => identifier \"<id>\" and certificate leaf = H\"<leaf hash>\" (codesign -d -r- <bundle>)"
