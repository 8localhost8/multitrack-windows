# Multitrack

<p align="center">
  <a href="https://github.com/8localhost8/multitrack-windows/releases/latest"><img src="https://img.shields.io/github/v/release/8localhost8/multitrack-windows?label=vers%C3%A3o&color=1fe5a6&style=flat-square&cacheSeconds=3600" alt="Versão"></a>
  <img src="https://img.shields.io/badge/Windows-10%20e%2011-12bcd8?style=flat-square" alt="Windows 10 e 11">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%20e%20Xubuntu%2022.04%2B-12bcd8?style=flat-square" alt="Ubuntu e Xubuntu 22.04 ou mais novo">
  <img src="https://img.shields.io/badge/feito%20com-Rust%20e%20Tauri-f5265f?style=flat-square" alt="Feito com Rust e Tauri">
  <img src="https://img.shields.io/badge/situa%C3%A7%C3%A3o-em%20teste-f5c518?style=flat-square" alt="Em teste">
</p>

<p align="center"><b><a href="https://github.com/8localhost8/multitrack-windows/releases/latest/download/Instalar-Multitrack.exe">⬇️ Baixar para Windows</a> · <a href="https://github.com/8localhost8/multitrack-windows/releases/latest/download/Instalar-Multitrack-Linux.tar.gz">⬇️ Baixar para Linux</a></b></p>

Tocador de multitracks para igrejas e bandas. Arraste a pasta da música, confira as partes e toque. Uma voz em português avisa o que vem: *"Refrão... três, quatro"*.

## O que ele faz

| | |
|---|---|
| 🎚️ **Mixer simples** | Volume, ganho de até 10 dB, mudo, solo e lado (esquerda ou direita) em cada faixa |
| 🗣️ **Voz guia em português** | Fala a parte um compasso antes e conta a entrada |
| ⏭️ **Salto no tempo certo** | Um clique na parte: ela entra quando a atual acabar. Dois cliques: no próximo compasso. Sempre com um fade leve |
| 🪄 **Partes, tom e capa automáticos** | Lê o projeto do Ableton que vem na multitrack ou ouve as faixas e a guia |
| ✂️ **Mover e cortar faixas** | Escolhe quando cada faixa entra e termina, sem apagar o áudio |
| 🎼 **Tom e velocidade** | Muda um sem mexer no outro |
| 🥁 **Click** | Usa o da música ou faz o próprio, separado da banda nos fones |
| 📋 **Repertórios** | Uma lista para cada culto, com capa do álbum |
| 🔀 **Troca com fade** | Dois cliques em outra música: a atual some e a nova começa |
| 📱 **Controle pelo celular** | Pelo navegador, na mesma rede: aponte a câmera para o QR e pronto |
| 📁 **Músicas pelo celular** | Navega nas pastas e pendrives do computador, escolhe as músicas e já põe no repertório |
| 🎸 **Cifra** | Letra com os acordes em cima, seguindo a música até quando ela salta de parte. Mostra o tom e o capotraste |
| 📺 **Holyrics** | A letra acompanha a música, o título aparece com dois cliques na música e a tela fica sem letra nos trechos que você marcar (letra testada com o Holyrics 2.28.1) |

## Instalar no Windows

