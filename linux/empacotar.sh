#!/usr/bin/env bash
# Compila o Multitrack e monta o instalador .deb (Xubuntu, Ubuntu e Debian de 64 bits).
# Precisa do Rust e dos pacotes listados em .github/workflows/linux.yml.
set -euo pipefail
raiz="$(cd "$(dirname "$0")/.." && pwd)"
# o rust-toolchain.toml do projeto é o do Windows
export RUSTUP_TOOLCHAIN="${RUSTUP_TOOLCHAIN:-stable}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$raiz/app/target}"
# tira do programa os caminhos das pastas deste computador
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$raiz=multitrack"
(cd "$raiz/app" && cargo build --release --locked)
versao="$(sed -n 's/^version = "\(.*\)"/\1/p' "$raiz/app/Cargo.toml" | head -n1)"
sai="$raiz/lancamento-linux"
t="$(mktemp -d)"
trap 'rm -rf "$t"' EXIT
chmod 755 "$t"
install -Dm755 "$CARGO_TARGET_DIR/release/multitrack" "$t/usr/bin/multitrack"
install -Dm644 "$raiz/app/icons/icon.png" "$t/usr/share/pixmaps/multitrack.png"
install -Dm644 /dev/stdin "$t/usr/share/applications/multitrack.desktop" <<'FIM'
[Desktop Entry]
Type=Application
Name=Multitrack
Comment=Toca multitracks ao vivo
Exec=multitrack
Icon=multitrack
Categories=AudioVideo;Audio;
Terminal=false
FIM
install -Dm644 /dev/stdin "$t/DEBIAN/control" <<FIM
Package: multitrack
Version: $versao
Architecture: amd64
Maintainer: Arthur Almeida <8localhost8@users.noreply.github.com>
Section: sound
Priority: optional
Depends: libwebkit2gtk-4.1-0, libgtk-3-0t64 | libgtk-3-0, libasound2t64 | libasound2, libstdc++6, libglib2.0-bin, systemd, x11-xserver-utils
Recommends: pipewire-alsa | pulseaudio
Description: Toca multitracks ao vivo
 Salta entre as partes, fala as guias, troca a letra no Holyrics e
 pode ser controlado pelo celular.
FIM
mkdir -p "$sai"
dpkg-deb --root-owner-group --build "$t" "$sai/multitrack_${versao}_amd64.deb"
(cd "$sai" && sha256sum ./*.deb > SHA256SUMS.txt)
