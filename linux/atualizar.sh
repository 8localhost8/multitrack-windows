#!/usr/bin/env bash
# Instala ou atualiza o Multitrack no Linux com a versão mais nova do GitHub.
# É o mesmo código no "Instalar Multitrack" (dois cliques) e no "Atualizar Multitrack" do menu.
set -u
eu="$0"
base="${MULTITRACK_DE:-https://github.com/8localhost8/multitrack-windows/releases/latest/download}"

janela() { [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && command -v zenity >/dev/null; }

# sem zenity e sem terminal, abre um terminal para a pessoa ver o que acontece
if ! janela && [ ! -t 1 ] && [ -z "${MULTITRACK_TERMINAL:-}" ] && [ -n "${DISPLAY:-}" ]; then
  export MULTITRACK_TERMINAL=1
  for t in xfce4-terminal x-terminal-emulator xterm; do
    command -v "$t" >/dev/null && exec "$t" -e "\"$eu\""
  done
fi

fim() { # tipo (info ou error), texto, código
  if janela; then
    zenity "--$1" --no-markup --title=Multitrack --width=380 --text="$2" 2>/dev/null
  else
    printf '\n%s\n' "$2"
    [ -n "${MULTITRACK_TERMINAL:-}" ] && read -rp 'Aperte Enter para fechar. ' _
  fi
  exit "$3"
}

baixa() { # endereço, destino
  if command -v curl >/dev/null; then
    curl -fsSL --retry 2 --connect-timeout 15 --speed-limit 1000 --speed-time 30 -o "$2" "$1"
  else
    wget -q --tries=3 --timeout=30 -O "$2" "$1"
  fi
}

espera() { # texto, comando...: roda mostrando que está trabalhando
  local texto="$1"; shift
  if janela; then
    { "$@" >"$dir/saida" 2>&1; echo $? >"$dir/fim"; } | zenity --progress --pulsate --auto-close --no-cancel --title=Multitrack --width=380 --text="$texto" 2>/dev/null
    return "$(cat "$dir/fim")"
  fi
  echo "$texto"
  "$@" 2>&1 | tee "$dir/saida"
  return "${PIPESTATUS[0]}"
}

[ "$(uname -m)" = x86_64 ] || fim error "O Multitrack precisa de um Linux de 64 bits." 1
command -v apt-get >/dev/null || fim error "Este instalador é para Xubuntu, Ubuntu, Mint e Debian." 1

dir="$(mktemp -d)" || fim error "Não consegui criar uma pasta temporária. Veja se o disco está cheio." 1
trap 'rm -rf "$dir"' EXIT
chmod 755 "$dir" # o apt lê o pacote com outro usuário

baixa "$base/Multitrack-Linux.txt" "$dir/info" || fim error "Não consegui falar com o GitHub. Confira a internet e tente de novo. Nada foi mudado." 1
read -r nova soma <"$dir/info"
[[ "$nova" =~ ^[0-9]+(\.[0-9]+)+$ && "$soma" =~ ^[0-9a-f]{64}$ ]] || fim error "A resposta do GitHub veio estranha. Tente de novo mais tarde. Nada foi mudado." 1

tem="$(dpkg-query -W -f='${db:Status-Status} ${Version}' multitrack 2>/dev/null)"
case "$tem" in "installed "*) tem="${tem#installed }" ;; *) tem="" ;; esac
if [ -n "$tem" ] && dpkg --compare-versions "$tem" ge "$nova"; then
  fim info "O Multitrack já está na versão mais nova ($tem)." 0
fi
if pgrep -x multitrack >/dev/null; then
  fim error "O Multitrack está aberto. Feche o programa e tente de novo." 1
fi

espera "Baixando o Multitrack $nova..." baixa "$base/Multitrack-Linux.deb" "$dir/multitrack.deb" ||
  fim error "O download parou no meio. Confira a internet e tente de novo. Nada foi mudado." 1
echo "$soma  $dir/multitrack.deb" | sha256sum -c --status ||
  fim error "O arquivo baixado veio com defeito e foi descartado. Tente de novo. Nada foi mudado." 1

# o apt já traz junto o que faltar no sistema
instala='export DEBIAN_FRONTEND=noninteractive
i() { apt-get -o DPkg::Lock::Timeout=120 -o Dpkg::Options::=--force-confold install -y "$1"; }
i "$1" || { apt-get update && i "$1"; }'
if [ "$(id -u)" = 0 ]; then como=()
elif janela && command -v pkexec >/dev/null; then como=(pkexec)
else como=(sudo); fi
espera "Instalando o Multitrack $nova. Digite a senha se o Linux pedir..." "${como[@]}" /bin/sh -c "$instala" multitrack "$dir/multitrack.deb"
r=$?
if [ "$r" != 0 ]; then
  [ "$r" = 126 ] && fim error "A senha não foi confirmada. Nada foi mudado." 1
  fim error "Não consegui instalar. O Multitrack precisa do Ubuntu ou Xubuntu 22.04, ou mais novo.

$(tail -n 4 "$dir/saida")" 1
fi
if [ -n "$tem" ]; then fim info "Pronto: o Multitrack foi da versão $tem para a $nova. Suas músicas continuam como estavam." 0; fi
fim info "Pronto: o Multitrack $nova está instalado. Abra pelo menu, em Multimídia. Para atualizar depois, use o Atualizar Multitrack, no mesmo lugar." 0
