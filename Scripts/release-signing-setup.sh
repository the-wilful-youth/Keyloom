#!/bin/sh
# One-time creation (or restore) of the "Keyloom Release" code-signing identity in its own keychain
# (docs/development/release-process.md). Release signing only; local builds keep Scripts/dev-signing-cert.sh.
#
#   Scripts/release-signing-setup.sh --backup FILE [--keychain PATH]    create a new key, write FILE as its backup
#   Scripts/release-signing-setup.sh --restore FILE [--keychain PATH]   re-import a key from such a backup
#     --backup FILE    encrypted PKCS#12 written here (AES-256); put it on an encrypted, offline volume, not in the repo
#     --keychain PATH  default $KEYLOOM_RELEASE_KEYCHAIN, else ~/Library/Keychains/keyloom-release.keychain-db
#
# What it does, and why:
# - The keychain password is typed into `security create-keychain`'s own prompt, and the backup passphrase into
#   openssl's: neither appears in argv, the environment, files or logs.
# - The keychain locks after 5 minutes of inactivity and on sleep, is locked again right after the import, and
#   when this script exits. Both the keychain and the backup must be outside every git work tree (checked).
#   It is not added to the keychain search list (checked), so Scripts/sign-id.sh never finds it.
# - The private key is imported non-extractable (-x): even with the keychain unlocked, `security export` and other
#   apps can't copy it; the backup written here is the only copy outside the keychain.
# - Only /usr/bin/codesign is in the key's ACL, so signing needs no extra dialog, but only while the keychain is
#   unlocked (Scripts/release-sign.sh unlocks it for the signing step only).
# - Changes no trust settings. Refuses to overwrite an existing keychain or backup.
set -eu
NAME="Keyloom Release"
KC=${KEYLOOM_RELEASE_KEYCHAIN:-$HOME/Library/Keychains/keyloom-release.keychain-db}
MODE= FILE=
while [ $# -gt 0 ]; do
  case "$1" in
    --backup|--restore) MODE=${1#--}; FILE=${2:?}; shift 2 ;;
    --keychain) KC=${2:?}; shift 2 ;;
    -h|--help) sed -n '2,8p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
