#!/usr/bin/env bash
# Teste de ponta a ponta no Linux: abre o programa numa tela de mentira, com pasta própria e mudo,
# e usa pela rede como um celular usaria. Não toca nas músicas nem nas pastas da pessoa.
#   bash linux/testar.sh CAMINHO_DO_PROGRAMA PASTA_COM_AS_FAIXAS_DE_UMA_MÚSICA
# O programa é o binário, e não o laço: /usr/lib/multitrack/multitrack quando instalado.
# Precisa de: xvfb curl jq iproute2 python3 poppler-utils (e dbus, se tiver). Com MANTEM=1 deixa a pasta do teste para olhar depois.
set -u
export LC_ALL=C.UTF-8
prog="$(realpath "${1:?diga o caminho do programa}")"
aqui="$(dirname "$(realpath "$0")")"
musica="$(realpath "${2:?diga a pasta com as faixas de uma música}")"
for c in Xvfb curl jq ss python3 pdftotext; do command -v "$c" >/dev/null || { echo "Falta o $c"; exit 2; }; done

t="$(realpath "$(mktemp -d)")"
casa="$t/casa"; fora="$t/fora"; pasta="$casa/Documentos/Multitrack"; m="$casa/Músicas"
app=""; tela=""; gh=""
fecha() { # só o que este teste abriu
  if [ -n "$app" ]; then
    kill "$app" 2>/dev/null
    for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
    kill -9 "$app" 2>/dev/null; wait "$app" 2>/dev/null; app=""
  fi
}
limpa() {
  fecha
  [ -n "$tela" ] && kill "$tela" 2>/dev/null
  [ -n "$gh" ] && kill "$gh" 2>/dev/null
  chmod -R u+rwX "$t" 2>/dev/null
  if [ -n "${MANTEM:-}" ]; then echo "Pasta do teste: $t"; else rm -rf "$t"; fi
  [ -n "${hdx:-}" ] && rm -rf "$hdx"
}
trap limpa EXIT
trap 'exit 130' INT TERM

python3 "$aqui/github-falso.py" "$t/porta-gh" >"$t/gh.txt" 2>&1 & gh=$!
for _ in $(seq 50); do [ -s "$t/porta-gh" ] && break; sleep 0.1; done

bons=0; ruins=0
bom() { bons=$((bons + 1)); echo "  ok    $1"; }
ruim() { ruins=$((ruins + 1)); echo "  RUIM  $1"; [ -z "${2:-}" ] || echo "        $(head -c 400 <<<"$2")"; }
aviso() { echo "  aviso $1"; }
parte() { echo; echo "$1"; }

# ---------- pedidos pela rede
eu=celular; espera=30; cod=0; resp=""
cru() { # argumentos do curl, sem cabeçalho nenhum a mais
  : >"$t/resp"
  cod="$(curl -s -m "$espera" -o "$t/resp" -w '%{http_code}' "$@")"
  resp="$(cat "$t/resp")"
}
pede() { # comando, corpo em JSON
  printf %s "${2:-{\}}" >"$t/corpo"
  cru -H "x-eu: $eu" -H 'Content-Type: application/json' --data-binary "@$t/corpo" "$url/api/$1"
}
deu() { [ "$cod" = 200 ]; }
q() { jq -r "$@" <<<"$resp" 2>/dev/null; }
se() { if jq -e "$@" <<<"$resp" >/dev/null 2>&1; then deu; else false; fi; }
vale() { local n="$1"; shift; if se "$@"; then bom "$n"; else ruim "$n" "$cod $resp"; fi; } # nome, conta do jq
nega() { # o pedido que acabou de sair tem de ser recusado, com um texto que explique
  if deu || [ "$cod" = 000 ]; then ruim "$1" "$cod $resp"
  elif [ -z "$resp" ]; then ruim "$1 (recusou sem explicar)" "$cod"
  elif [ "$resp" = "comando desconhecido" ]; then ruim "$1 (o comando não existe)"
  else bom "$1"; fi
}
barra() { # nome, argumentos do curl: pedido suspeito, pode até só fechar a conexão
  local n="$1"; shift; espera=5; cru "$@"; espera=30
  if [[ "$cod" =~ ^(000|4..)$ ]]; then bom "$n"; else ruim "$n" "$cod $resp"; fi
}
corpo() { jq -nc "$@"; }

abre_programa() { # espera a porta por até 30 s; sem porta, devolve erro
  ( cd "$t" && exec env -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
    HOME="$casa" XDG_CONFIG_HOME="$casa/.config" XDG_DATA_HOME="$casa/.local/share" XDG_CACHE_HOME="$casa/.cache" \
    PATH="$t/falsos:$PATH" GDK_BACKEND=x11 NO_AT_BRIDGE=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 \
    https_proxy=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 no_proxy=127.0.0.1 \
    MULTITRACK_PASTA="$pasta" MULTITRACK_MUDO=1 MULTITRACK_LACO=1 MULTITRACK_ATUALIZACAO="$t/atualizacao.txt" MULTITRACK_NUVEM="http://127.0.0.1:$(cat "$t/porta-gh")" "$prog" ) >>"$t/saida" 2>&1 &
  app=$!; porta=""
  local ate=$((SECONDS + 30))
  while [ "$SECONDS" -lt "$ate" ] && kill -0 "$app" 2>/dev/null; do
    porta="$(ss -Hltnp 2>/dev/null | grep "pid=$app," | grep -o '127\.0\.0\.1:73[78][0-9]' | head -n1 | cut -d: -f2)"
    [ -n "$porta" ] && break
    sleep 0.2
  done
  url="http://127.0.0.1:$porta"
  [ -n "$porta" ]
}

# quem desliga o computador também é de mentira: o teste só anota o que o programa pediu
mkdir -p "$t/falsos"
for c in systemctl loginctl shutdown; do
  printf '#!/bin/sh\necho "%s $*" >>"%s/desligou"\n[ -e "%s/nao-desliga" ] && { echo "sem permissao" >&2; exit 1; }\nexit 0\n' "$c" "$t" "$t" >"$t/falsos/$c"
