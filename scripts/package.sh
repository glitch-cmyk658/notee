#!/usr/bin/env bash
# Package a native release and smoke-test the exact archive before returning it.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $(uname -sm) != 'Linux x86_64' ]]; then
  echo 'Only Linux x86_64 is supported' >&2
  exit 1
fi
target=${CARGO_TARGET_DIR:-target}
cargo build --locked --release -p notee --target-dir "$target"
binary=$target/release/notee
version=$("$binary" --version)
if [[ ! $version =~ ^notee\ ([0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
  echo "Expected a stable version, got $version" >&2
  exit 1
fi
tag=v${BASH_REMATCH[1]}
if (( $# > 1 )) || [[ ${1-$tag} != "$tag" ]]; then
  echo "Expected tag $tag" >&2
  exit 1
fi
name=notee-$tag-linux-x86_64
archive=$name.tar.gz
out=$(realpath -m "$target/dist")
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
root=$tmp/$name
install -Dm755 "$binary" "$root/bin/notee"
# Never copy the working tree wholesale (local .state, notes, etc.).
cp --parents install.sh scripts/install.py packaging/notee.svg packaging/notee-daemon.service \
  nvim/lua/notee/{language,preview}.lua LICENSE-APACHE LICENSE-MIT examples/{tasks,tasks-en}/{board,demo,docs,release}.md "$root"
git ls-files -z -- 'nvim/lua/notee/*.lua' | xargs -0 -r cp --parents -t "$root"
tar -C "$tmp" -czf "$tmp/$archive" "$name"
(
  cd "$tmp"
  sha256sum "$archive" > "$archive.sha256"
  sha256sum -c "$archive.sha256"
  mkdir '试用 package'
  tar -xzf "$archive" -C '试用 package'
  cd "试用 package/$name"
  unset DESTDIR NOTEE_ROOT
  export HOME="$tmp/test home" XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache"
  export PATH="$HOME/.local/bin:/usr/bin:/bin"
  ./install.sh --all >/dev/null
  cmp bin/notee "$HOME/.local/bin/notee"
  cmp packaging/notee.svg "$HOME/.local/share/icons/hicolor/scalable/apps/notee.svg"
  test -s "$HOME/.local/share/systemd/user/notee-daemon.service"
  ./install.sh >/dev/null
  test -s "$HOME/.local/share/nvim/site/pack/notee/start/notee/lua/notee/init.lua"
  test -s "$HOME/.local/share/nvim/site/pack/notee/start/notee/lua/notee/language.lua"
  test -s "$HOME/.local/share/nvim/site/pack/notee/start/notee/lua/notee/preview.lua"
  notee check examples/tasks/board.md
  notee run examples/tasks/board.md | grep -Fx '还有 2 项待办'
  notee --lang en preview examples/tasks/board.md | grep -Fx 'Recorded inputs unchanged'
  mkdir -p "$tmp/deps/数据"
  printf '# Baseline\n@property cost=12\n' > "$tmp/deps/数据/item.md"
  cat > "$tmp/deps/report.md" <<'MD'
@depends before = [[Baseline]]
@py
print(before["properties"]["cost"])
@end
MD
  (cd "$tmp/deps" && notee run report.md --bind before=数据/item.md | grep -Fx '12')
  (cd "$tmp/deps" && notee --lang en preview report.md | grep -Fx 'Recorded inputs unchanged')
  (cd "$HOME" && notee demo --lang zh-CN | grep -Fx '还有 2 项待办')
  (cd "$tmp" && notee --lang en demo | grep -Fx 'Open tasks: 2')
  ./install.sh --uninstall >/dev/null
  test ! -e "$HOME/.local/bin/notee"
  test -s examples/tasks/demo.md
)
mkdir -p "$out"
mv "$tmp/$archive" "$tmp/$archive.sha256" "$out/"
echo "package: smoke test passed ($out/$archive)"