1. Baixe o **[Instalar-Multitrack.exe](https://github.com/8localhost8/multitrack-windows/releases/latest/download/Instalar-Multitrack.exe)** e abra.
2. Clique em **Instalar**. Ele baixa a versão mais nova daqui, confere os arquivos e instala o WebView2 da Microsoft se faltar.
3. Abra pelo menu Iniciar ou pela área de trabalho.

Não pede senha de administrador. Para atualizar, abra o instalador de novo. Para remover apenas o aplicativo, use **Configurações > Aplicativos** ou baixe e abra o **[Desinstalar-Multitrack.exe](https://github.com/8localhost8/multitrack-windows/releases/latest/download/Desinstalar-Multitrack.exe)**: suas músicas em `Documentos\Multitrack` ficam intactas.

> [!NOTE]
> O programa ainda não tem assinatura digital, então o Windows pode avisar. Em "Mais informações" aparece "Executar assim mesmo". Os códigos de conferência estão em `SHA256SUMS.txt`, em cada versão.

## Instalar no Linux

Para Xubuntu, Ubuntu e parecidos, 22.04 ou mais novo, de 64 bits.

1. Baixe o **[Instalar-Multitrack-Linux.tar.gz](https://github.com/8localhost8/multitrack-windows/releases/latest/download/Instalar-Multitrack-Linux.tar.gz)**, clique com o botão direito e escolha **Extrair aqui**.
2. Dê dois cliques em **Instalar Multitrack** e digite a senha do Linux. Ele baixa a versão mais nova daqui e confere o arquivo.
3. Abra pelo menu, em **Multimídia**.

Para atualizar, feche o programa e use **Atualizar Multitrack**, no mesmo menu. Para remover só o aplicativo: `sudo apt remove multitrack`.

## Primeiros passos

1. Em **Saídas**, escolha onde o som vai sair.
2. Arraste a pasta da música para a janela (WAV, MP3, M4A, FLAC, OGG ou AIFF). Se for um zip, extraia antes.
3. Ligue o **Click** e confira se o BPM bate.
4. Aperte play e toque em uma parte para saltar.

| Tecla | Faz |
|---|---|
| `Espaço` | Tocar e pausar |
| `1` a `9` | Saltar para a parte |
| `R` · `F` · `C` | Repetir · Fade · Click |

## Usar pelo celular

1. No computador, abra **Ajustes** e ligue o controle pela rede.
2. Com o celular no mesmo Wi-Fi, aponte a câmera para o QR ou digite o endereço que aparece.
3. Em **+ Música**, escolha as pastas e o repertório. O computador importa sozinho, mesmo se a tela do celular apagar.

O programa usa a primeira porta livre entre 7373 e 7382. Se o celular não abrir a página no Linux, o firewall pode estar ligado: rode `sudo ufw allow Multitrack` uma vez. Rede de visitantes costuma separar os aparelhos: use a mesma rede do computador.

Para a cifra, cole o texto ou abra um arquivo `.txt` ou `.cho`. O programa encaixa os versos nas partes; confira tocando.

> [!WARNING]
> Versão de teste. Faça um ensaio inteiro antes de usar em culto ou show.

## Ainda não faz

Pedal, ASIO e click próprio seguindo música com andamento que varia.

<details>
<summary><b>Compilar do código</b></summary>

Precisa do [Rust](https://rustup.rs) e do [llvm-mingw](https://github.com/mstorsjo/llvm-mingw/releases) no `PATH`.

```powershell
powershell -ExecutionPolicy Bypass -File compilar.ps1
```

O programa e o instalador saem na pasta `lancamento`. No Linux, use `bash linux/empacotar.sh`: tudo sai em `lancamento-linux`.

| Pasta | O que tem |
|---|---|
| `app/src` | Motor de som, importação, rede e Holyrics (Rust) |
| `app/ui` | Tela (HTML, CSS e JavaScript) |
| `app/vozes` | Voz guia |
| `instalador` | Instalador (Rust) |

</details>

## Privacidade

As músicas ficam em `Documentos\Multitrack`, só no seu computador. O programa não envia nada para fora. O controle pelo celular começa desligado e só atende a rede local.

> [!IMPORTANT]
> Com o controle ligado, quem estiver no mesmo Wi-Fi pode comandar o programa e ver os nomes das pastas, dos áudios e dos zips do computador. Não pede senha: use em uma rede fechada, nunca no Wi-Fi aberto ao público.

## Créditos

Tom e velocidade: [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch) (MIT). Janela: [Tauri](https://tauri.app). Voz da guia (opcional, baixada só se você pedir): [Vosk](https://alphacephei.com/vosk/) (Apache 2.0). Este projeto não tem ligação com Ableton, Holyrics nem com lojas de multitracks. Use músicas que você tem direito de tocar.