done
chmod +x "$t/falsos"/*

# ---------- pastas de mentira, com nomes de um Linux em português
mkdir -p "$casa"/{.config,.ssh,Documentos,Downloads} "$m"/{"Ação e Graça",.escondida,"Faixa 10","Faixa 2",Muitas,Pequena,Trancada,Onze,Oito} "$fora/segredo" "$pasta"
# a memória do computador faz de HD externo: para o programa, é outro disco
hdx="$(mktemp -d /dev/shm/multitrack-XXXXXX)"
sed "s|\$HD|$hdx|" >"$casa/.config/user-dirs.dirs" <<'FIM'
XDG_DOWNLOAD_DIR="$HD"
XDG_DOCUMENTS_DIR="$HOME/Documentos"
XDG_MUSIC_DIR="$HOME/Músicas"
FIM
printf 'pcm.!default { type null }\nctl.!default { type null }\n' >"$casa/.asoundrc"
find "$musica" -maxdepth 1 -type f -exec cp -t "$m/Ação e Graça" -- {} +
# três segundos de silêncio: as importações pequenas não podem demorar
curto="$t/curto.wav"
python3 -I - "$curto" <<'FIM'
import sys, wave
w = wave.open(sys.argv[1], "wb"); w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000); w.writeframes(bytes(2 * 48000 * 30)); w.close()
FIM
cp "$curto" "$m/Pequena/Violão.wav"
cp "$curto" "$fora/segredo/Baixo.wav"
cp "$curto" "$m/.escondida/Baixo.wav"; cp "$curto" "$casa/.ssh/Baixo.wav"
for i in $(seq 11); do mkdir "$m/Onze/Canto $i"; cp "$curto" "$m/Onze/Canto $i/Piano.wav"; done
for i in $(seq 8); do mkdir "$m/Oito/Hino $i"; for j in 1 2 3 4; do cp "$curto" "$m/Oito/Hino $i/Voz $j.wav"; done; done
velha="$m/$(printf 'Cora\347\343o')" # nome que veio de um Windows antigo: não é UTF-8
mkdir "$velha"; cp "$curto" "$velha/$(printf 'Viol\343o.wav')"
(cd "$m/Muitas" && seq -f 'Pasta %g' 505 | tr '\n' '\0' | xargs -0 mkdir)
echo segredo >"$m/anotações.txt"
echo PK >"$m/pacote.zip"
ln -s "$fora/segredo" "$m/Atalho para fora"
ln -s "$m/Pequena" "$m/Atalho para dentro"
ln -s "$fora/segredo/Baixo.wav" "$m/Pequena/Atalho.wav"
chmod 000 "$m/Trancada"
echo '{"ligada":false,"pin":"123456"}' >"$pasta/rede.json" # como a 0.8 deixou, e desligada
echo '{"aparelho":"Mesa","saida":2}' >"$pasta/ajustes.json"

# número fixo, e não -displayfd: no WSL a pasta dos soquetes é só de leitura e ele tentaria para sempre
for n in $(seq 90 120); do
  grep -q "X11-unix/X$n\$" /proc/net/unix && continue
  Xvfb ":$n" -screen 0 1366x768x24 -nolisten tcp >/dev/null 2>&1 &
  tela=$!; export DISPLAY=":$n"
  for _ in $(seq 50); do grep -q "X11-unix/X$n\$" /proc/net/unix && break 2; kill -0 "$tela" 2>/dev/null || break; sleep 0.1; done
  tela=""
done
[ -n "$tela" ] || { echo "O Xvfb não abriu"; exit 2; }

parte "Abrir"
n="abre com o painel no ar, mesmo com o rede.json antigo dizendo desligada"
if abre_programa; then bom "$n (porta $porta)"
else ruim "$n" "$(tail -n 5 "$t/saida")"; echo; echo "Sem rede não dá para seguir."; exit 1; fi

# ---------- segurança
parte "Rede sem PIN"
cru "$url/"; if deu; then bom "a página abre"; else ruim "a página abre" "$cod"; fi
if grep -qiw pin <<<"$resp"; then ruim "a página não fala mais em PIN"; else bom "a página não fala mais em PIN"; fi
cru "$url/tela.js"; if ! deu || grep -q 'x-pin\|novoPin' <<<"$resp"; then ruim "a tela não manda mais PIN"; else bom "a tela não manda mais PIN"; fi
pede inicio; vale "entra sem PIN" '.biblioteca | type == "array"'
echo "        versão $(q .versao)"
api=(-H 'Content-Type: application/json' -d '{}' "$url/api/inicio")
barra "sem x-eu não entra" "${api[@]}"
barra "x-eu vazio não entra" -H 'x-eu;' "${api[@]}"
barra "ninguém se passa pelo computador (x-eu: pc)" -H 'x-eu: pc' "${api[@]}"
barra "Origin de outro site" -H 'x-eu: a' -H 'Origin: http://site-ruim.com' "${api[@]}"
barra "Origin nulo" -H 'x-eu: a' -H 'Origin: null' "${api[@]}"
barra "Origin com outra porta" -H 'x-eu: a' -H 'Origin: http://127.0.0.1:1' "${api[@]}"
barra "Origin parecido com o Host" -H 'x-eu: a' -H "Origin: http://127.0.0.1:$porta.site-ruim.com" "${api[@]}"
barra "Host com nome de site" -H 'x-eu: a' -H "Host: site-ruim.com:$porta" "${api[@]}"
barra "Host e Origin iguais, mas com nome de site" -H 'x-eu: a' -H "Host: site-ruim.com:$porta" -H "Origin: http://site-ruim.com:$porta" "${api[@]}"
barra "Host que só começa como IP" -H 'x-eu: a' -H 'Host: 127.0.0.1.site-ruim.com' "${api[@]}"
barra "Host que só começa como localhost" -H 'x-eu: a' -H 'Host: localhost.site-ruim.com' "${api[@]}"
barra "sem Host" -H 'x-eu: a' -H 'Host:' "${api[@]}"
barra "a página também não sai para Host de site" -H 'Host: site-ruim.com' "$url/"
nome="$(hostname | cut -d. -f1 | tr 'A-Z' 'a-z')"
barra "Host .local de outro computador" -H 'x-eu: a' -H "Host: outro-$nome.local:$porta" "${api[@]}"
for h in "$nome.local:$porta" "$nome-2.local:$porta" "127.0.0.1:$porta" "localhost:$porta" "192.168.0.10:$porta" "[::1]:$porta"; do
  cru -H 'x-eu: a' -H "Host: $h" -H "Origin: http://$h" "${api[@]}"; if deu; then bom "atende em $h"; else ruim "atende em $h" "$cod $resp"; fi
done
cors="$(curl -si -m 5 -H 'x-eu: a' -H "Origin: $url" "${api[@]}"; curl -si -m 5 -X OPTIONS -H 'Origin: http://site-ruim.com' -H 'Access-Control-Request-Method: POST' -H 'Access-Control-Request-Headers: x-eu' "$url/api/inicio")"
if grep -qi '^access-control' <<<"$cors"; then ruim "nunca responde CORS"; else bom "nunca responde CORS"; fi
# promete 1 MB e não manda: quem não pode entrar tem de ser recusado sem esperar o corpo.
# E 80 conexões paradas de um aparelho (127.0.0.2) não podem deixar os outros de fora.
if python3 -I - "$porta" <<'FIM'
import socket, sys
s = socket.create_connection(("127.0.0.1", int(sys.argv[1])), 3)
s.sendall(b"POST /api/inicio HTTP/1.1\r\nHost: site-ruim.com\r\nx-eu: a\r\nContent-Length: 1000000\r\n\r\n{")
r = s.recv(100)
sys.exit(0 if r == b"" or b" 4" in r else 1)
FIM
then bom "recusa antes de ler o corpo"; else ruim "recusa antes de ler o corpo"; fi
python3 -I - "$porta" "$t/presas" <<'FIM' &
import socket, sys, time
v = []
for _ in range(80):
    try: v.append(socket.create_connection(("127.0.0.1", int(sys.argv[1])), 2, ("127.0.0.2", 0)))
    except OSError: break
open(sys.argv[2], "w").close()
time.sleep(4)
FIM
presas=$!
for _ in $(seq 100); do [ -e "$t/presas" ] && break; sleep 0.1; done
espera=3; pede estado; espera=30
if deu; then bom "um aparelho cheio de conexões não tranca os outros"; else ruim "um aparelho cheio de conexões não tranca os outros" "$cod"; fi
wait "$presas"
cru "$url/versao"; if deu && [[ "$resp" =~ ^[0-9]+(\.[0-9]+)+$ ]]; then bom "diz a versão para quem confere a atualização ($resp)"; else ruim "diz a versão para quem confere a atualização" "$cod $resp"; fi
barra "a versão também não sai para Host de site" -H 'Host: site-ruim.com' "$url/versao"

# ---------- tudo pela web
parte "Configurar pela web"
pede inventado; if deu; then ruim "comando que não existe é recusado"; else bom "comando que não existe é recusado"; fi
pede fecha; nega "encerrar de vez, só no computador"
sleep 1; kill -0 "$app" 2>/dev/null || { ruim "o programa continua aberto"; exit 1; }
for c in holy apaga completa poe_capa soma pacote saida_som atualiza inicia_junto cifras_pasta cifras_usa cifras_responde cifra_desfaz cifra_outra apaga_desfaz; do
  pede "$c"
  if [ "$cod" = 000 ] || [[ "$resp" == *"no computador"* || "$resp" == "comando desconhecido" ]]; then ruim "liberado na web: $c" "$cod $resp"; else bom "liberado na web: $c"; fi
done
pede rede; vale "endereços e QR" --arg n "$nome" '(.enderecos | type == "array") and (.qr | type == "string") and (.nome | startswith("http://" + $n + ".local:"))'
pede inicio; vale "sabe que é Linux" '.sistema == "linux"'
pede salva_ajustes '{"v":{"aparelho":"Outro","saida":0,"fadeS":3}}'; pede inicio
vale "salvar ajustes não troca a saída de som por acidente" '.ajustes.aparelho == "Mesa" and .ajustes.saida == 2 and .ajustes.fadeS == 3'
espera=5; pede holy '{"ligado":false,"endereco":"site-ruim.com:80","token":"segredo-de-teste"}'; espera=30
if deu; then vale "Holyrics só em endereço da rede local" '.endereco == "" and .temToken == false'; else nega "Holyrics só em endereço da rede local"; fi
pede inicio; if grep -q segredo-de-teste <<<"$resp"; then ruim "o token do Holyrics não volta para a tela"; else bom "o token do Holyrics não volta para a tela"; fi

parte "Iniciar junto com o Linux"
auto="$casa/.config/autostart/multitrack.desktop"
if grep -qx 'Exec=/usr/bin/multitrack' "$auto" 2>/dev/null && ! grep -qi '^hidden=true' "$auto"; then bom "vem ligado na primeira abertura"; else ruim "vem ligado na primeira abertura" "$(cat "$auto" 2>&1)"; fi
pede inicio; vale "a tela mostra ligado" '.iniciaJunto == true'
pede inicia_junto '{"sim":false}'; vale "desliga pela web" '.iniciaJunto == false'
if grep -qi '^hidden=true' "$auto"; then bom "o arquivo fica desligado"; else ruim "o arquivo fica desligado" "$(cat "$auto")"; fi

parte "Aviso de atualização"
pede inicio; agora="$(q .versao)"
procura() { echo "$1 $(printf 0%.0s {1..64})" >"$t/atualizacao.txt"; pede procura_atualizacao; }
pede estado; vale "sem internet, silêncio" '.atualizacao == null'
procura "$agora"; vale "a mesma versão não avisa" '.nova == null'
procura 0.9.0; vale "versão menor não avisa" '.nova == null'
procura 99.10.0; vale "avisa a versão maior" --arg v "$agora" '.versao == $v and .nova == "99.10.0"'
pede estado; vale "o aviso aparece" '.atualizacao.versao == "99.10.0" and .atualizacao.fase == "disponivel"'
eu=outro; pede atualiza '{"sim":false}'; eu=celular; pede estado; vale "\"Não\" numa tela esconde em todas" '.atualizacao == null'
procura 99.10.0; pede estado; vale "procurar de novo volta a avisar" '.atualizacao.fase == "disponivel"'
if [ ! -e /usr/lib/multitrack/atualiza ]; then # sem o ajudante instalado, o pedido tem de falhar sem derrubar nada
  pede atualiza '{"sim":true}'; for _ in $(seq 50); do pede estado; se '.atualizacao.fase == "erro"' && break; sleep 0.2; done
  vale "se não deu para atualizar, diz por quê e continua aberto" '.atualizacao.fase == "erro" and (.atualizacao.texto | length > 0)'
fi
pede atualiza '{"sim":false}'; rm -f "$t/atualizacao.txt"

# ---------- explorador
parte "Explorador"
lista() { pede pastas "$(corpo --arg c "$1" '{caminho: $c}')"; }
pede pastas; vale "sem pasta padrão, começa nos lugares" '.caminho == "" and .acima == null and (.itens | length > 0) and all(.itens[]; .tipo == "lugar")'
lista /; vale "\"/\" mostra os lugares" '.caminho == "" and .acima == null and all(.itens[]; .tipo == "lugar")'
for p in "$casa" "$casa/Documentos" "$hdx" "$m"; do
  vale "lugar: ${p#"$t/"}" --arg p "$p" 'any(.itens[]; .caminho == $p)'
done
for p in "/media/${USER:-$(id -un)}"/* "/run/media/${USER:-$(id -un)}"/*; do
  mountpoint -q "$p" 2>/dev/null && vale "disco montado aparece: $p" --arg p "$p" 'any(.itens[]; .caminho == $p)'
done
lista "$m"
vale "abre a pasta com acento" --arg p "$m" '.caminho == $p and .nome == "Músicas" and .padrao == false and .cortado == false'
faixas="$(find "$m/Ação e Graça" -type f | grep -ciE '\.(wav|mp3|m4a|aac|flac|ogg|aiff?)$')"
vale "conta os áudios de cada pasta" --argjson n "$faixas" 'any(.itens[]; .nome == "Ação e Graça" and .tipo == "pasta" and .audios == $n)'
vale "mostra o zip" 'any(.itens[]; .nome == "pacote.zip" and .tipo == "zip" and .bytes == 3)'
vale "esconde ocultos e o que não é áudio" 'all(.itens[]; (.nome | startswith(".") | not) and .nome != "anotações.txt")'
vale "pastas primeiro, em ordem natural" '[.itens[].tipo] as $x | ($x | rindex("pasta")) < ($x | index("zip")) and ([.itens[].nome] | index("Faixa 2") < index("Faixa 10"))'
vale "atalho que sai dos lugares não aparece" 'all(.itens[]; .nome != "Atalho para fora")'
quebrada="$(q '.itens[] | select(.nome | startswith("Cora")) | .caminho')"
if [ -n "$quebrada" ]; then lista "$quebrada"; vale "abre pasta com nome que não é UTF-8" '.itens | length == 1'
else aviso "a pasta com nome que não é UTF-8 não aparece na lista"; fi
lista "$m/Ação e Graça"; vale "mostra os áudios com o tamanho" --argjson n "$faixas" '[.itens[] | select(.tipo == "audio" and .bytes > 0)] | length == $n'
lista "$casa"; vale "na raiz de um lugar, acima volta aos lugares" '.acima == "/"'
lista "$m/Muitas"; vale "corta em 500 itens, na ordem" '(.itens | length) == 500 and .cortado == true and .itens[499].nome == "Pasta 500"'
for p in /etc "$fora" "$casa/../fora" "$m/../../fora/segredo" "$m/Atalho para fora" "$casa/.ssh" "$casa/.config" "$m/.escondida" \
  "$casa/não existe" "Músicas" "../.." "/proc/self/root/etc" '\\servidor\pasta' '\\?\C:\Windows' '//servidor/pasta'; do
  lista "$p"; nega "recusa abrir: ${p/#"$t/"}"
done
lista "$m/Atalho para dentro"
if deu; then vale "atalho que fica dentro abre a pasta verdadeira" --arg p "$m/Pequena" '.caminho == $p'; else nega "atalho que fica dentro é recusado"; fi
if [ "$(id -u)" != 0 ]; then
  lista "$m/Trancada"; nega "pasta sem permissão vira mensagem"; echo "        \"$resp\""
fi

# ---------- importar
parte "Importar pela rede"
manda() { # nome da lista (vazio = nenhuma), caminhos...
  local l="$1"; shift
  pede importa "$(corpo --arg l "$l" '{caminhos: $ARGS.positional} + (if $l == "" then {} else {lista: $l} end)' --args "$@")"
}
quantas() { pede inicio; q '.biblioteca | length'; }
antes_n=null
acaba() { # espera o resultado da importação que começou depois de `antes_n`
  local ate=$((SECONDS + ${1:-60}))
  while [ "$SECONDS" -lt "$ate" ]; do pede estado; se --argjson n "$antes_n" '.importou != null and .importou.n != $n' && return; sleep 0.1; done
  false
}
marca_n() { pede estado; antes_n="$(q '.importou.n // null')"; }
for p in "$fora/segredo" "$fora/segredo/Baixo.wav" "$m/Atalho para fora" "$m/Pequena/Atalho.wav" "$m/.escondida" "$casa/.ssh" "$m/../../fora/segredo"; do
  manda "" "$p"; nega "não importa: ${p/#"$t/"}"
done
manda "" "$m/Pequena" "$fora/segredo"; nega "um caminho ruim no meio derruba o pedido todo"
manda "" "$m/Onze"; nega "recusa mais de 10 músicas"; echo "        \"$resp\""
[ "$(quantas)" = 0 ] && bom "nada foi importado até aqui" || ruim "nada foi importado até aqui" "$resp"

pede salva_repertorios '{"v":{"atual":0,"listas":[{"nome":"Culto","ids":[]},{"nome":"Ensaio","ids":[]}]}}'
vale "salvar repertório devolve a versão" '.versao | type == "number"'
marca_n; comeco=$SECONDS
espera=5; manda Ensaio "$m/Ação e Graça"; espera=30; vale "responde na hora" '.comecou == true and .musicas == 1 and (.n | type == "number")'; pedida="$(q .n)"
andou=""; for _ in $(seq 100); do pede estado; andou="$(q .progresso)"; { [ -n "$andou" ] || se --argjson n "$antes_n" '.importou.n? != $n'; } && break; sleep 0.05; done
if [ -n "$andou" ]; then bom "o andamento aparece: $andou"; else ruim "o andamento aparece" "$resp"; fi
espera=3; manda "" "$m/Pequena"; espera=30
if deu; then ruim "o segundo a importar recebe erro na hora" "$resp"; else nega "o segundo a importar recebe erro na hora"; echo "        \"$resp\""; fi
acaba 900; vale "o resultado sai no estado" --argjson n "${pedida:-0}" '.importou.n == $n and .importou.ok and .importou.nomes == ["Ação e Graça"] and .progresso == ""'
echo "        em $((SECONDS - comeco)) s"
vale "não abre música sozinha" '.id == null'
pede inicio; id="$(q '.biblioteca[0].id')"
vale "a música entrou com todas as faixas" --argjson n "$faixas" '.biblioteca | length == 1 and .[0].faixas == $n'
vale "entrou no repertório pedido, e só nele" --arg i "$id" '.repertorios.listas | map(.ids) == [[], [$i]]'
marca_n; manda "" "$m/Pequena"; acaba; vale "a segunda importação tem outro número" '.importou.ok'
pede inicio; pequena="$(q --arg i "$id" '.biblioteca[] | select(.id != $i) | .id')"
vale "o atalho de dentro da pasta não vira faixa" --arg i "$pequena" 'any(.biblioteca[]; .id == $i and .faixas == 1)'
if [ -n "$quebrada" ]; then marca_n; manda "" "$quebrada"; acaba; vale "importa pasta com nome que não é UTF-8" '.importou.ok'; fi
ha="$(quantas)"; marca_n; manda "" "$m/Oito"; vale "conta as músicas antes de começar" '.musicas == 8'
pede cancela_importa; if deu; then acaba; veio=$(($(quantas) - ha)); [ "$veio" -lt 8 ] && bom "cancelar para no meio ($veio de 8)" || ruim "cancelar para no meio" "vieram as $veio"
else ruim "cancelar para no meio" "$cod $resp"; acaba; fi

parte "Repertório em duas telas"
pede inicio; v="$(q -c .repertorios)"; base="$(q '.repertorios.versao // null')"
rep() { pede salva_repertorios "$(corpo --argjson v "$1" --argjson b "$2" '{v: $v, base: $b}')"; }
rep "$v" "$base"; vale "salva com a versão certa" --argjson b "$base" '.versao != $b'
rep "$v" "$base"; nega "a versão velha é recusada"; echo "        \"$resp\""
pede salva_repertorios '{"v":{"atual":0}}'; nega "repertório sem listas é recusado"
pede inicio; rep "$(q -c '.repertorios | .atual = 1')" "$(q .repertorios.versao)"
pede inicio; vale "a rede não troca o repertório aberto no computador" '.repertorios.atual == 0'

# ---------- cifra
parte "Cifra"
pede abre "$(corpo --arg i "$id" '{id: $i}')"; vale "abre a música" --arg i "$id" '.id == $i'
dur="$(q .duracao)"; bpm="$(q .bpm)"; tempos="$(q .tempos)"; den="$(q .den)"; ini="$(q .inicio)"; veloc="$(q .veloc)"
[ "$(jq -n "${bpm:-0} > 0")" = true ] || bpm=120
echo "        $bpm BPM, $((dur / 48000)) s"
cat >"$t/cifra.txt" <<'FIM'
[Intro]
G  D/F#  Em7  C

Verso 1:
G            D/F#
Primeira linha do teste
Em7          C
Segunda linha do teste

[Refrão]
G              D
Canta o refrão agora
A7M        C9
A E a banda vai junto

Verso 2:
C          G
Terceira linha do teste
Am7         D4
Quarta linha para cantar
FIM
linha() { grep -nFx -- "$1" "$t/cifra.txt" | cut -d: -f1 | awk '{print $1 - 1}'; }
v1="$(linha 'Primeira linha do teste')"; r1="$(linha 'Canta o refrão agora')"; r2="$(linha 'A E a banda vai junto')"; v3="$(linha 'Terceira linha do teste')"; v4="$(linha 'Quarta linha para cantar')"
le_cifra() { pede cifra "$(corpo --arg i "${1:-$id}" '{id: $i}')"; }
salva() { # texto, marcas, capo, música, velocidade, versão: sem valor, os certos
  local ver="${6:-}"
  [ -n "$ver" ] || { le_cifra "${4:-$id}"; ver="$(q '.cifra.versao // 0')"; }
  pede cifra_salva "$(corpo --arg i "${4:-$id}" --rawfile t "${1:-$t/cifra.txt}" --argjson m "${2:-$marcas}" --argjson c "${3:-2}" --argjson v "${5:-$veloc}" --argjson w "${ver:-0}" \
    '{id: $i, texto: $t, tom: "G", capo: $c, marcas: $m, veloc: $v, versao: $w}')"
}
encaixa() { pede cifra_encaixa "$(corpo --arg i "$id" --rawfile t "$t/cifra.txt" '{id: $i, texto: $t}')"; }

le_cifra; vale "música sem cifra vem vazia" '.cifraLinhas == []'
encaixa; vale "sem letra nem partes, não inventa marca" '.como == "nada" and .marcas == []'
# cinco partes do mesmo tamanho, com o refrão duas vezes, começando no compasso
partes="$(jq -nc --argjson d "$dur" --argjson b "$bpm" --argjson t "$tempos" --argjson i "$ini" '
  (48000 * 60 / $b * $t) as $c | ((($d - $i) / $c / 5) | floor) as $n
  | ["Intro", "Verso 1", "Refrão", "Verso 2", "Refrão"] | to_entries | map({nome: .value, ini: (($i + .key * $n * $c) | round)})')"
muda() { pede muda "$(corpo --arg i "$1" --argjson b "$2" --argjson t "$tempos" --argjson d "$den" --argjson ini "$ini" --argjson p "$3" \
  '{salvar: true, m: {id: $i, bpm: $b, tempos: $t, den: $d, inicio: $ini, partes: $p, guias: [], ordem: []}}')"; }
muda "$id" "$bpm" "$partes"; vale "marca cinco partes" '[.blocos[] | select(.nome == "Refrão")] | length == 2'
blocos="$(q -c .blocos)"
vale "a guia do app vem desligada" '.guiaApp == false'
pede muda "$(corpo --arg i "$id" --argjson b "$bpm" --argjson t "$tempos" --argjson d "$den" --argjson ini "$ini" --argjson p "$partes" \
  '{salvar: true, m: {id: $i, bpm: $b, tempos: $t, den: $d, inicio: $ini, partes: $p, guias: [], ordem: [], guiaApp: true}}')"
vale "liga a guia do app na música" '.guiaApp == true'
muda "$id" "$bpm" "$partes"; vale "editar outra coisa não desliga a guia do app" '.guiaApp == true'
# Tap tempo: doze batidas com a mão torta (até 24 ms) e um pouco atrasada, do quarto compasso em diante
bate() { pede tap "$(corpo --arg i "$id" --argjson b "$(jq -n "$bpm * $1")" --argjson c "$(jq -n "$ini + 48000 * 60 / $bpm * $tempos * 4")" \
  '{id: $i, t: [range(12) | . * 48000 * 60 / $b + $c + 700 + ((. * 7919 % 13) - 6) * 190]}')"; }
bate 1; vale "o Tap acha o andamento da música" --argjson b "$bpm" '(.bpm - $b | fabs) < 0.1 and .certeza != "batidas"'
bate 0.5; vale "o Tap aceita a metade, se a pessoa bater assim" --argjson b "$bpm" '(.bpm * 2 - $b | fabs) < 0.1'
pede tap "$(corpo --arg i "$id" '{id: $i, t: [1, 24000]}')"; nega "duas batidas não bastam"
pede muda "$(corpo --arg i "$id" --argjson b "$bpm" --argjson ini "$ini" --argjson p "$partes" \
  '{salvar: true, m: {id: $i, bpm: $b, tempos: 3, den: 4, inicio: $ini, partes: $p, guias: [], ordem: [], clickPasso: 2}}')"
vale "troca o compasso, e o click que não cabe volta ao normal" '.tempos == 3 and .clickPasso == 1'
pede muda "$(corpo --arg i "$id" --argjson b "$bpm" --argjson t "$tempos" --argjson d "$den" --argjson ini "$ini" --argjson p "$partes" \
  '{salvar: true, m: {id: $i, bpm: $b, tempos: $t, den: $d, inicio: $ini, partes: $p, guias: [], ordem: [], clickPasso: 0}}')"
vale "volta ao compasso de antes, com as partes no lugar" --argjson t "$tempos" --argjson p "$partes" '.tempos == $t and .partes == $p and (.clickPasso // 0) == 0'

encaixa; vale "com partes, encaixa pelas partes" '.como == "partes"'
vale "marcas em ordem e dentro da música" --argjson d "$dur" '(.marcas | length > 0) and ([.marcas[].ini] | . == sort) and all(.marcas[]; .ini >= 0 and .ini < $d)'
no_bloco() { # nome do bloco, linhas: cada marca dessas linhas cai num bloco com esse nome
  vale "$1: as marcas caem na parte certa" --argjson b "$blocos" --arg n "$1" --argjson l "[$2]" '
    [.marcas[] | select(.linha as $x | $l | index($x) != null)] | length > 0 and all(.[]; .ini as $i | any($b[]; .nome == $n and $i >= .ini - 2 and $i < .fim))'
}
no_bloco "Verso 1" "$v1"; no_bloco "Refrão" "$r1,$r2"; no_bloco "Verso 2" "$v3,$v4"
vale "o refrão repetido ganha marca nas duas vezes" --argjson l "$r1" '[.marcas[] | select(.linha == $l)] | length == 2'
marcas="$(q -c '.marcas // []')"
le_cifra; vale "encaixar não salva nada" '.cifraLinhas == []'

pede estado; rev="$(q .rev)"; cv="$(q '.cifraV // 0')"
salva; vale "salva e devolve a cifra" --argjson m "$marcas" '.cifra.tom == "G" and .cifra.capo == 2 and .cifra.marcas == $m and (.cifraLinhas | length > 0)'
vale "a cifra nova acompanha o tom" '.cifra.fixa == false'
pede cifra_salva "$(corpo --arg i "$id" --rawfile t "$t/cifra.txt" --argjson m "$marcas" '{id: $i, texto: $t, tom: "G", capo: 2, marcas: $m, fixa: true}')"
vale "liga Não mexer nos acordes" --argjson m "$marcas" '.cifra.fixa == true and .cifra.marcas == $m'
salva; vale "salvar outra coisa não desliga" '.cifra.fixa == true'
pede cifra_salva "$(corpo --arg i "$id" --rawfile t "$t/cifra.txt" --argjson m "$marcas" '{id: $i, texto: $t, tom: "G", capo: 2, marcas: $m, fixa: false}')"
vale "desliga Não mexer nos acordes" '.cifra.fixa == false'
versao="$(q '.cifra.versao // 0')"
vale "acordes no lugar certo do verso" --argjson i "$v1" 'any(.cifraLinhas[]; .i == $i and .tipo == "verso" and .texto == "Primeira linha do teste" and ([.acordes[] | [.pos, .nome]] == [[0, "G"], [13, "D/F#"]]))'
vale "\"A E a banda\" é letra, não acorde" --argjson i "$r2" 'any(.cifraLinhas[]; .i == $i and .tipo == "verso" and .texto == "A E a banda vai junto" and ([.acordes[].nome] == ["A7M", "C9"]))'
vale "títulos viram partes" '[.cifraLinhas[] | select(.tipo == "parte")] | length == 4'
eu=outro; pede estado "$(corpo --argjson r "$rev" '{desde: $r}')"; eu=celular
vale "a outra tela vê a versão nova da cifra, sem recarregar tudo" --argjson c "$cv" --argjson v "$versao" --argjson r "$rev" '.cifraV == $v and .cifraV != $c and .outros == false and .rev == $r'
salva "" "" "" "" "" "$((versao - 1))"; nega "versão velha da cifra é recusada"; echo "        \"$resp\""
if jq -e '.cifra.marcas | length > 0' "$pasta/musicas/$id/musica.json" >/dev/null; then bom "fica gravada na ficha"; else ruim "fica gravada na ficha"; fi
head -c 66000 /dev/zero | tr '\0' a >"$t/grande.txt"
salva "$t/grande.txt" '[]'; nega "recusa texto acima de 64 KB"
salva "" '[]' 12; if deu; then vale "capotraste não passa de 11" '.cifra.capo <= 11'; else nega "capotraste não passa de 11"; fi
salva "" '[{"ini":0,"linha":9999}]'; if deu; then vale "marca em linha que não existe não fica" '.cifra.marcas == []'; else nega "marca em linha que não existe não fica"; fi
salva "" "[{\"ini\":48000,\"linha\":$v1}]" 0 "" "$(jq -n "$veloc * 2")"; vale "marcas de outra velocidade são convertidas" '.cifra.marcas[0].ini | . >= 95998 and . <= 96002'
printf '{key: D}\r\n{capo: 2}\r\n{soc}\r\nCanta o refrão [G]agora\r\n{eoc}\r\n' >"$t/pro.txt"
salva "$t/pro.txt" '[]'; vale "ChordPro: posição contada em letras, com acento antes" 'any(.cifraLinhas[]; .texto == "Canta o refrão agora" and .acordes == [{pos: 15, nome: "G"}])'
vale "fim de linha do Windows vira o comum" '.cifra.texto | contains("\r") | not'
pede cifra_salva '{"id":"não existe","texto":"","tom":"","capo":0,"marcas":[],"veloc":1,"versao":0}'; nega "não salva em música que não existe"
salva "" '[]' 3 "$pequena"; vale "salva em música que não está aberta" '.cifra.capo == 3'
salva; vale "volta à cifra do teste" --argjson m "$marcas" '.cifra.marcas == $m'

parte "Várias cifras na mesma música"
outra() { pede cifra_outra "$(corpo --arg i "$id" --arg a "$1" --arg n "${2:-}" --argjson q "${3:-0}" '{id: $i, acao: $a, nome: $n, qual: $q}')"; }
pede estado; cv="$(q .cifraV)"
outra cria Guitarra; vale "cria a cifra da guitarra, vazia" '.qual > 0 and .cifra.texto == "" and ([.cifras[].nome] == ["", "Guitarra"])'
gt="$(q .qual)"; gtv="$(q .cifra.versao)"
pede estado; vale "as outras telas ficam sabendo" --argjson c "$cv" '.cifraV != $c'
outra cria guitarra; nega "não cria duas com o mesmo nome"
printf 'E\nSó da guitarra\n' >"$t/gt.txt"
pede cifra_salva "$(corpo --arg i "$id" --rawfile t "$t/gt.txt" --argjson q "$gt" --argjson w "$gtv" --argjson v "$veloc" '{id: $i, qual: $q, texto: $t, tom: "E", capo: 4, marcas: [{ini: 48000, linha: 1}], veloc: $v, versao: $w, apertada: true}')"
vale "cada cifra com o seu texto, tom e marcação" --argjson m "$marcas" '.cifras[0].cifra.tom == "G" and .cifras[0].cifra.marcas == $m and .cifras[1].cifra.tom == "E" and .cifras[1].cifra.capo == 4 and (.cifras[1].cifra.marcas | length == 1)'
outra nome Violão 0; vale "dá nome à primeira" '[.cifras[].nome] == ["Violão", "Guitarra"]'
if jq -e '(.cifrasOutras | length == 1) and .cifraNome == "Violão" and .cifra.tom == "G"' "$pasta/musicas/$id/musica.json" >/dev/null; then bom "as duas ficam gravadas na ficha"; else ruim "as duas ficam gravadas na ficha"; fi
outra tira "" "$gt"; vale "apaga só a da guitarra" --argjson m "$marcas" '(.cifras | length == 1) and .cifra.marcas == $m'
outra tira "" 0; nega "a única cifra não some por aqui"

parte "Cifra avulsa em PDF"
python3 -I - "$t/avulsa.pdf" <<'FIM'
import sys
# uma cifra só, em duas páginas, com a folha virando entre o acorde e a letra
pag=[["Capotraste na 3a casa","G          D","Primeira linha do PDF","Em         C9"],["Segunda linha do PDF"]]
o=[b"<< /Type /Catalog /Pages 2 0 R >>",b"<< /Type /Pages /Count 2 /Kids [4 0 R 6 0 R] >>",b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>"]
for i,p in enumerate(pag):
    s="BT /F1 10 Tf 24 TL 40 780 Td "+" ".join("(%s) Tj T*"%l for l in p)+" ET"
    o+=[b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents %d 0 R >>"%(5+i*2),("<< /Length %d >>\nstream\n%s\nendstream"%(len(s),s)).encode()]
b=b"%PDF-1.4\n";w=[]
for i,x in enumerate(o,1): w.append(len(b)); b+=b"%d 0 obj\n"%i+x+b"\nendobj\n"
x=len(b); b+=b"xref\n0 %d\n0000000000 65535 f \n"%(len(o)+1)+b"".join(b"%010d 00000 n \n"%q for q in w)+b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n"%(len(o)+1,x)
open(sys.argv[1],"wb").write(b)
FIM
avulsa() { cru -H "x-eu: $eu" -H "x-nome: $2" --data-binary "@$1" "$url/api/cifra_pdf_envia"; }
avulsa "$t/avulsa.pdf" d1; vale "lê o PDF, com capotraste, e junta as páginas" '.capo == 3 and .texto == "G          D\nPrimeira linha do PDF\nEm         C9\nSegunda linha do PDF"'
pede foto_lida '{"pedido":"d1"}'; vale "quem perdeu a resposta busca depois" '.texto | contains("Segunda linha do PDF")'
printf 'isto não é um PDF' >"$t/nada.pdf"; avulsa "$t/nada.pdf" d2; nega "o que não é PDF é recusado"
if [ ! -e "$pasta/cifra-chegando" ]; then bom "o PDF não fica guardado"; else ruim "o PDF não fica guardado"; fi
le_cifra; vale "ler o PDF não muda a cifra sozinho" --argjson m "$marcas" '.cifra.marcas == $m'
if command -v convert >/dev/null && convert -size 1000x1400 xc:white -pointsize 34 -fill black -annotate +80+200 "C          G" -annotate +80+250 "Folha escaneada do teste" -annotate +80+330 "F          C" -annotate +80+380 "Mais um verso do teste" "$t/escaneada.jpg" 2>/dev/null; then
  python3 -I - "$t/escaneada.jpg" "$t/escaneada.pdf" <<'FIM'
import sys
j=open(sys.argv[1],"rb").read(); c=b"q 595 0 0 842 0 0 cm /I Do Q"
o=[b"<< /Type /Catalog /Pages 2 0 R >>",b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>",b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /XObject << /I 4 0 R >> >> /Contents 5 0 R >>",b"<< /Type /XObject /Subtype /Image /Width 1000 /Height 1400 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /DCTDecode /Length %d >>\nstream\n"%len(j)+j+b"\nendstream",b"<< /Length %d >>\nstream\n"%len(c)+c+b"\nendstream"]
b=b"%PDF-1.4\n";w=[]
for i,x in enumerate(o,1): w.append(len(b)); b+=b"%d 0 obj\n"%i+x+b"\nendobj\n"
x=len(b); b+=b"xref\n0 6\n0000000000 65535 f \n"+b"".join(b"%010d 00000 n \n"%q for q in w)+b"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n"%x
open(sys.argv[2],"wb").write(b)
FIM
  avulsa "$t/escaneada.pdf" d3; vale "folha escaneada, sem o leitor, pede para baixar" '.precisaLeitor == true'
fi
parte "Cifra por foto"
foto() { cru -H "x-eu: $eu" -H "x-nome: $2" --data-binary "@$1" "$url/api/foto_envia"; }
printf 'isto não é uma foto' >"$t/nada.jpg"
pede foto_tem; vale "sem o leitor, diz que falta baixar" '. == false'
foto "$t/nada.jpg" p0; nega "sem o leitor, a foto é recusada"
if [ -n "${LEITOR_FOTO:-}" ] && command -v convert >/dev/null; then
  mkdir -p "$pasta/foto"; cp "$LEITOR_FOTO"/*.onnx "$pasta/foto/"
  pede foto_tem; vale "com o leitor no lugar, está pronto" '. == true'
  foto "$t/nada.jpg" p1; nega "o que não é foto é recusado"
  head -c 13000000 /dev/zero >"$t/enorme.jpg"; foto "$t/enorme.jpg" p2; nega "foto grande demais é recusada"
  printf 'G            D/F#\nPrimeira linha do teste\nEm7          C\nSegunda linha do teste\n\nG              D\nCanta o refrão agora\nA7M        C9\nA banda inteira vai junto\n' >"$t/folha.txt"
  convert -background white -fill black -font DejaVu-Sans-Mono -pointsize 46 label:"$(cat "$t/folha.txt")" -bordercolor white -border 120 -rotate 1.2 -quality 88 "$t/folha.jpg"
  espera=400; ini_f=$SECONDS; foto "$t/folha.jpg" p3
  vale "lê a folha, com os acordes em cima da letra certa" '(.texto | split("\n") | map(select(test("\\S")) | gsub("^ +| +$"; ""))) as $l | ($l | index("Primeira linha do teste")) as $i | $i > 0 and ($l[$i - 1] | split(" ") | map(select(. != "")) == ["G", "D/F#"]) and ($l | index("Canta o refrão agora")) != null'
  echo "        $((SECONDS - ini_f)) s"; espera=30
  pede foto_lida '{"pedido":"p3"}'; vale "quem perdeu a resposta busca depois" '.texto | contains("Primeira linha do teste")'
  pede foto_lida '{"pedido":"de outro"}'; vale "o resultado de um não vai para o outro" '. == null'
  if [ -f "$t/escaneada.pdf" ]; then avulsa "$t/escaneada.pdf" d4; vale "folha escaneada passa pelo leitor e vem com a imagem" '(.texto | contains("escaneada do teste")) and (.fotos | length) == 1'; fi
  if [ -z "$(find "$pasta" -maxdepth 1 -name 'foto-*')" ]; then bom "a foto não fica guardada"; else ruim "a foto não fica guardada"; fi
  le_cifra; vale "ler a foto não muda a cifra sozinho" --argjson m "$marcas" '.cifra.marcas == $m'
else aviso "leitura de foto não testada: diga a pasta do leitor em LEITOR_FOTO"; fi

parte "Cifra seguindo a música"
faz() { pede faz "$(corpo --arg o "$1" --argjson v "${2:-null}" '{o: $o, v: $v}')"; }
# o verso da vez é a última marca que já passou, a mesma conta da tela
da_vez() { pede estado; pos="$(q .pos)"; pos="${pos:-0}"; verso="$(jq -r --argjson p "$pos" 'map(select(.ini <= $p)) | last | .linha // -1' <<<"$marcas")"; }
faz toca; sleep 1.5; pede estado; p1="$(q .pos)"; sleep 1; da_vez
if [ "$(q .tocando)" = true ] && [ "$pos" -gt "${p1:-0}" ]; then bom "toca e anda ($p1 para $pos)"; else ruim "toca e anda" "$resp"; fi
salva; pede estado
if [ "$(q .tocando)" = true ] && [ "$(q .pos)" -ge "$pos" ]; then bom "salvar a cifra não para nem volta o som"; else ruim "salvar a cifra não para nem volta o som" "$resp"; fi
manda "" "$m/Pequena"; nega "não importa com música tocando"; echo "        \"$resp\""
certo() { [ "$pos" -ge "$de" ] && [ "$pos" -lt "$ate" ] && [[ ",$1," == *",$verso,"* ]]; }
salta() { # bloco, nome, linhas aceitas
  de="$(jq ".[$1].ini" <<<"$blocos")"; ate="$(jq ".[$1].fim" <<<"$blocos")"
  faz pula_ja "$1"; pedido="$cod $resp"
  for _ in $(seq 150); do da_vez; certo "$3" && break; sleep 0.1; done
  if certo "$3"; then bom "saltou para $2: linha $verso"; else ruim "saltou para $2" "pos $pos, bloco $de a $ate, linha $verso, esperava $3 $(q -c '{atual, fila, tocando, erro, piorUs}') pedido: $pedido"; fi
}
indice() { jq --arg n "$1" --argjson k "$2" '[to_entries[] | select(.value.nome == $n) | .key][$k]' <<<"$blocos"; }
salta "$(indice 'Verso 2' 0)" "o verso 2" "$v3,$v4"
salta "$(indice 'Refrão' 0)" "o primeiro refrão, para trás" "$r1,$r2"
salta "$(indice 'Refrão' 1)" "o segundo refrão" "$r1,$r2"
faz para; for _ in $(seq 50); do pede estado; [ "$(q .tocando)" = false ] && break; sleep 0.1; done

# ---------- pasta de cifras em PDF, inventada aqui
parte "Pasta de cifras em PDF"
python3 -I - "$t/pasta.pdf" "$t/foto.pdf" <<'FIM'
import sys
def pdf(paginas):
    o = [b"<< /Type /Catalog /Pages 2 0 R >>", None, b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>"]
    filhos = []
    for p in paginas:
        t = b"BT /F1 11 Tf 13 TL 40 800 Td " + b" ".join(b"(" + l.encode("cp1252").replace(b"\\", b"\\\\").replace(b"(", b"\\(").replace(b")", b"\\)") + b") Tj T*" for l in p) + b" ET"
        o.append(b"<< /Length %d >>\nstream\n%s\nendstream" % (len(t), t))
        o.append(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents %d 0 R >>" % len(o))
        filhos.append(b"%d 0 R" % len(o))
    o[1] = b"<< /Type /Pages /Kids [%s] /Count %d >>" % (b" ".join(filhos), len(filhos))
    b, onde = b"%PDF-1.4\n", []
    for i, x in enumerate(o, 1):
        onde.append(len(b)); b += b"%d 0 obj\n%s\nendobj\n" % (i, x)
    x = len(b)
    b += b"xref\n0 %d\n0000000000 65535 f \n" % (len(o) + 1) + b"".join(b"%010d 00000 n \n" % n for n in onde)
    return b + b"trailer << /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(o) + 1, x)
open(sys.argv[1], "wb").write(pdf([
    ["7 - AÇÃO E GRAÇA (B)", "Capotraste na 4ª casa", "", "G          D", "Vem o rio de luz", "", "Em         C9", "Lavar a rua", "", "[Refrão]", "G    D", "Canta a cidade", "!!!"],
    ["8 - MESA POSTA (C)", "", "C       G", "Mesa posta na sala", "F       C", "Casa aberta pra vir"],
    ["9- O BARCO e A VELA", "", "D       A", "Sopra o vento leve", "G       D", "Leva o barco daqui"]]))
open(sys.argv[2], "wb").write(pdf([[]]))
FIM
envia() { cru -H "x-eu: $eu" -H "x-nome: $2" -H 'Content-Type: application/pdf' --data-binary "@$1" "$url/api/cifras_envia"; }
pede cifras_info; vale "começa sem pasta" '. == null'
envia "$t/pasta.pdf" 'Pasta%20de%20teste.pdf'; vale "manda o PDF do celular" '.musicas == 3 and .nome == "Pasta de teste.pdf"'
envia "$t/cifra.txt" a.pdf; nega "recusa o que não é PDF"
envia "$t/foto.pdf" a.pdf; nega "PDF sem texto vira mensagem"; echo "        \"$resp\""
pede cifras_info; vale "um envio ruim não estraga a pasta que valia" '.musicas == 3'
if find "$pasta/cifras" -name 'chegando*' | grep -q .; then ruim "não deixa arquivo pela metade"; else bom "não deixa arquivo pela metade"; fi
acha() { pede cifras_procura "$(corpo --arg x "$1" '{texto: $x}')"; }
acha "MT_Barco e Vela - Ao Vivo bpm138"; vale "acha com nome sujo e palavra faltando" '.[0].titulo | test("BARCO")'
acha "Mesa Psta"; vale "acha com erro de digitação" '.[0].titulo | test("MESA")'
acha "Xilofone Quadrado"; vale "melhor nada que sugestão boba" '. == []'
pede cifras_procura "$(corpo --arg i "$id" '{id: $i}')"; vale "acha a cifra da música importada" '.[0].pagina == 1 and .[0].tom == "B" and .[0].capo == 4'
marca_n; mkdir "$m/Mesa Posta"; cp "$curto" "$m/Mesa Posta/Piano.wav"; manda "" "$m/Mesa Posta"; acaba
pede inicio; mesa="$(q '.biblioteca[] | select(.nome | test("Mesa")) | .id')"
vale "música nova fica com a pergunta pendente" --arg i "$mesa" 'any(.biblioteca[]; .id == $i and .cifraSugere == "pendente")'
pede estado; vale "a tela pergunta se é aquela" --arg i "$mesa" '.cifraPede.id == $i and .cifraPede.pagina == 2'
usa() { pede cifras_usa "$(corpo --arg i "$1" --argjson p "$2" --argjson v "$3" --argjson t "${4:-false}" '{id: $i, pagina: $p, versao: $v, trocar: $t}')"; }
usa "$mesa" 2 0; vale "\"É esta\" grava a cifra" '.cifra.tom == "C" and (.cifra.texto | contains("Mesa posta na sala"))'
pede estado; vale "e a pergunta some" '.cifraPede == null'
usa "$mesa" 1 1; nega "não troca cifra que existe sem perguntar"
usa "$mesa" 1 1 true; vale "capotraste da folha: grava o tom escrito" '.cifra.tom == "G" and .cifra.capo == 4'
pede cifra_desfaz "$(corpo --arg i "$mesa" '{id: $i, versao: 2}')"; vale "desfazer volta a de antes" '.cifra.texto | contains("Mesa posta na sala")'
le_cifra; ver="$(q .cifra.versao)"; tr="$(corpo --argjson a "$v1" --argjson b "$r1" '[{linha: $a, parte: "Verso 1"}, {linha: $b, parte: "Refrão"}]')"
pede cifra_salva "$(corpo --arg i "$id" --rawfile t "$t/cifra.txt" --argjson r "$tr" --argjson v "$ver" --argjson m "$marcas" '{id: $i, texto: $t, tom: "G", capo: 2, marcas: $m, trechos: $r, versao: $v}')"
vale "guarda os trechos por parte" --argjson r "$tr" '.cifra.trechos == $r'

parte "Tom"
# quem muda os acordes na tela é o tela.js; aqui, que os 13 tons chegam a todas as telas e a cifra gravada não muda
base="$(jq -c .cifra.texto <<<"$resp")"
for st in -6 -5 -4 -3 -2 -1 0 1 2 3 4 5 6; do
  espera=600; pede tom "$(corpo --arg i "$id" --argjson s "$st" '{id: $i, semis: $s}')"; espera=30
  deu || { ruim "tom $st" "$cod $resp"; continue; }
  eu=outro; pede inicio; eu=celular
  vale "tom $st nas duas telas, cifra intacta" --argjson s "$st" --argjson b "$base" '.musica.semis == $s and .musica.cifra.texto == $b'
done
espera=600; pede tom "$(corpo --arg i "$id" '{id: $i, semis: 0}')"; espera=30

# ---------- configuração num arquivo
parte "Exportar e importar a configuração"
cru "$url/historico.js"; if deu && grep -q "v:'0.1.0'" <<<"$resp"; then bom "o histórico de versões vai até a primeira"; else ruim "o histórico de versões vai até a primeira" "$cod"; fi
pede config_grava '{"caminho":"/tmp/x","ids":[]}'; nega "gravar arquivo no computador, só nele"
pede config_tira "$(corpo --arg i "$id" '{ids: [$i]}')"; vale "exporta sem o áudio" '.multitrack == 1 and (.musicas | length) == 1 and (.musicas[0].cifra.texto | length) > 0'
jq -c '.musicas[0]' <<<"$resp" >"$t/item.json"
pede config_ve "$(corpo --slurpfile x "$t/item.json" '{item: ($x[0] | .nome = "Nome que nao existe")}')"
vale "acha a música pelo som, com outro nome" --arg i "$id" '.sugerida == $i and ([.musicas[] | select(.id == $i)][0].nivel == "igual")'
vale "não confunde com a outra música" --arg i "$pequena" '[.musicas[] | select(.id == $i)][0].nivel == "outra"'
pede config_usa "$(corpo --arg i "$id" --slurpfile x "$t/item.json" '{id: $i, item: ($x[0] | .cifra.texto = "C  G\nverso do arquivo" | .cifra.marcas = [] | .cifra.trechos = []), quais: {cifra: true}}')"
vale "importa a cifra" '.quais.cifra == true and .quais.partes == false'
le_cifra; vale "a cifra do arquivo entrou" '.cifra.texto | contains("verso do arquivo")'
pede config_desfaz "$(corpo --arg i "$id" '{id: $i}')"; le_cifra; vale "desfazer traz a de antes" --argjson b "$base" '.cifra.texto == $b'
pede config_ve '{"item":{"nome":"x"}}'; nega "arquivo estragado é recusado"

# ---------- biblioteca no GitHub, com um GitHub de mentira
parte "Biblioteca de configurações"
pede nuvem; vale "começa desligada e já sabe o repositório" '.ligado == false and .temToken == false and (.repo | contains("multitrack-biblioteca"))'
pede nuvem_liga '{"ligado":true,"nome":"Teste","repo":"a/b","token":"errada"}'; nega "chave errada não liga"
if grep -q "não aceitou a chave" <<<"$resp"; then bom "e diz que o problema é a chave"; else ruim "e diz que o problema é a chave" "$resp"; fi
pede nuvem_liga '{"ligado":true,"nome":"Teste","repo":"a/b","token":"chave_boa"}'; if deu; then bom "liga com a chave certa"; else ruim "liga com a chave certa" "$cod $resp"; fi
pede nuvem; if deu && ! grep -q chave_boa <<<"$resp"; then bom "a chave não volta para as telas"; else ruim "a chave não volta para as telas" "$cod"; fi
for _ in $(seq 60); do grep -q "PUT musicas/.*--.*multitrack" "$t/gh.txt" && break; sleep 1; done
if grep -q "PUT musicas/" "$t/gh.txt"; then bom "a configuração sobe sozinha"; else ruim "a configuração sobe sozinha" "$(cat "$t/gh.txt")"; fi
pede nuvem_lista; vale "a lista traz a música, com a cifra" --arg i "$id" '[.itens[] | select(.tem.cifra and any(.aqui[]; .id == $i))] | length > 0'
sha="$(q --arg i "$id" 'first(.itens[] | select(.tem.cifra and any(.aqui[]; .id == $i))).sha')"
pede nuvem_usa "$(corpo --arg i "$pequena" --arg s "$sha" '{id: $i, sha: $s, quais: {cifra: true}}')"; nega "outra gravação dá erro"
if grep -q "impressão digital" <<<"$resp"; then bom "e o erro diz por quê"; else ruim "e o erro diz por quê" "$resp"; fi
pede nuvem_usa "$(corpo --arg i "$id" --arg s "$sha" '{id: $i, sha: $s, quais: {cifra: true}}')"; if deu; then bom "a mesma gravação entra"; else ruim "a mesma gravação entra" "$cod $resp"; fi
pede nuvem_liga '{"ligado":false,"nome":"Teste","repo":"a/b"}'; pede nuvem; vale "desliga" '.ligado == false'

# ---------- drum pad
parte "Drum pad"
for f in drumpad.js drumpad.css mesa/index.html; do cru "$url/$f"; if deu && [ -n "$resp" ]; then bom "entrega $f"; else ruim "entrega $f" "$cod"; fi; done
pede dp; vale "vem com uma bateria de 9 pads" '(.presets[0].grupos[0].pads | length) == 9 and all(.presets[0].grupos[0].pads[]; .som != "")'
pede dp_salva "$(jq -c '{v: (.presets[0].grupos[0].pads[6].modo = 1 | .presets[0].grupos += [range(20) | {nome: "Mais", pads: []}])}' <<<"$resp")"; vale "no máximo 10 grupos" '(.presets[0].grupos | length) == 10'
pede dp_bate '{"n":6,"dedo":true}'; sleep 0.5; pede estado; vale "o pad que repete fica tocando" '.batendo[0] == 64'
pede dp_cala; sleep 0.5; pede estado; vale "parar sons cala" '.batendo == [0,0,0]'
som="$(find "$musica" -maxdepth 1 -name '*.wav' | sort | head -n1)"
if [ -n "$som" ]; then
  head -c 480044 "$som" >"$t/pad.wav"
  cru -H "x-eu: $eu" -H 'x-nome: Do%20tablet.wav' -H 'x-onde: 0-1-4' --data-binary "@$t/pad.wav" "$url/api/dp_envia"; vale "recebe um áudio do tablet" '.presets[0].grupos[1].pads[4] | .nome == "Do tablet" and .som != ""'
fi
cru -H "x-eu: $eu" -H 'x-nome: x.mp3' -H 'x-onde: 0-1-5' --data-binary 'nada' "$url/api/dp_envia"; nega "arquivo que não é áudio é recusado"

# ---------- velocidade: a cifra acompanha
pede abre "$(corpo --arg i "$pequena" '{id: $i}')"; muda "$pequena" 100 '[]'
salva "" "[{\"ini\":480000,\"linha\":$v1}]" 0 "$pequena"
espera=120; pede veloc "$(corpo --arg i "$pequena" '{id: $i, bpm: 125}')"; espera=30
le_cifra "$pequena"; vale "mudar a velocidade leva as marcas junto" '.cifra.marcas[0].ini | . >= 383990 and . <= 384010'

# ---------- músicas em outro disco
parte "Músicas em outro lugar"
hd="$m/HD de teste"; mkdir -p "$hd"
soma() { (cd "$1" && find . -type f ! -name '*.novo' -exec sha256sum {} + | sort -k2); }
soma "$pasta/musicas" >"$t/antes.txt"
pede lugar; vale "diz onde estão e quanto ocupam" --arg p "$pasta" '.pasta == $p and .fora == false and .ligado and .bytes > 0'
pede inicio; quantas="$(q '.biblioteca | length')"; listas="$(q -c '[.repertorios.listas[].ids]')"
pede lugar_muda "$(corpo --arg c "$fora" '{caminho: $c}')"; nega "não muda para fora dos lugares"
espera=180; pede lugar_muda "$(corpo --arg c "$hd" '{caminho: $c}')"; espera=30
vale "leva todas as músicas" --argjson n "$quantas" '.foram == $n and .ficaram == [] and .sobrou == 0'
soma "$hd/Multitrack/musicas" >"$t/depois.txt"
if cmp -s "$t/antes.txt" "$t/depois.txt"; then bom "chegaram iguais"; else ruim "chegaram iguais" "$(diff "$t/antes.txt" "$t/depois.txt" | head -5)"; fi
if [ -z "$(ls -A "$pasta/musicas")" ]; then bom "não sobra cópia no lugar antigo"; else ruim "não sobra cópia no lugar antigo" "$(ls -A "$pasta/musicas")"; fi
pede inicio; vale "a biblioteca é a mesma" --argjson n "$quantas" '.biblioteca | length == $n'
mv "$hd/Multitrack" "$hd/desligado"
for _ in $(seq 40); do pede estado; se '.semHD == true' && break; sleep 0.2; done; vale "percebe que o HD saiu" '.semHD == true'
pede salva_repertorios '{"v":{"atual":0,"listas":[{"nome":"X","ids":[]}]}}'; nega "sem o HD, repertório vazio não é gravado"
mv "$hd/desligado" "$hd/Multitrack"
for _ in $(seq 40); do pede estado; se '.semHD == false' && break; sleep 0.2; done; vale "percebe que o HD voltou" '.semHD == false'
pede inicio; vale "repertórios e músicas inteiros" --argjson n "$quantas" --argjson l "$listas" '(.biblioteca | length) == $n and ([.repertorios.listas[].ids] == $l)'
espera=180; pede lugar_muda '{"volta":true}'; espera=30; vale "traz de volta" --argjson n "$quantas" '.foram == $n and .sobrou == 0'
soma "$pasta/musicas" >"$t/depois.txt"
if cmp -s "$t/antes.txt" "$t/depois.txt"; then bom "voltaram iguais"; else ruim "voltaram iguais" "$(diff "$t/antes.txt" "$t/depois.txt" | head -5)"; fi
rm -rf "$hd"

# ---------- o áudio fica onde está
parte "Sem cópia, e com HD externo"
prontos() { find "$pasta" -name '*.pcm' | wc -l; }
espera_ate() { local n="$1"; shift; for _ in $(seq 60); do "$@" && { bom "$n"; return; }; sleep 0.5; done; ruim "$n" "$(find "$pasta" -name '*.pcm'; q .agenda)"; }
sha256sum "$m/Pequena/Violão.wav" "$m/Ação e Graça"/* >"$t/originais.txt" 2>/dev/null
mkdir -p "$hdx/Do HD" "$hdx/Outra do HD"; cp "$curto" "$hdx/Do HD/Voz.wav"; cp "$curto" "$hdx/Outra do HD/Voz.wav"
marca_n; manda "" "$hdx/Do HD"; acaba; vale "importa do HD externo" '.importou.ok'
marca_n; manda "" "$hdx/Outra do HD"; acaba
pede inicio; um="$(q '.biblioteca[] | select(.nome == "Do HD") | .id')"; dois="$(q '.biblioteca[] | select(.nome == "Outra do HD") | .id')"
pede abre "$(corpo --arg i "$pequena" '{id: $i}')"; espera=120; pede veloc "$(corpo --arg i "$pequena" '{id: $i, bpm: 100}')"; espera=30
pede abre "$(corpo --arg i "$um" '{id: $i}')"; rm -rf "$pasta/prontas"
pede abre_ve "$(corpo --arg i "$pequena" '{id: $i}')"; vale "música do computador abre sem perguntar" '. == null'
pede abre_ve "$(corpo --arg i "$um" '{id: $i}')"; vale "música do HD: a tela pergunta" '.direto == true and .bytes > 0'
pede onde "$(corpo --arg i "$um" '{id: $i}')"; vale "diz onde está o áudio" --arg p "$hdx/Do HD" '.pastas == [$p] and .longe and .falta == null and .antiga == false'
pede abre "$(corpo --arg i "$um" '{id: $i}')"; deu && [ "$(prontos)" = 0 ] && bom "toca direto do HD, sem copiar" || ruim "toca direto do HD, sem copiar" "$cod $resp"
faz toca; sleep 1; pede estado; vale "direto do HD, anda" '.tocando == true and .pos > 0'; faz para; sleep 0.5
pede copia "$(corpo --arg i "$dois" '{id: $i}')"; deu && [ "$(prontos)" = 1 ] && bom "copia na hora" || ruim "copia na hora" "$cod $resp"
pede abre_ve "$(corpo --arg i "$dois" '{id: $i}')"; vale "copiada, abre sem perguntar" '. == null'
rm -rf "$pasta/prontas"
pede novas_ve "$(corpo --arg a "$um" --arg b "$dois" --arg c "$pequena" '{ids: [$a, $b, $c]}')"; vale "várias novas: uma pergunta só, pelas do HD" --arg a "$um" --arg b "$dois" '.ids == [$a, $b] and .bytes > 0'
pede copia "$(corpo --arg a "$um" --arg b "$dois" '{ids: [$a, $b], dia: "2999-01-30"}')"; deu && [ "$(prontos)" = 2 ] && bom "copia as duas de uma vez" || ruim "copia as duas de uma vez" "$cod $resp"
pede estado; vale "as duas ganham o check, com a data" --arg a "$um" --arg b "$dois" '.copias[$a] == "2999-01-30" and .copias[$b] == "2999-01-30"'
pede abre "$(corpo --arg i "$pequena" '{id: $i}')"
pede guarda "$(corpo --arg i "$um" '{id: $i, dia: "2999-02-01"}')"; pede estado; vale "muda a data da música" --arg a "$um" '.copias[$a] == "2999-02-01"'
sem_check() { pede estado; se --arg a "$dois" '.copias[$a] == null' && [ "$(prontos)" = 1 ]; }
pede guarda "$(corpo --arg i "$dois" '{id: $i, dia: ""}')"; espera_ate "sem data, a cópia sai e o check some" sem_check
pede guarda "$(corpo --arg i "$um" '{id: $i, dia: ""}')"; rm -rf "$pasta/prontas"
data() { pede inicio; pede salva_repertorios "$(jq -c --arg d "$1" --argjson i "$(corpo '$ARGS.positional' --args "$um" "$dois")" '{v: (.repertorios | .listas = ([.listas[] | select(.nome != "Do dia")] + [{nome: "Do dia", ids: $i, data: $d}])), base: .repertorios.versao}' <<<"$resp")"; deu || ruim "salva a data" "$cod $resp"; }
pronto_tudo() { pede estado; se --arg a "$um" --arg b "$dois" '.agenda[$a] == "pronta" and .agenda[$b] == "pronta"'; }
data 2999-01-30; espera_ate "com a data, prepara as duas sozinho" pronto_tudo
[ "$(prontos)" = 2 ] && bom "as duas estão no computador" || ruim "as duas estão no computador" "$(prontos)"
mv "$hdx/Outra do HD" "$hdx/saiu"; pede abre "$(corpo --arg i "$dois" '{id: $i}')"; if deu; then bom "sem o HD, a preparada abre"; else ruim "sem o HD, a preparada abre" "$cod $resp"; fi
pede abre "$(corpo --arg i "$pequena" '{id: $i}')"
nada() { [ "$(prontos)" = 0 ]; }
data 2020-01-30; espera_ate "o dia passou: as cópias saem" nada
pede abre "$(corpo --arg i "$dois" '{id: $i}')"; nega "sem o HD e sem cópia, explica"
marca="$hdx/saiu"; pede religa "$(corpo --arg i "$dois" --arg c "$marca" '{id: $i, caminho: $c}')"; vale "acha os áudios na pasta nova" '.bytes == 0'
pede abre "$(corpo --arg i "$dois" '{id: $i}')"; if deu; then bom "e a música volta a abrir"; else ruim "e a música volta a abrir" "$cod $resp"; fi
pede religa "$(corpo --arg i "$dois" --arg c "$fora" '{id: $i, caminho: $c}')"; nega "não procura fora dos lugares"
if sha256sum -c --quiet "$t/originais.txt" >/dev/null 2>&1; then bom "os originais continuam iguais"; else ruim "os originais continuam iguais"; fi
pede abre "$(corpo --arg i "$pequena" '{id: $i}')"

# ---------- reabrir
parte "Apagar tudo"
mkdir -p "$m/Some/Some Daqui/MultiTracks" "$m/Some/Vizinha"
cp "$curto" "$m/Some/Some Daqui/MultiTracks/Baixo.wav"; cp "$curto" "$m/Some/Some Daqui/MultiTracks/Voz.wav"; echo x >"$m/Some/Some Daqui/capa.txt"
cp "$curto" "$m/Some/Vizinha/Baixo.wav"
python3 -I - "$m/Some/No Zip.zip" "$curto" <<'FIM'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for n in ("Baixo", "Voz"): z.write(sys.argv[2], f"No Zip/{n}.wav")
FIM
pede nuvem_liga '{"ligado":true,"nome":"Teste","repo":"a/b"}'
marca_n; manda "" "$m/Some/Some Daqui" "$m/Some/No Zip.zip"; acaba
pede inicio; some="$(q '.biblioteca[] | select(.nome == "Some Daqui") | .id')"; zipada="$(q '.biblioteca[] | select(.nome == "No Zip") | .id')"
resta="$(q '.biblioteca | length - 2')"
if [ -n "$some" ] && [ -n "$zipada" ]; then bom "as duas músicas do teste entraram"; else ruim "as duas músicas do teste entraram" "$(q '[.biblioteca[].nome]')"; fi
pede cifra_salva "$(corpo --arg i "$some" '{id: $i, texto: "G D\nSome daqui", tom: "G", capo: 0, marcas: [], veloc: 1, versao: 0}')"; if deu; then bom "a cifra dela foi salva"; else ruim "a cifra dela foi salva" "$cod $resp"; fi; pede nuvem_lista
pede abre "$(corpo --arg i "$some" '{id: $i}')"
pede apaga_tudo_ve "$(corpo --arg i "$some" '{id: $i}')"; conta="$(q .conta)"
vale "mostra a pasta inteira antes" --arg p "$m/Some/Some Daqui" '(.alvos | length) == 1 and .alvos[0].onde == $p and .alvos[0].pasta and .alvos[0].arquivos == 3 and .biblioteca'
pede apaga_tudo "$(corpo --arg i "$some" --arg c "$conta" '{id: $i, conta: $c, palavra: "sim"}')"; nega "sem a palavra não apaga"
pede apaga_tudo "$(corpo --arg i "$some" '{id: $i, conta: "outra", palavra: "DELETAR"}')"; nega "com a lista velha não apaga"
if [ -f "$m/Some/Some Daqui/MultiTracks/Voz.wav" ]; then bom "recusado, o áudio continua lá"; else ruim "recusado, o áudio continua lá"; fi
pede apaga_tudo "$(corpo --arg i "$some" --arg c "$conta" '{id: $i, conta: $c, palavra: "DELETAR"}')"; if deu; then bom "apaga com a música aberta e parada"; else ruim "apaga com a música aberta e parada" "$cod $resp"; fi
if [ ! -e "$m/Some/Some Daqui" ] && [ ! -e "$pasta/musicas/$some" ] && [ ! -e "$pasta/prontas/$some" ]; then bom "não sobrou nada dela"; else ruim "não sobrou nada dela" "$(find "$m/Some" "$pasta/musicas" -maxdepth 2)"; fi
if [ -f "$m/Some/Vizinha/Baixo.wav" ] && [ -f "$m/Some/No Zip.zip" ]; then bom "a pasta do lado não foi tocada"; else ruim "a pasta do lado não foi tocada"; fi
pede nuvem_lista
if grep -q "^PUT musicas/some-daqui" "$t/gh.txt" && grep -q "^DELETE musicas/some-daqui" "$t/gh.txt"; then bom "sai também da biblioteca do GitHub"; else ruim "sai também da biblioteca do GitHub" "$(cat "$t/gh.txt")"; fi
pede apaga_tudo_ve "$(corpo --arg i "$zipada" '{id: $i}')"; conta="$(q .conta)"
vale "num zip, mostra só o zip" --arg p "$m/Some/No Zip.zip" '(.alvos | length) == 1 and .alvos[0].onde == $p and .alvos[0].pasta == false'
pede apaga_tudo "$(corpo --arg i "$zipada" --arg c "$conta" '{id: $i, conta: $c, palavra: "DELETAR"}')"
if [ ! -e "$m/Some/No Zip.zip" ] && [ -f "$m/Some/Vizinha/Baixo.wav" ]; then bom "apaga o zip e mais nada"; else ruim "apaga o zip e mais nada" "$cod $resp"; fi
pede inicio; vale "as outras músicas continuam" --argjson n "$resta" '.biblioteca | length == $n'
pede nuvem_liga '{"ligado":false,"nome":"Teste","repo":"a/b"}'

parte "Desligar o computador"
touch "$t/nao-desliga"; rm -f "$t/desligou"
pede desliga; nega "se o Linux não deixa, a tela fica sabendo"
if [ "$(wc -l <"$t/desligou")" = 3 ]; then bom "tentou os três jeitos"; else ruim "tentou os três jeitos" "$(cat "$t/desligou")"; fi
rm -f "$t/nao-desliga" "$t/desligou"
pede desliga; if deu && [ "$(cat "$t/desligou")" = "systemctl --no-ask-password poweroff" ]; then bom "manda o Linux desligar"; else ruim "manda o Linux desligar" "$cod $resp $(cat "$t/desligou" 2>&1)"; fi

parte "Fechar e abrir de novo"
fecha
f="$pasta/musicas/$pequena/musica.json"
jq -c 'del(.cifra)' "$f" >"$t/velha.json" && cp "$t/velha.json" "$f" # ficha de antes da 0.9
echo '{"ligada":false}' >"$pasta/rede.json"
corpo --arg c "$m" '{padrao: $c}' >"$pasta/explorador.json"
f="$pasta/repertorios.json"; jq -c '.atual = 1' "$f" >"$t/reps.json" && cp "$t/reps.json" "$f" # o que tem música
if abre_programa; then
  bom "abre de novo com o painel no ar"
  pede inicio; vale "quem desligou o início automático não é religado" '.iniciaJunto == false'
  for _ in $(seq 100); do se '.musica.id != null' && break; sleep 0.2; pede inicio; done
  vale "abre com uma música pronta" '.musica.id | type == "string"'
  pede estado; vale "e parada" '.tocando == false'
  pede cifras_info; vale "a pasta de cifras continua lá" '.musicas == 3'
  pede pastas; vale "começa na pasta padrão" --arg p "$m" '.caminho == $p and .padrao == true'
  lista /; vale "\"/\" continua nos lugares" '.caminho == "" and .itens[0].tipo == "lugar"'
  le_cifra; vale "a cifra continua lá" --argjson m "$marcas" '.cifra.marcas == $m and .cifra.capo == 2'
  pede abre "$(corpo --arg i "$pequena" '{id: $i}')"; vale "ficha antiga abre igual" '.faixas | length == 1'
  le_cifra "$pequena"; vale "ficha antiga vem sem cifra" '.cifraLinhas == []'
else ruim "abre de novo com o painel no ar" "$(tail -n 5 "$t/saida")"; fi
pede reinicia
if deu; then
  r=""; for _ in $(seq 100); do kill -0 "$app" 2>/dev/null || { wait "$app"; r=$?; app=""; break; }; sleep 0.1; done
  if [ "$r" = 75 ]; then bom "reiniciar pela web sai com 75"; else ruim "reiniciar pela web sai com 75" "saiu com ${r:-nada em 10 s}"; fi
else ruim "reiniciar pela web" "$cod $resp"; fi
fecha
# sem MULTITRACK_PASTA e sem pasta Documentos: tem de criar a dela em vez de cair. O D-Bus próprio não acorda o programa da pessoa.
if command -v dbus-daemon >/dev/null; then
  mkdir -p "$t/nova" "$t/run"; chmod 700 "$t/run"
  barramento="$(dbus-daemon --session --fork --print-address=1 --print-pid=1 --address="unix:path=$t/run/bus")"
  ( cd "$t" && exec env -u WAYLAND_DISPLAY -u MULTITRACK_PASTA HOME="$t/nova" XDG_CONFIG_HOME="$t/nova/.config" XDG_DATA_HOME="$t/nova/.local/share" XDG_CACHE_HOME="$t/nova/.cache" \
    XDG_RUNTIME_DIR="$t/run" DBUS_SESSION_BUS_ADDRESS="unix:path=$t/run/bus" GDK_BACKEND=x11 NO_AT_BRIDGE=1 MULTITRACK_MUDO=1 "$prog" ) >>"$t/saida" 2>&1 &
  app=$!; sleep 5
  if kill -0 "$app" 2>/dev/null && [ -d "$t/nova/Documentos/Multitrack/musicas" ]; then bom "abre sem a pasta Documentos definida"
  else ruim "abre sem a pasta Documentos definida" "$(tail -n 5 "$t/saida")"; fi
  fecha; kill "$(tail -n1 <<<"$barramento")"
fi
# ---------- o laço que abre de novo, com um programa de mentira
parte "Abrir de novo sozinho"
sed "s#/usr/lib/multitrack/multitrack#$t/falso#g; s#^acordado=.*#acordado=false#; s#/usr/bin/multitrack#$t/laco#g" "$aqui/laco.sh" >"$t/laco"
printf '#!/bin/sh\necho x >>"%s/vezes"\ncase $(wc -l <"%s/vezes") in 1) exit 75 ;; 2) exit 3 ;; 3) kill -9 $$ ;; esac\nexit 0\n' "$t" "$t" >"$t/falso"; chmod +x "$t/falso" "$t/laco"
timeout 60 "$t/laco"; r=$?
if [ $r = 0 ] && [ "$(wc -l <"$t/vezes")" = 4 ]; then bom "reabre no 75 e na queda, e encerra no 0"; else ruim "reabre no 75 e na queda, e encerra no 0" "saiu com $r depois de $(wc -l <"$t/vezes")"; fi
if grep -q panicked "$t/saida"; then ruim "sem pane no programa" "$(grep -A1 panicked "$t/saida")"; else bom "sem pane no programa"; fi

echo; echo "$bons certos, $ruins com problema"
[ "$ruins" = 0 ]
