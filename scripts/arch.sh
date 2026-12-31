#!/usr/bin/env bash
# Generate standalone Arch recipes from local snapshots or published archives.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
url=https://github.com/glitch-cmyk658/notee
src=notee-$version.tar.gz
bin=notee-v$version-linux-x86_64.tar.gz
mode=${1:-local}
case "$mode" in
  local|release) ;;
  *) echo "Usage: $0 [local|release]" >&2; exit 2 ;;
esac
out="$PWD/target/arch/$mode"
mkdir -p "$out"/{notee,notee-bin}
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
if [[ $mode == local ]]; then
  CARGO_TARGET_DIR="$PWD/target" bash scripts/package.sh "v$version"
  cp "target/dist/$bin" "$tmp/"
  git ls-files -z --cached --others --exclude-standard -- Cargo.toml Cargo.lock LICENSE-{MIT,APACHE} \
    crates nvim examples/tasks examples/tasks-en packaging/notee.svg packaging/notee-daemon.service |
    tar --null --transform="s,^,notee-$version/," -czf "$tmp/$src" -T -
else
  curl -fLsS "$url/archive/refs/tags/v$version.tar.gz" -o "$tmp/$src"
  for name in "$bin" "$bin.sha256"; do
    curl -fLsS "$url/releases/download/v$version/$name" -o "$tmp/$name"
  done
  (cd "$tmp" && sha256sum "$bin" | cmp - "$bin.sha256")
fi
for pkg in notee-bin notee; do
  archive=$bin
  if [[ $pkg == notee ]]; then archive=$src; fi
  hash=$(sha256sum < "$tmp/$archive")
  sed -e "s/@VERSION@/$version/g" -e "s/@SHA256@/${hash%% *}/g" \
    "packaging/arch/$pkg.in" packaging/arch/package.sh > "$out/$pkg/PKGBUILD"
  (
    cd "$out/$pkg"
    if [[ $mode == local ]]; then
      cp "$tmp/$archive" .
      sed -i "s|^source=.*|source=('$archive')|" PKGBUILD
    fi
    makepkg --printsrcinfo > .SRCINFO
  )
done
echo "$out"
