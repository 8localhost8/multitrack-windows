#!/usr/bin/env bash
# Teste de ponta a ponta no Linux: abre o programa numa tela de mentira, com pasta própria e mudo,
# e usa pela rede como um celular usaria. Não toca nas músicas nem nas pastas da pessoa.
#   bash linux/testar.sh CAMINHO_DO_PROGRAMA PASTA_COM_AS_FAIXAS_DE_UMA_MÚSICA
# Precisa de: xvfb curl jq iproute2 python3 (e dbus, se tiver). Com MANTEM=1 deixa a pasta do teste para olhar depois.
set -u
export LC_ALL=C.UTF-8
prog="$(realpath "${1:?diga o caminho do programa}")"
musica="$(realpath "${2:?diga a pasta com as faixas de uma música}")"
for c in Xvfb curl jq ss python3; do command -v "$c" >/dev/null || { echo "Falta o $c"; exit 2; }; done

t="$(realpath "$(mktemp -d)")"
casa="$t/casa"; fora="$t/fora"; pasta="$casa/Documentos/Multitrack"; m="$casa/Músicas"
app=""; tela=""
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
  chmod -R u+rwX "$t" 2>/dev/null
  if [ -n "${MANTEM:-}" ]; then echo "Pasta do teste: $t"; else rm -rf "$t"; fi
}
trap limpa EXIT
trap 'exit 130' INT TERM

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

abre_programa() { # espera a porta por até tantos segundos; sem porta, devolve erro
  ( cd "$t" && exec env -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
    HOME="$casa" XDG_CONFIG_HOME="$casa/.config" XDG_DATA_HOME="$casa/.local/share" XDG_CACHE_HOME="$casa/.cache" \
    GDK_BACKEND=x11 NO_AT_BRIDGE=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 \
    https_proxy=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 \
    MULTITRACK_PASTA="$pasta" MULTITRACK_MUDO=1 "$prog" ) >>"$t/saida" 2>&1 &
  app=$!; porta=""
  local ate=$((SECONDS + ${1:-30}))
  while [ "$SECONDS" -lt "$ate" ] && kill -0 "$app" 2>/dev/null; do
    porta="$(ss -Hltnp 2>/dev/null | grep "pid=$app," | grep -o '127\.0\.0\.1:73[78][0-9]' | head -n1 | cut -d: -f2)"
    [ -n "$porta" ] && break
    sleep 0.2
  done
  url="http://127.0.0.1:$porta"
  [ -n "$porta" ]
}

# ---------- pastas de mentira, com nomes de um Linux em português
mkdir -p "$casa"/{.config,.ssh,Documentos,Downloads} "$m"/{"Ação e Graça",.escondida,"Faixa 10","Faixa 2",Muitas,Pequena,Trancada,Onze,Oito} "$fora/segredo" "$pasta"
cat >"$casa/.config/user-dirs.dirs" <<'FIM'
XDG_DOWNLOAD_DIR="$HOME/Downloads"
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
echo '{"ligada":true,"pin":"123456"}' >"$pasta/rede.json" # como a 0.8 deixou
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
n="abre e serve a rede com o rede.json antigo, que ainda tem PIN"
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
for h in "127.0.0.1:$porta" "localhost:$porta" "192.168.0.10:$porta" "[::1]:$porta"; do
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
for c in fecha rede holy pacote apaga fala completa capas poe_capa soma pasta_padrao inventado; do
  pede "$c"; if [ "$c" = inventado ] && ! deu; then bom "comando que não existe é recusado"; else nega "só no computador: $c"; fi
done
kill -0 "$app" 2>/dev/null || { ruim "o programa continua aberto"; exit 1; }
pede salva_ajustes '{"v":{"aparelho":"Outro","saida":0,"fadeS":3}}'; pede inicio
vale "ajustes pela rede não trocam a saída de som" '.ajustes.aparelho == "Mesa" and .ajustes.saida == 2 and .ajustes.fadeS == 3'

# ---------- explorador
parte "Explorador"
lista() { pede pastas "$(corpo --arg c "$1" '{caminho: $c}')"; }
pede pastas; vale "sem pasta padrão, começa nos lugares" '.caminho == "" and .acima == null and (.itens | length > 0) and all(.itens[]; .tipo == "lugar")'
lista /; vale "\"/\" mostra os lugares" '.caminho == "" and .acima == null and all(.itens[]; .tipo == "lugar")'
for p in "$casa" "$casa/Documentos" "$casa/Downloads" "$m"; do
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

# ---------- velocidade: a cifra acompanha
pede abre "$(corpo --arg i "$pequena" '{id: $i}')"; muda "$pequena" 100 '[]'
salva "" "[{\"ini\":480000,\"linha\":$v1}]" 0 "$pequena"
espera=120; pede veloc "$(corpo --arg i "$pequena" '{id: $i, bpm: 125}')"; espera=30
le_cifra "$pequena"; vale "mudar a velocidade leva as marcas junto" '.cifra.marcas[0].ini | . >= 383990 and . <= 384010'

# ---------- reabrir
parte "Fechar e abrir de novo"
fecha
f="$pasta/musicas/$pequena/musica.json"
jq -c 'del(.cifra)' "$f" >"$t/velha.json" && cp "$t/velha.json" "$f" # ficha de antes da 0.9
echo '{"ligada":true}' >"$pasta/rede.json"
corpo --arg c "$m" '{padrao: $c}' >"$pasta/explorador.json"
if abre_programa; then
  bom "abre com o rede.json sem PIN"
  pede pastas; vale "começa na pasta padrão" --arg p "$m" '.caminho == $p and .padrao == true'
  lista /; vale "\"/\" continua nos lugares" '.caminho == "" and .itens[0].tipo == "lugar"'
  le_cifra; vale "a cifra continua lá" --argjson m "$marcas" '.cifra.marcas == $m and .cifra.capo == 2'
  pede abre "$(corpo --arg i "$pequena" '{id: $i}')"; vale "ficha antiga abre igual" '.faixas | length == 1'
  le_cifra "$pequena"; vale "ficha antiga vem sem cifra" '.cifraLinhas == []'
else ruim "abre com o rede.json sem PIN" "$(tail -n 5 "$t/saida")"; fi
fecha
echo '{"ligada":false}' >"$pasta/rede.json"
if abre_programa 6; then ruim "desligada, não abre porta nenhuma" "porta $porta"
elif kill -0 "$app" 2>/dev/null; then bom "desligada, não abre porta nenhuma"
else ruim "abre com a rede desligada" "$(tail -n 5 "$t/saida")"; fi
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
if grep -q panicked "$t/saida"; then ruim "sem pane no programa" "$(grep -A1 panicked "$t/saida")"; else bom "sem pane no programa"; fi

echo; echo "$bons certos, $ruins com problema"
[ "$ruins" = 0 ]
