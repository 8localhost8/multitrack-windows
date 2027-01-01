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
| 🗣️ **Voz guia em português** | Fala a parte um compasso antes e conta a entrada. A guia da multitrack veio em outra língua? Abra o lápis da música, aba **Guias**, e toque em **Usar a guia do app**: ela ganha um volume só dela |
| ⏭️ **Salto no tempo certo** | Um clique na parte: ela entra quando a atual acabar. Dois cliques: no próximo compasso. Sempre com um fade leve |
| 🪄 **Partes, tom e capa automáticos** | Lê o projeto do Ableton que vem na multitrack ou ouve as faixas e a guia |
| ✂️ **Mover e cortar faixas** | Escolhe quando cada faixa entra e termina, sem apagar o áudio |
| 🎼 **Tom e velocidade** | Muda um sem mexer no outro |
| 🥁 **Click** | Usa o da música ou faz o próprio, separado da banda nos fones. Toque no BPM para o click bater no dobro, na metade, 1 a cada 3 ou 1 a cada 4 tempos, sem mudar a música |
| 👆 **Tap tempo e compasso** | No lápis da música, aba **6. Tempo**, a música toca e você bate no tempo que quer. O app cruza as batidas com o som e encaixa o andamento. Ali também dá para trocar o compasso, como 12/8 para 4/4, sem mexer nas partes |
| 📋 **Repertórios** | Uma lista para cada culto, com capa do álbum |
| 🔀 **Troca com fade** | Dois cliques em outra música: a atual some e a nova começa |
| 📱 **Controle pelo celular** | Pelo navegador, na mesma rede: aponte a câmera para o QR e pronto |
| 📁 **Músicas pelo celular** | Navega nas pastas e pendrives do computador, escolhe as músicas e já põe no repertório |
| 🎸 **Cifra** | Mostra a folha inteira e destaca a linha que está sendo cantada, até quando a música salta. Você marca uma vez, cantando junto, e diz que parte é cada uma. Mudou o tom, mudam os acordes. Se não quiser, ligue **Não mexer nos acordes** em **Mudar**, só na cifra que precisar. Com **Tom de acordo com a cifra** ligado em Ajustes, a música é que vai para o tom da cifra. Procura a cifra na sua pasta em PDF e pergunta se é aquela |
| 🎹 **Várias cifras e foto** | Uma música pode ter a cifra do violão, da guitarra, do teclado e outras, cada uma com o seu texto, tom e marcação. Cada aparelho abre na do instrumento dele. O app também lê uma cifra em PDF ou a foto de uma cifra impressa e mostra ao lado do texto, para você conferir. |
| 🗑️ **Apagar tudo** | No lápis da música, **Apagar música**, o botão vermelho apaga também os áudios originais e as cópias, sem volta. Antes, o app mostra o que vai sumir e pede para escrever DELETAR |
| 🎨 **Temas** | Normal ou **Multitrack UI**, com cara de mesa de som. Em **Ajustes, Tela**. Cada aparelho guarda o seu. |
| 📤 **Exportar e importar configuração** | Guarda partes, guias e cifra num arquivo pequeno, sem o áudio, para não refazer tudo em outro computador. O app reconhece pelo som de qual música é o arquivo, mesmo com outro nome. Fica no lápis da música e em **Ajustes** |
| ☁️ **Biblioteca de configurações** | Toda mudança nas partes, guias e cifras sobe sozinha para um repositório **privado** no GitHub. Os outros computadores abrem a biblioteca e adicionam com um toque. Se for de outra gravação, o app não deixa. Em **Ajustes, Biblioteca de configurações**. |
| 🥁 **Drum pad** | Presets com até 10 grupos de 9 pads: 6 grandes e 3 finos em cima. Cada pad com o seu áudio, nome, cor, volume e jeito de tocar. No tablet, no celular e no computador (teclas 1 a 9). |
| 🔄 **Atualização com aviso** | Quando sai versão nova, ele pergunta se quer atualizar. Um toque em **Atualizar**, até pelo celular, e ele fecha, instala e abre de novo sozinho |
| 📺 **Holyrics** | A letra acompanha a música, o título aparece com dois cliques na música e a tela fica sem letra nos trechos que você marcar (letra testada com o Holyrics 2.28.1) |

## Instalar no Windows