die() { echo "error: $*" >&2; exit 1; }
[ -n "$MODE" ] || die "pass --backup FILE (new key) or --restore FILE (existing key); see --help"
case "$KC" in /*) ;; *) die "--keychain must be an absolute path" ;; esac
case "$KC" in *" "*) die "keychain path must not contain spaces (bundle-app.sh word-splits it)" ;; esac
[ -e "$KC" ] && die "$KC already exists; refusing to touch it (rotation: docs/development/release-process.md)"
[ -d "$(dirname "$KC")" ] || die "directory of $KC does not exist"
git -C "$(dirname "$KC")" rev-parse --is-inside-work-tree >/dev/null 2>&1 && die "$KC is inside a git work tree"
[ -t 0 ] || die "run this from a terminal: you type the passwords"
case "$FILE" in /*) ;; *) FILE="$PWD/$FILE" ;; esac
if [ "$MODE" = backup ]; then
  [ -e "$FILE" ] && die "$FILE already exists"
  [ -d "$(dirname "$FILE")" ] || die "directory of $FILE does not exist (mount the backup volume first)"
  git -C "$(dirname "$FILE")" rev-parse --is-inside-work-tree >/dev/null 2>&1 && die "$FILE is inside a git work tree"
else
  [ -f "$FILE" ] || die "$FILE not found"
fi

# Key material exists unencrypted only inside this 0700 directory, until the import; the trap removes it.
umask 077
TMP=$(mktemp -d)
CREATED=0 DONE=0
cleanup() {
  rm -rf "$TMP"
  [ "$CREATED" = 1 ] && security lock-keychain "$KC" 2>/dev/null
  # A half-made keychain (e.g. the backup failed) would hold a key with no copy anywhere: remove it.
  [ "$CREATED" = 1 ] && [ "$DONE" = 0 ] && security delete-keychain "$KC" 2>/dev/null && echo "removed the incomplete $KC" >&2
  # ...and a backup of a key that is in no keychain (FILE did not exist at start: checked above).
  [ "$DONE" = 0 ] && [ "$MODE" = backup ] && [ -e "$FILE" ] && rm -f "$FILE" && echo "removed the incomplete $FILE" >&2
  true
}
trap cleanup EXIT
trap 'exit 129' HUP # closing the Terminal window
trap 'exit 130' INT
trap 'exit 143' TERM # sh runs it only after a foreground prompt (openssl/security) returns; the keychain is locked by then

if [ "$MODE" = backup ]; then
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
  # 20 years: the leaf hash, not the validity, is what TCC/BTM/XPC pin; expiry would only add a forced rotation.
  openssl req -x509 -newkey rsa:3072 -nodes -days 7300 -config "$TMP/cert.cnf" \
    -keyout "$TMP/key.pem" -out "$TMP/cert.pem" 2>/dev/null
else
  echo "Passphrase of the backup $FILE:" >&2
  openssl pkcs12 -in "$FILE" -nodes -out "$TMP/all.pem"
  openssl pkey -in "$TMP/all.pem" -out "$TMP/key.pem"
  openssl x509 -in "$TMP/all.pem" -out "$TMP/cert.pem"
  rm -f "$TMP/all.pem"
fi
SHA1=$(openssl x509 -in "$TMP/cert.pem" -outform DER | shasum -a 1 | cut -c1-40 | tr a-f A-F)

# Transport PKCS#12 for `security import`, which reads only 3DES/SHA-1 PBE (not openssl 3's AES default).
# Its throwaway password is passed to `security import -P` (visible in `ps` for well under a second, protects
# a 0700 file that is deleted right after); it never protects anything that outlives this script.
openssl rand -hex 24 >"$TMP/tp"
openssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" -name "$NAME" \
  -keypbe PBE-SHA1-3DES -certpbe PBE-SHA1-3DES -macalg sha1 -passout "file:$TMP/tp" -out "$TMP/id.p12"

echo "Choose the password of the release keychain (typed twice, not echoed). Store it in your password manager." >&2
BEFORE=$(security list-keychains -d user)
security create-keychain "$KC"
CREATED=1
# Some macOS versions add a new keychain to the search list; keep the list exactly as it was.
[ "$(security list-keychains -d user)" = "$BEFORE" ] || {
  security list-keychains -d user | grep -vF "\"$KC\"" | xargs security list-keychains -d user -s
  [ "$(security list-keychains -d user)" = "$BEFORE" ] || die "could not restore the keychain search list"
}
security set-keychain-settings -l -u -t 300 "$KC" # lock on sleep, and after 300 s of inactivity
security import "$TMP/id.p12" -k "$KC" -P "$(cat "$TMP/tp")" -x -T /usr/bin/codesign >/dev/null
security lock-keychain "$KC" # no unlocked window while the backup passphrase is being typed

if [ "$MODE" = backup ]; then
  echo "Choose the backup passphrase (long and unique; it is the only way to recover the key):" >&2
  openssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" -name "$NAME" -iter 600000 -out "$FILE"
  echo "backup written: $FILE (AES-256 PKCS#12). Copy it to a second offline medium; never to cloud storage." >&2
fi
rm -f "$TMP/key.pem" "$TMP/id.p12" "$TMP/tp"
DONE=1

echo "created identity \"$NAME\" in $KC (locked)"
echo "certificate SHA-1: $SHA1"
echo "next: echo $SHA1 > Packaging/release-signing-sha1.txt  (public; package-dist.sh accepts only this leaf)"
echo "designated requirement of release builds: identifier \"<id>\" and certificate leaf = H\"$(echo "$SHA1" | tr A-F a-f)\""
