#!/bin/sh
# Writes the Linux update manifest (crates/keyloom-update/README.md, "Manifest") for the packages in dist/, plus
# dist/SHA256SUMS.txt. It does NOT sign: the maintainer signs dist/manifest.json offline (docs/release-process.md).
#   scripts/make-manifest.sh --build N --notes NOTES.md [--expires-days 90] [--dist dist] [--published ISO8601]
# Needs python3. Every (format, arch) pair may appear once; the top-level url/sha256/size describe the x86_64 tarball.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BUILD="" NOTES="" EXPIRES_DAYS=90 DIST="$ROOT/dist" PUBLISHED=""
while [ $# -gt 0 ]; do
  case "$1" in
    --build) BUILD=${2:?}; shift 2 ;;
    --notes) NOTES=${2:?}; shift 2 ;;
    --expires-days) EXPIRES_DAYS=${2:?}; shift 2 ;;
    --dist) DIST=${2:?}; shift 2 ;;
    --published) PUBLISHED=${2:?}; shift 2 ;;
    *) echo "usage: $0 --build N --notes FILE [--expires-days N] [--dist DIR] [--published ISO8601]" >&2; exit 2 ;;
  esac
done
if [ -z "$BUILD" ] || [ -z "$NOTES" ]; then echo "--build and --notes are required" >&2; exit 2; fi
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/Cargo.toml" | head -n 1)

exec python3 - "$VERSION" "$BUILD" "$NOTES" "$EXPIRES_DAYS" "$DIST" "$PUBLISHED" <<'PY'
import datetime, hashlib, json, os, re, sys

version, build, notes, expires_days, dist, published = sys.argv[1:]
if not re.fullmatch(r"\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?", version):
    sys.exit(f"workspace version {version!r} is not SemVer")
if not build.isdigit() or int(build) <= 0:
    sys.exit("--build must be a positive integer")
base = f"https://github.com/the-wilful-youth/Keyloom/releases/download/linux-v{version}/"
v = re.escape(version)
patterns = {  # file name -> (format, arch); the names scripts/package.sh writes
    rf"keyloom_{v}_(amd64|arm64)\.deb": "deb",
    rf"keyloom-{v}-1\.(x86_64|aarch64)\.rpm": "rpm",
    rf"keyloom-{v}-(x86_64|aarch64)\.tar\.gz": "tar.gz",
}
debarch = {"amd64": "x86_64", "arm64": "aarch64"}

artifacts, sums = [], []
for name in sorted(os.listdir(dist)):
    for pattern, fmt in patterns.items():
        m = re.fullmatch(pattern, name)
        if not m:
            continue
        path = os.path.join(dist, name)
        h = hashlib.sha256()
        with open(path, "rb") as f:
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
        size = os.path.getsize(path)
        if size <= 0:
            sys.exit(f"{name} is empty")
        arch = debarch.get(m.group(1), m.group(1))
        if any(a["format"] == fmt and a["arch"] == arch for a in artifacts):
            sys.exit(f"two {fmt} files for {arch}")
        artifacts.append({"format": fmt, "arch": arch, "url": base + name, "sha256": h.hexdigest(), "size": size})
        sums.append(f"{h.hexdigest()}  {name}")
if not artifacts:
    sys.exit(f"no keyloom {version} packages in {dist}/ (run scripts/package.sh)")

default = next((a for a in artifacts if a["format"] == "tar.gz" and a["arch"] == "x86_64"), None)
if default is None:
    default = next((a for a in artifacts if a["format"] == "tar.gz"), artifacts[0])
    print(f"warning: no x86_64 tarball; the top-level url is {default['url']}", file=sys.stderr)

now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
pub = datetime.datetime.fromisoformat(published.replace("Z", "+00:00")) if published else now
if pub > now + datetime.timedelta(days=1):
    sys.exit("publishedAt is in the future; it would block later manifests")
iso = lambda d: d.astimezone(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
with open(notes, encoding="utf-8") as f:
    release_notes = f.read().strip()
manifest = {
    "version": version,
    "build": int(build),
    "minimumSystemVersion": "0",
    "url": default["url"],
    "sha256": default["sha256"],
    "size": default["size"],
    "releaseNotes": release_notes,
    "publishedAt": iso(pub),
}
if int(expires_days) > 0:
    manifest["expiresAt"] = iso(pub + datetime.timedelta(days=int(expires_days)))
manifest["artifacts"] = artifacts

with open(os.path.join(dist, "manifest.json"), "w", encoding="utf-8") as f:
    json.dump(manifest, f, indent=2, ensure_ascii=False)
    f.write("\n")
with open(os.path.join(dist, "SHA256SUMS.txt"), "w", encoding="utf-8") as f:
    f.write("\n".join(sums) + "\n")
print(os.path.join(dist, "manifest.json"))
print(os.path.join(dist, "SHA256SUMS.txt"))
PY
