# Arch Linux

Run `./scripts/arch.sh` from the repository root for local testing. It builds
the binary archive and snapshots the source tree, including uncommitted files.
Keep these archives private. Each directory in `target/arch/local/` contains
a standalone PKGBUILD, .SRCINFO and its local input. Run `makepkg -Cf` in
each directory to build without installing.

After publishing the matching GitHub tag and Linux release assets, run
`./scripts/arch.sh release`. This downloads the tag archive and release
binary, checks the release checksum and pins both downloads by SHA-256.
Review the origin and hashes, then run `makepkg -Cf` in each directory
under `target/arch/release/`. For packaging-only changes to an existing
version, increment pkgrel in the affected template before generating.

Only copy PKGBUILD and .SRCINFO from the release directories to their
respective AUR repositories. The script never publishes or installs packages.
