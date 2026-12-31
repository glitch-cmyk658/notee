
package() {
  cd "$_root"
  install -Dm755 "$_binary" "$pkgdir/usr/bin/notee"
  install -Dm644 LICENSE-{MIT,APACHE} -t "$pkgdir/usr/share/licenses/$pkgname"
  install -Dm644 packaging/notee.svg -t "$pkgdir/usr/share/icons/hicolor/scalable/apps"
  install -Dm644 packaging/notee-daemon.service -t "$pkgdir/usr/lib/systemd/user"
  sed -i 's|/path/to/notee|/usr/bin/notee|g' "$pkgdir/usr/lib/systemd/user/notee-daemon.service"

  install -d "$pkgdir/usr/share/applications"
  cat > "$pkgdir/usr/share/applications/notee.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=NoteE
Comment=Local Markdown notebook
Comment[zh_CN]=本地 Markdown 笔记工作台
Exec=/usr/bin/notee tui
Terminal=true
Icon=notee
Categories=Office;
DESKTOP

  cd nvim
  local file
  for file in lua/notee/*.lua lua/notee/*/*.lua; do
    install -Dm644 "$file" "$pkgdir/usr/share/nvim/site/pack/notee/start/notee/$file"
  done
}
