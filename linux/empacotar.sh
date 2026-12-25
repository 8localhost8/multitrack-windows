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
install -Dm755 "$raiz/linux/laco.sh" "$t/usr/bin/multitrack"
install -Dm755 "$CARGO_TARGET_DIR/release/multitrack" "$t/usr/lib/multitrack/multitrack"
# atualização sem senha pelo próprio programa, com volta automática
install -m755 "$raiz/linux/atualiza" "$raiz/linux/troca" "$t/usr/lib/multitrack/"
install -Dm644 "$raiz/linux/atualiza.policy" "$t/usr/share/polkit-1/actions/io.github.8localhost8.multitrack.policy"
install -Dm644 "$raiz/linux/multitrack-volta.service" "$t/usr/lib/systemd/system/multitrack-volta.service"
mkdir "$t/usr/lib/systemd/system/graphical.target.wants"
ln -s ../multitrack-volta.service "$t/usr/lib/systemd/system/graphical.target.wants/"
install -Dm755 "$raiz/linux/atualizar.sh" "$t/usr/bin/multitrack-atualizar"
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
install -Dm644 /dev/stdin "$t/usr/share/applications/multitrack-atualizar.desktop" <<'FIM'
[Desktop Entry]
Type=Application
Name=Atualizar Multitrack
Comment=Baixa e instala a versão mais nova
Exec=multitrack-atualizar
Icon=multitrack
Categories=AudioVideo;Audio;
Terminal=false
FIM
# só apresenta o Multitrack ao firewall; quem libera é a pessoa, com "sudo ufw allow Multitrack"
install -Dm644 /dev/stdin "$t/etc/ufw/applications.d/multitrack" <<'FIM'
[Multitrack]
title=Multitrack
description=Controle do Multitrack pelo celular, na rede local
ports=7373:7382/tcp
FIM
install -Dm644 /dev/stdin "$t/DEBIAN/conffiles" <<<"/etc/ufw/applications.d/multitrack"
install -Dm755 /dev/stdin "$t/DEBIAN/postrm" <<'FIM'
#!/bin/sh
# remover o programa leva junto o que a atualização guardou; músicas não ficam aqui
case "$1" in remove | purge) rm -rf /var/lib/multitrack ;; esac
FIM
install -Dm644 /dev/stdin "$t/DEBIAN/control" <<FIM
Package: multitrack
Version: $versao
Architecture: amd64
Maintainer: Arthur Almeida <8localhost8@users.noreply.github.com>
Section: sound
Priority: optional
Depends: libc6 (>= 2.35), libwebkit2gtk-4.1-0, libgtk-3-0t64 | libgtk-3-0, libasound2t64 | libasound2, libstdc++6, libglib2.0-bin, systemd, x11-xserver-utils, xdg-user-dirs, poppler-utils, libarchive-tools, procps, curl, zenity, pkexec | policykit-1
Recommends: pipewire-alsa | pulseaudio, avahi-daemon
Description: Toca multitracks ao vivo
 Salta entre as partes, fala as guias, troca a letra no Holyrics e
 pode ser controlado pelo celular.
FIM
mkdir -p "$sai"
dpkg-deb --root-owner-group --build "$t" "$sai/Multitrack-Linux.deb"
# o que o atualizador lê: versão e código de conferência
echo "$versao $(sha256sum "$sai/Multitrack-Linux.deb" | cut -d' ' -f1)" > "$sai/Multitrack-Linux.txt"

# instalador de dois cliques; vai em .tar.gz para não perder a permissão de executar
c="$t/instalar"
mkdir "$c"
{ echo 'static const char atualizar[] = {'; od -An -v -tx1 "$raiz/linux/atualizar.sh" | sed 's/ \(..\)/0x\1,/g'; echo '0};'; } > "$c/atualizar.h"
gcc -O2 -s -no-pie -Wall -Werror -I"$c" "$raiz/linux/instalar.c" -o "$c/Instalar Multitrack"
tar -C "$c" --owner=0 --group=0 --numeric-owner -czf "$sai/Instalar-Multitrack-Linux.tar.gz" "Instalar Multitrack"
