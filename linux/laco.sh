#!/bin/sh
# /usr/bin/multitrack: abre o programa e o abre de novo quando ele pede (código 75) ou cai.
# Quem opera pela web não tem como abrir o programa no computador.
# Enquanto está aberto, o notebook não dorme, nem com a tampa fechada. Fica aqui, e não no programa,
# para valer também durante uma atualização, quando ele fecha e abre.
acordado='systemd-inhibit --what=idle:sleep:handle-lid-switch --who=Multitrack --why=Painel'
if [ -z "${MULTITRACK_LACO:-}" ]; then
  export MULTITRACK_LACO=1
  $acordado true 2>/dev/null && exec $acordado /usr/bin/multitrack "$@"
fi
agora() { read -r s _ </proc/uptime; echo "${s%%.*}"; } # o relógio pode saltar no boot
quedas=0
while :; do
  antes=$(agora)
  /usr/lib/multitrack/multitrack "$@"
  r=$?
  # a pessoa fechou. Durante uma atualização não vale: a versão nova pode sair com 0 por defeito,
  # e sem este laço ninguém abriria a anterior
  [ $r = 0 ] && [ ! -e /var/lib/multitrack/trocando ] && exit 0
  [ $r = 75 ] && { quedas=0; sleep 1; continue; }
  [ -x /usr/lib/multitrack/multitrack ] || exit $r # foi desinstalado
  # a sessão acabou: não há onde abrir
  if [ -n "${DISPLAY:-}" ]; then xset q >/dev/null 2>&1 || exit $r; fi
  [ $(($(agora) - antes)) -ge 60 ] && quedas=0
  quedas=$((quedas + 1))
  # não desiste: ninguém vai lá abrir
  if [ $quedas -lt 5 ]; then sleep $((quedas * 2)); elif [ $quedas -lt 20 ]; then sleep 15; else sleep 60; fi
done