1. Baixe o **[Instalar-Multitrack.exe](https://github.com/8localhost8/multitrack-windows/releases/latest/download/Instalar-Multitrack.exe)** e abra.
2. Clique em **Instalar**. Ele baixa a versão mais nova daqui, confere os arquivos e instala o WebView2 da Microsoft se faltar.
3. Abra pelo menu Iniciar ou pela área de trabalho.

Não pede senha de administrador. Quando sair uma versão nova, o programa avisa: toque em **Atualizar** e ele fecha, atualiza e abre de novo. Se a versão nova não abrir direito, ele volta sozinho para a de antes. Quem está na 1.0.5 ou antes abre o instalador mais uma vez. Para remover apenas o aplicativo, use **Configurações > Aplicativos** ou baixe e abra o **[Desinstalar-Multitrack.exe](https://github.com/8localhost8/multitrack-windows/releases/latest/download/Desinstalar-Multitrack.exe)**: suas músicas em `Documentos\Multitrack` ficam intactas.

> [!NOTE]
> O programa ainda não tem assinatura digital, então o Windows pode avisar. Em "Mais informações" aparece "Executar assim mesmo". Os códigos de conferência estão em `SHA256SUMS.txt`, em cada versão.

## Instalar no Linux

Para Xubuntu, Ubuntu e parecidos, 22.04 ou mais novo, de 64 bits.

1. Baixe o **[Instalar-Multitrack-Linux.tar.gz](https://github.com/8localhost8/multitrack-windows/releases/latest/download/Instalar-Multitrack-Linux.tar.gz)**, clique com o botão direito e escolha **Extrair aqui**.
2. Dê dois cliques em **Instalar Multitrack** e digite a senha do Linux. Ele baixa a versão mais nova daqui e confere o arquivo.
3. Abra pelo menu, em **Multimídia**.

Quando sair uma versão nova, o programa avisa: toque em **Atualizar** e ele atualiza e abre de novo, sem pedir senha. O painel some por alguns minutos e volta sozinho. Se a versão nova não abrir direito, ele volta sozinho para a de antes. Quem está na 0.9.0 ou antes faz a primeira vez pelo **Atualizar Multitrack**, no mesmo menu, com o programa fechado.

O Multitrack passa a abrir junto com o Linux. Para desligar, use **Ajustes**. Para remover só o aplicativo: `sudo apt remove multitrack`.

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

1. No computador, abra **Ajustes**: o endereço e o QR estão lá. O controle pela rede fica sempre ligado.
2. Com o celular no mesmo Wi-Fi, aponte a câmera para o QR ou digite o endereço.
3. Em **+ Música**, escolha as pastas e o repertório. O computador importa sozinho, mesmo se a tela do celular apagar.

O endereço costuma terminar em `:7373`. Se essa porta estiver ocupada, o programa usa a próxima livre, até 7382. Se o celular não abrir a página no Linux, o firewall pode estar ligado: rode `sudo ufw allow Multitrack` uma vez. Rede de visitantes costuma separar os aparelhos: use a mesma rede do computador.

Para a cifra, abra a aba **Cifra** e escolha o PDF da sua pasta de louvor, uma vez só. Toque na cifra da música e depois em **Fazer a cifra seguir a música**: diga em que parte começa a cantar, cante junto e aperte a **seta para a direita** a cada linha. Quando uma parte acaba, a música para e o programa pergunta que parte começa: toque no nome dela, ou em **↩** se ela repete. É uma vez só; depois ela anda sozinha. PDF feito só de fotos não serve: ele precisa ter texto.

## Biblioteca entre computadores

Serve para montar as cifras em um computador e usar em outro. O áudio nunca sobe: só partes, guias, cifra e slides.

1. No GitHub, crie um repositório **privado** só para isso. O app recusa repositório público, porque cifras e letras têm dono.
2. Crie uma chave em `github.com/settings/personal-access-tokens/new`, só para esse repositório, com **Contents: Read and write**.
3. Em cada computador: **Ajustes, Biblioteca de configurações, Ligar a biblioteca**. Dê um nome ao computador e cole a chave.

Daí em diante, o que mudar sobe sozinho uns segundos depois, com a música parada. Sem internet, sobe quando ela voltar. Cada computador grava só os arquivos dele, então um nunca apaga o trabalho do outro. Para trazer, abra a biblioteca e toque em **Adicionar**.

## Drum pad

O som sai do computador do Multitrack. Pela rede, o toque leva um tempinho a mais para chegar: use o tablet no Wi-Fi de 5 GHz, perto do roteador. Os áudios dos pads são copiados para o programa, com até 60 segundos cada.

## Músicas em um HD externo

O Multitrack não copia as músicas. Ele guarda só o lugar de cada arquivo e toca direto de lá, no computador ou no HD externo. Por isso, **não apague nem mude de lugar a pasta de uma música**. Se mudar, abra o lápis da música e use **Procurar os áudios**.

Para o HD externo não atrapalhar na hora de tocar:

- **Ao adicionar músicas do HD:** o programa pergunta uma vez, para todas, se copia para o computador e até que dia. O check verde ao lado do nome mostra quais estão copiadas. A data muda no lápis da música.
- **Planeje pelo dia:** no lápis do repertório, preencha **Dia do evento**. O programa copia para o computador as músicas que estão no HD e apaga as cópias no dia seguinte.
- **Música de última hora:** ao abrir uma música do HD que não está preparada, o programa pergunta se copia na hora ou toca direto do HD. Tocando direto, não tire o HD: o programa pode fechar.

MP3, M4A, zip e música com o tom ou a velocidade mudados também precisam de um áudio pronto. Ele é feito quando a música abre, ou antes, se o repertório tiver data, e some depois.

Músicas de versões antigas ainda têm uma cópia dentro do programa. Em **Ajustes, Espaço no computador**, ele procura os originais, compara o som inteiro e só então apaga a cópia.

## Notebook escondido

Dá para deixar um notebook com Xubuntu guardado, ligado na mesa de som, e usar tudo pelo celular. Prepare uma vez, ainda com ele à mão:

1. **Entrar sem senha.** Abra o Terminal e cole a linha abaixo. Ela faz o Linux entrar sozinho no seu usuário quando liga.

   ```bash
   sudo mkdir -p /etc/lightdm/lightdm.conf.d && printf '[LightDM]\nlogind-check-graphical=true\n[Seat:*]\nautologin-user=%s\n' "$USER" | sudo tee /etc/lightdm/lightdm.conf.d/50-entrar-sozinho.conf
   ```

2. **Wi-Fi para todos.** Em **Conexões de rede**, abra o seu Wi-Fi. Na aba **Geral**, marque **Todos os usuários podem conectar a esta rede** e **Conectar automaticamente**. Na aba da segurança, clique no ícone dentro da senha e escolha **Armazenar a senha para todos os usuários**. Assim ele conecta sozinho, sem pedir nada na tela. Se puder, use cabo.
3. **Endereço fixo.** No roteador, reserve o IP do notebook (procure por "reserva de DHCP"). Guarde o endereço nos favoritos do celular. O endereço com o nome do computador, que termina em `.local`, também funciona em muitos aparelhos, mas não em todos.
4. **Tampa.** Em **Gerenciador de Energia**, escolha **Desligar a tela** para quando a tampa for fechada, na bateria e na tomada. Com o Multitrack aberto, o notebook não dorme.
5. **Firewall.** Se você usa o `ufw`, rode `sudo ufw allow Multitrack`.
6. **Som.** Deixe o volume do Linux no máximo e sem mudo, com o cabo da mesa ligado. Escolha a saída em **Saídas** e use **Tocar som de teste**.
7. **Tomada.** Deixe o carregador ligado. Se a bateria acabar, só o botão de ligar traz o notebook de volta. Alguns têm, na BIOS, a opção de ligar sozinho quando a energia volta.

**Teste antes de esconder**, usando só o celular:

- Desligue e ligue o notebook, umas cinco vezes. O painel abre sem ninguém tocar nele?
- Feche a tampa e espere 20 minutos. O painel responde e a música toca?
- Tire o carregador por um minuto e ponha de volta. Continua tudo certo?
- Desligue e ligue o roteador. O endereço é o mesmo?
- Em **Ajustes**, use **Reiniciar**. O programa volta sozinho?
- Em **Ajustes, Programa**, use **Desligar o computador**. Ele desliga sem pedir senha? Para ligar de novo, só no botão dele.
- Quando sair uma versão nova, faça a primeira atualização sem senha com o notebook ainda à mão.

> [!CAUTION]
> Entrar sem senha deixa o notebook aberto para quem mexer nele. Guarde em lugar fechado e não deixe nada pessoal nele.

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

As músicas ficam em `Documentos\Multitrack` ou no HD que você escolher. Ao abrir, o programa só pergunta ao GitHub se há versão nova. Nada seu sai do computador, a não ser que você ligue a biblioteca: aí partes, guias, cifras e slides vão para o seu repositório privado, nunca o áudio. A chave fica guardada só no computador. O controle pelo celular fica sempre ligado e só atende a rede local.

> [!IMPORTANT]
> Quem estiver no mesmo Wi-Fi pode comandar o programa, mudar os ajustes, apagar músicas (até os áudios originais), desligar o notebook Linux e ver os nomes das pastas, dos áudios e dos zips do computador. Não pede senha: use em uma rede fechada, nunca no Wi-Fi aberto ao público.

## Créditos

Tom e velocidade: [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch) (MIT). Janela: [Tauri](https://tauri.app). Voz da guia (opcional, baixada só se você pedir): [Vosk](https://alphacephei.com/vosk/) (Apache 2.0). Leitura de cifra por foto (opcional, baixada só se você pedir): [PP-OCR](https://github.com/PaddlePaddle/PaddleOCR) (Apache 2.0), com o [RTen](https://github.com/robertknight/rten) (MIT e Apache 2.0). Este projeto não tem ligação com Ableton, Holyrics nem com lojas de multitracks. Use músicas que você tem direito de tocar.
