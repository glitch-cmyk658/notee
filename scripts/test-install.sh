#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
binary=${1:-target/debug/notee}
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
unset DESTDIR
export HOME="$tmp/测试 home" XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache"
export XDG_DATA_HOME="$HOME/.local/share" XDG_STATE_HOME="$tmp/state"
prefix=$HOME/.local
unit=share/systemd/user/notee-daemon.service
plugin=share/nvim/site/pack/notee/start/notee/lua/notee/init.lua
install_notee() { ./install.sh --binary "$binary" "$@" >/dev/null; }
expect_error() {
  if "$@" >"$tmp/error" 2>&1; then echo "unexpected success: $*"; exit 1; fi
  grep -q 'install:' "$tmp/error" || { cat "$tmp/error"; exit 1; }
}
# Language selection: explicit flag, settings.toml, then system locale.
mkdir -p "$XDG_CONFIG_HOME/notee"
LC_ALL=zh_CN.UTF-8 ./install.sh --help | grep -q '安装 NoteE'
LC_ALL=C.UTF-8 ./install.sh --help | grep -q 'Install NoteE'
printf 'language = "en"\n' >"$XDG_CONFIG_HOME/notee/settings.toml"
LC_ALL=zh_CN.UTF-8 ./install.sh --help | grep -q 'Install NoteE'
LC_ALL=zh_CN.UTF-8 ./install.sh --lang zh-CN --help | grep -q '安装 NoteE'
printf 'language = "zh-CN"\n' >"$XDG_CONFIG_HOME/notee/settings.toml"
LC_ALL=C.UTF-8 ./install.sh --help | grep -q '安装 NoteE'
LC_ALL=C.UTF-8 ./install.sh --lang en --help | grep -q 'Install NoteE'
LC_ALL=C ./install.sh --lang auto --help | grep -q 'Install NoteE'
LC_ALL=C ./install.sh --lang=zh-CN --help >"$tmp/help"
grep -q '用法' "$tmp/help"
grep -q '显示此帮助' "$tmp/help"
expect_error ./install.sh --lang zh-CN --bad
grep -q '无法识别的参数.*--bad' "$tmp/error"
expect_error ./install.sh --lang zh-CN --binary
grep -q '需要一个参数' "$tmp/error"
expect_error ./install.sh --lang bad
grep -q '无效选项' "$tmp/error"
rm -f "$XDG_CONFIG_HOME/notee/settings.toml"
if ./install.sh --lang en --uninstall --all >"$tmp/error" 2>&1; then
  echo 'unexpected success: --uninstall --all'; exit 1
fi
grep -Fq 'install: --uninstall cannot be combined with install components or --binary' "$tmp/error"
./install.sh --all --dry-run >/dev/null
test ! -e "$HOME"
mkdir -p "$prefix/bin" "$XDG_CONFIG_HOME/nvim"
echo keep >"$XDG_CONFIG_HOME/nvim/init.lua"
ln -s "$tmp/missing" "$prefix/bin/notee"
expect_error install_notee
test -L "$prefix/bin/notee"
unlink "$prefix/bin/notee"
install_notee
test ! -e "$prefix/$unit"
test ! -e "$prefix/$plugin"
cp examples/hello.md "$tmp/hello.md"
"$prefix/bin/notee" check "$tmp/hello.md"
icon="$prefix/share/icons/hicolor/scalable/apps/notee.svg"
cmp packaging/notee.svg "$icon"
mkdir "$tmp/mock"
cat > "$tmp/mock/notify-send" <<'EOF'
#!/bin/sh
printf '%s\n' "$@" > "$HOME/notification"
EOF
chmod +x "$tmp/mock/notify-send"
PATH="$tmp/mock:$PATH" "$prefix/bin/notee" --root "$tmp" run "$tmp/hello.md" --notify >/dev/null
grep -Fxq -- "--icon=$icon" "$HOME/notification"
# Simulate a failed upgrade after the binary has been replaced.
if (( EUID != 0 )); then
  mkdir -p "$prefix/share/systemd/user"
  chmod 555 "$prefix/share/systemd/user"
  expect_error ./install.sh --daemon --binary /bin/true
  chmod 755 "$prefix/share/systemd/user"
  cmp "$prefix/bin/notee" "$binary"
  test ! -e "$prefix/$unit"
fi
./install.sh --binary /bin/true >/dev/null
cmp "$prefix/bin/notee" /bin/true
install_notee --all
install_notee
test -f "$prefix/$unit"
test -f "$prefix/$plugin"
plugin_dir=$(dirname "$prefix/$plugin")
cmp nvim/lua/notee/preview.lua "$plugin_dir/preview.lua"
mv "$plugin_dir" "$prefix/share/foreign"
ln -s "$prefix/share/foreign" "$plugin_dir"
expect_error ./install.sh --uninstall
expect_error install_notee
test -f "$prefix/share/foreign/init.lua"
unlink "$plugin_dir"
mv "$prefix/share/foreign" "$plugin_dir"
if command -v desktop-file-validate >/dev/null; then
  desktop-file-validate "$prefix/share/applications/notee.desktop"
fi
if command -v nvim >/dev/null; then
  nvim --headless -u NONE +'packadd notee' +'lua assert(require("notee").setup)' +qa 2>"$tmp/nvim"
  if grep -q 'Error\|E[0-9]\+:' "$tmp/nvim"; then cat "$tmp/nvim"; exit 1; fi
fi
cp "$prefix/$unit" "$tmp/original"
echo changed >>"$prefix/$unit"
expect_error ./install.sh --uninstall
expect_error install_notee
test -x "$prefix/bin/notee"
cp "$tmp/original" "$prefix/$unit"
echo keep >"$prefix/share/notee/other"
./install.sh --uninstall >/dev/null
./install.sh --uninstall >/dev/null
for file in bin/notee "$unit" "$plugin" share/applications/notee.desktop share/notee/install.json; do
  test ! -e "$prefix/$file"
done
grep -qx keep "$prefix/share/notee/other"
grep -qx keep "$XDG_CONFIG_HOME/nvim/init.lua"
export DESTDIR="$tmp/stage"
install_notee --system --all
grep -Fq 'ExecStart="/usr/local/bin/notee" daemon' "$DESTDIR/usr/local/$unit"
./install.sh --system --uninstall >/dev/null
test ! -e "$DESTDIR/usr/local/bin/notee"
echo "install: all passed"
