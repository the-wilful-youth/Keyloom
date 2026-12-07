# Sourced by the bundle scripts. Picks the code-signing identity:
#   1. $SIGN_ID if set;
#   2. the first "Apple Development" certificate in the keychain;
#   3. the local self-signed "Keyloom Local Development" identity (Scripts/dev-signing-cert.sh, docs/development/code-signing.md);
#   4. ad-hoc ("-"): the designated requirement is the cdhash, so TCC grants must be re-given after every rebuild.
# With 2 or 3 the requirement is "identifier + certificate leaf", which a rebuild with the same identity satisfies.
LOCAL_SIGN_NAME="Keyloom Local Development"
if [ -z "${SIGN_ID:-}" ]; then
  SIGN_ID=$(security find-identity -v -p codesigning 2>/dev/null | awk -F'"' '/Apple Development/ {print $2; exit}')
  if [ -z "$SIGN_ID" ]; then
    # No -v: an untrusted self-signed certificate is listed only as "Matching", not "Valid". The SHA-1 is passed
    # instead of the name so a duplicate certificate with the same name can't make codesign fail as ambiguous.
    SIGN_ID=$(security find-identity -p codesigning 2>/dev/null | awk -v n="\"$LOCAL_SIGN_NAME\"" 'index($0, n) {print $2; exit}')
    [ -n "$SIGN_ID" ] && echo "note: signing with the self-signed \"$LOCAL_SIGN_NAME\" identity ($SIGN_ID); local use only, not trusted by other Macs" >&2
  fi
  SIGN_ID=${SIGN_ID:--}
fi
export SIGN_ID
[ "$SIGN_ID" = "-" ] && echo "note: ad-hoc signing (no Apple Development or \"$LOCAL_SIGN_NAME\" identity; create one with Scripts/dev-signing-cert.sh); permissions must be re-granted after this build" >&2
true
