# Sourced by the bundle scripts. Picks the code-signing identity: $SIGN_ID if set, else the first
# "Apple Development" certificate in the keychain (TCC grants then survive rebuilds), else ad-hoc ("-"),
# whose grants are bound to the binary hash and must be re-granted after every rebuild.
if [ -z "${SIGN_ID:-}" ]; then
  SIGN_ID=$(security find-identity -v -p codesigning 2>/dev/null | awk -F'"' '/Apple Development/ {print $2; exit}')
  SIGN_ID=${SIGN_ID:--}
fi
export SIGN_ID
[ "$SIGN_ID" = "-" ] && echo "note: ad-hoc signing (no Apple Development certificate found); permissions must be re-granted after this build" >&2
true
