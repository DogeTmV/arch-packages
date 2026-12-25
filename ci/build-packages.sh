#!/usr/bin/env bash
set -euo pipefail

REPO_DB="${REPO_DB:-dogetmv}"
PACKAGES="${PACKAGES:-all}"
DEST="/work/.stage/x86_64"
BUILD="/work/.build"

mkdir -p "$DEST"

selected=()
if [[ "$PACKAGES" == "all" ]]; then
  for pkgbuild in /work/packages/*/PKGBUILD; do
    [[ -f "$pkgbuild" ]] || continue
    selected+=("$(basename "$(dirname "$pkgbuild")")")
  done
elif [[ "$PACKAGES" != "none" ]]; then
  IFS=',' read -r -a selected <<< "$PACKAGES"
fi

built=()
for name in "${selected[@]}"; do
  srcdir="$BUILD/$name"
  rm -rf "$srcdir"
  mkdir -p "$srcdir"
  cp "/work/packages/$name/PKGBUILD" "$srcdir/PKGBUILD"

  # Projects whose source lives in this repository are packed into a local
  # source tarball next to the PKGBUILD.  Their PKGBUILDs declare
  # source=("local-source.tar.gz") and sha256sums=('SKIP').
  if [[ -d "/work/projects/$name" ]]; then
    tar -czf "$srcdir/local-source.tar.gz" -C /work/projects "$name"
  fi

  echo "Building $name..."
  (cd "$srcdir" && makepkg --noconfirm --clean)
  for pkg in "$srcdir"/*.pkg.tar.zst; do
    [[ -f "$pkg" ]] || continue
    cp -f "$pkg" "$DEST/"
    built+=("$(basename "$pkg")")
  done
done

cd "$DEST"
# Seed the staging directory with published packages, but only pass the
# packages built in this run to repo-add. Passing old versions too breaks
# whenever a new version sorts before the old one (e.g. 0.1.0-10 < 0.1.0-9):
# adding the new package deletes the old file and a later loop entry fails.
if (( ${#built[@]} > 0 )); then
  packages=("${built[@]}")
else
  mapfile -t packages < <(find . -maxdepth 1 -name '*.pkg.tar.zst' -printf '%f\n' | sort)
fi
if (( ${#packages[@]} == 0 )); then
  echo "No packages available for the repository" >&2
  exit 1
fi

repo-add --remove "${REPO_DB}.db.tar.gz" "${packages[@]}"
rm -f "${REPO_DB}.db.tar.gz.old" "${REPO_DB}.files.tar.gz.old"

# GitHub Pages artifacts do not preserve symlinks reliably, so replace
# repo-add's db/files symlinks with real files.
for suffix in db files; do
  if [[ -L "${REPO_DB}.${suffix}" ]]; then
    rm "${REPO_DB}.${suffix}"
  fi
  cp -f "${REPO_DB}.${suffix}.tar.gz" "${REPO_DB}.${suffix}"
done
