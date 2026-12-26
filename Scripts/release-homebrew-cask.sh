#!/bin/sh
# Writes version + sha256 of a release ZIP into the personal tap's cask. Local only: never taps, pushes or uploads.
#   Scripts/release-homebrew-cask.sh <version> <path/to/Keyloom-<version>.zip> [--tap DIR]
#     --tap DIR  tap checkout to update (default Packaging/homebrew-tap); writes DIR/Casks/keyloom.rb in place
# The ZIP must be the exact file uploaded to the GitHub Release (the cask url points there).
set -eu
cd "$(dirname "$0")/.."
[ $# -ge 2 ] || { sed -n '2,5p' "$0" >&2; exit 2; }
VERSION=$1 ZIP=$2 TAP=Packaging/homebrew-tap
[ "${3:-}" = --tap ] && TAP=${4:?--tap needs a directory}
echo "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$' || { echo "error: bad version: $VERSION" >&2; exit 1; }
[ "$(basename "$ZIP")" = "Keyloom-$VERSION.zip" ] || { echo "error: expected Keyloom-$VERSION.zip, got $(basename "$ZIP")" >&2; exit 1; }
[ -f "$ZIP" ] || { echo "error: $ZIP not found" >&2; exit 1; }
CASK=$TAP/Casks/keyloom.rb
SHA=$(shasum -a 256 "$ZIP" | cut -d' ' -f1)
TMP=$(mktemp "$CASK.XXXXXX")
sed -E -e "s/^  version \"[^\"]*\"$/  version \"$VERSION\"/" -e "s/^  sha256 \"[0-9a-f]{64}\"$/  sha256 \"$SHA\"/" "$CASK" >"$TMP"
grep -q "^  version \"$VERSION\"$" "$TMP" && grep -q "^  sha256 \"$SHA\"$" "$TMP" || { rm -f "$TMP"; echo "error: could not update $CASK" >&2; exit 1; }
ruby -c "$TMP" >/dev/null || { rm -f "$TMP"; exit 1; }
mv "$TMP" "$CASK"
echo "$CASK: version $VERSION, sha256 $SHA"
