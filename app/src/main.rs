#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analise;
mod biblioteca;
mod cifra;
mod compacto;
mod config;
mod drumpad;
mod escuta;
mod explorador;
mod fala;
mod folha;
mod fonte;
mod foto;
mod holy;
mod lugar;
mod motor;
mod nuvem;
mod pasta;
mod projeto;
mod rede;
mod sistema;
mod sumico;
#[cfg(windows)]
mod troca;
mod som;
mod tap;
mod tom;
mod vozes;

use biblioteca::{acha_tempo, grava, Biblioteca, Corte, Ficha, Guia, Letra, Parte, R};
use motor::{gera_pad, Cmd, Faixa, Motor, Painel, CLICK, GUIA, PAD};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

struct App {
    bib: Biblioteca,
    painel: Arc<Painel>,
    tx: Mutex<rtrb::Producer<Cmd>>,
    ctl: Arc<som::Controle>,
    /// vozes gravadas que vêm no programa
    minhas: Vec<(String, Vec<f32>)>,
    vozes: Mutex<Arc<vozes::Jogo>>,
    /// vozes já ajustadas para (bpm, tempos)
    justas: Mutex<Option<(f64, i64, Arc<Vec<Vec<f32>>>)>>,
    aberta: Mutex<Option<(Ficha, Arc<Vec<Faixa>>)>>,
    pads: Mutex<[Option<Arc<Vec<f32>>>; 12]>,
    importando: Arc<AtomicBool>,
    /// as faixas da música aberta estão sendo refeitas a partir de uma cópia da ficha. Só liga com `aberta` na mão.
    refazendo: AtomicBool,
    cancela: AtomicBool,
    /// resultado da última importação pedida pela rede
    importou: Mutex<Option<Value>>,
    /// quem mexe em repertorios.json, ajustes.json e inicio.json
    reps: Mutex<()>,
    /// quem grava a ficha de uma música. Sempre antes de `aberta`.
    disco: Mutex<()>,
    leituras: Arc<explorador::Leituras>,
    lugares: Mutex<explorador::Lugares>,
    janela: OnceLock<AppHandle>,
    /// o que toca agora, com a edição ainda não salva
    previa: Mutex<Option<Ficha>>,
    /// últimas mudanças e quem fez, para as outras telas se atualizarem
    mudancas: Mutex<(u64, VecDeque<(u64, String)>)>,
    editor: Mutex<Option<(String, Instant)>>,
    progresso: Arc<Mutex<String>>,
    /// a última foto de cifra lida pela rede: o número do pedido e o que saiu
    foto: Mutex<Option<(String, R<Value>)>>,
    solos: Mutex<Vec<String>>,
    pad: AtomicI64,
    niveis: Arc<Niveis>,
    rede: Arc<rede::Rede>,
    /// índice das cifras em PDF
    pasta: Mutex<Option<Arc<pasta::Pasta>>>,
    /// músicas novas com uma cifra parecida na pasta, à espera de um sim ou não
    pedidos: Mutex<Vec<Pedido>>,
    /// responderam "depois": voltam quando o programa reabrir
    depois: Mutex<std::collections::HashSet<String>>,
    /// último trabalho demorado que acabou
    feito: Mutex<Option<Value>>,
    /// a última ordem parou a música de propósito? E quando ela veio
    mandou: Mutex<(bool, Instant)>,
    /// quando deram o último play. Fica na mão de quem dá play e de quem troca a música do som: um dos dois espera.
    play: Mutex<Option<Instant>>,
    atualizacao: Mutex<sistema::Atualizacao>,
    /// última vez que alguém viu a música tocando
    tocou: Mutex<Option<Instant>>,
    /// o Linux está trocando o programa: ninguém começa uma música
    instalando: AtomicBool,
    /// o HD das músicas não está ligado
    sem_hd: AtomicBool,
    /// quem faz ou apaga áudios prontos. Sempre antes de `disco`.
    fazendo: Mutex<()>,
    /// quantos esperam por `fazendo` com alguém olhando: o trabalho de fundo sai da frente
    com_pressa: AtomicI64,
    /// músicas dos repertórios com data: "pronta", "fila", "preparando" ou o que deu errado
    agenda: Mutex<std::collections::BTreeMap<String, String>>,
    /// músicas com cópia inteira no computador, e até que dia ela fica
    copias: Mutex<std::collections::BTreeMap<String, String>>,
    /// mudou alguma coisa que a agenda precisa olhar de novo
    olha_agenda: AtomicBool,
    /// músicas antigas cujos áudios apareceram na última procura
    achadas: Mutex<Vec<biblioteca::Achada>>,
    holy: Arc<holy::Holy>,
    dp: drumpad::Mesa,
    nuvem: nuvem::Nuvem,
}

#[derive(Clone)]
struct Pedido {
    id: String,
    nome: String,
    pagina: usize,
    titulo: String,
}

/// Um trabalho demorado por vez. Ao acabar, mesmo com erro, libera e limpa o andamento.
struct Vez(Arc<AtomicBool>, Arc<Mutex<String>>);
impl Drop for Vez {
    fn drop(&mut self) {
        self.1.lock().unwrap().clear();
        self.0.store(false, Relaxed);
    }
}

/// Enquanto existir, ninguém grava partes nem letra da música aberta.
struct Refazendo<'a>(&'a AtomicBool);
impl Drop for Refazendo<'_> {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

/// O que os medidores marcaram há pouco, 50 vezes por segundo. Cada tela pede o que ainda não viu,
/// então uma não apaga o que a outra ia mostrar.
struct Niveis {
    ini: Instant,
    /// (ms, geral, guia, pad, click e depois as faixas; no fim, os dois lados do geral)
    fila: Mutex<VecDeque<(u64, [f32; 4 + GUIA], [f32; 2])>>,
}

impl Niveis {
    fn agora(&self) -> u64 {
        self.ini.elapsed().as_millis() as u64
    }
    fn anota(&self, p: &Painel) {
        let le = |a: &std::sync::atomic::AtomicU32| f32::from_bits(a.swap(0, Relaxed));
        let mut q = [0f32; 4 + GUIA];
        (q[0], q[1], q[2], q[3]) = (le(&p.pico_mestre), le(&p.pico[GUIA]), le(&p.pico[PAD]), le(&p.pico[CLICK]));
        for (a, b) in q[4..].iter_mut().zip(&p.pico) {
            *a = le(b);
        }
        let mut g = self.fila.lock().unwrap();
        g.push_back((self.agora(), q, [le(&p.pico_lados[0]), le(&p.pico_lados[1])]));
        if g.len() > 60 {
            g.pop_front();
        }
    }
    /// Quadros depois de `ate`, em milésimos, com `n` faixas.
    fn desde(&self, ate: u64, n: usize) -> Vec<Vec<u64>> {
        // muito à frente: a tela é de antes de o programa reabrir. Pouco à frente: ela não quer medidores agora
        let ate = if ate > self.agora() + 5000 { 0 } else { ate };
        let g = self.fila.lock().unwrap();
        g.iter().filter(|x| x.0 > ate).map(|x| std::iter::once(x.0).chain(x.1[..4 + n.min(GUIA)].iter().chain(&x.2).map(|v| (v * 1000.0) as u64)).collect()).collect()
    }
}

impl App {
    fn novo(raiz: PathBuf) -> R<(App, Motor, rtrb::Consumer<motor::Lixo>)> {
        let bib = Biblioteca::nova(raiz)?;
        let minhas = vozes::carrega();
        let usa = std::fs::read(bib.raiz.join("voz.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["usa"].as_str().map(str::to_string)).filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':']) && !n.starts_with('.'));
        let jogo = Arc::new(vozes::com_pacote(&minhas, usa.map(|n| bib.raiz.join("guias").join(n)).as_deref()));
        solta_geral(&bib.raiz);
        let painel = Arc::new(Painel::default());
        painel.mudo.store(std::env::var_os("MULTITRACK_MUDO").is_some(), Relaxed);
        let (tx, rx) = rtrb::RingBuffer::new(256);
        let (lt, lx) = rtrb::RingBuffer::new(256);
        let niveis = Arc::new(Niveis { ini: Instant::now(), fila: Default::default() });
        let motor = Motor::novo(painel.clone(), jogo.sons.clone(), vozes::numeros(&jogo.nomes), rx, lt);
        compacto::limpa(&bib.raiz);
        let pasta = pasta::guardada(&bib.raiz.join("cifras")).map(Arc::new);
        let sem_hd = AtomicBool::new(bib.casa.agora().is_err());
        let a = App { sem_hd, fazendo: Default::default(), com_pressa: Default::default(), agenda: Default::default(), copias: Default::default(), olha_agenda: AtomicBool::new(true), achadas: Default::default(), bib, painel, tx: Mutex::new(tx), ctl: Default::default(), minhas, vozes: Mutex::new(jogo), justas: Mutex::new(None), aberta: Mutex::new(None), pads: Default::default(), importando: Default::default(), refazendo: Default::default(), cancela: Default::default(), importou: Default::default(), reps: Default::default(), disco: Default::default(), leituras: Default::default(), lugares: Default::default(), janela: OnceLock::new(), previa: Mutex::new(None), mudancas: Default::default(), editor: Mutex::new(None), progresso: Default::default(), foto: Default::default(), solos: Default::default(), pad: AtomicI64::new(-1), niveis, rede: Default::default(), pasta: Mutex::new(pasta), pedidos: Default::default(), depois: Default::default(), feito: Default::default(), mandou: Mutex::new((true, Instant::now())), play: Default::default(), atualizacao: Default::default(), tocou: Default::default(), instalando: Default::default(), holy: Default::default(), dp: Default::default(), nuvem: Default::default() };
        Ok((a, motor, lx))
    }
    fn vez(&self) -> R<Vez> {
        if self.importando.swap(true, Relaxed) {
            return Err("Espere terminar o que já está em andamento".into());
        }
        Ok(Vez(self.importando.clone(), self.progresso.clone()))
    }
    /// Passa na frente do trabalho de fundo, que larga a faixa que estava fazendo.
    fn faz_ja(&self) -> std::sync::MutexGuard<'_, ()> {
        self.com_pressa.fetch_add(1, Relaxed);
        let g = self.fazendo.lock().unwrap_or_else(|e| e.into_inner());
        self.com_pressa.fetch_sub(1, Relaxed);
        g
    }
    fn lugares(&self) -> explorador::Lugares {
        self.lugares.lock().unwrap().clone()
    }
    /// O explorador da janela pode mandar um nome que não é UTF-8: aí precisa achar o verdadeiro.
    fn nomes_certos(&self, v: Vec<String>) -> R<Vec<PathBuf>> {
        v.into_iter().map(|c| if c.contains('\u{fffd}') { explorador::confere(&self.leituras, &self.lugares(), &c) } else { Ok(c.into()) }).collect()
    }
    /// A música aberta como a tela deve ver: com a edição ainda não salva e os volumes de agora.
    fn vista_aberta(&self) -> Option<Value> {
        let (f, p) = {
            let g = self.aberta.lock().unwrap();
            (g.as_ref()?.0.clone(), self.previa.lock().unwrap().clone())
        };
        let mut n = p.filter(|p| p.id == f.id).unwrap_or_else(|| f.clone());
        for x in n.faixas.iter_mut() {
            if let Some(y) = f.faixas.iter().find(|y| y.arq == x.arq) {
                *x = biblioteca::FaixaInfo { corte: x.corte, ..y.clone() };
            }
        }
        Some(self.vista(&n))
    }
    /// A ficha que vale agora: a da música aberta ou a do disco.
    fn ficha_de(&self, id: &str) -> R<Ficha> {
        let p = self.previa.lock().unwrap().clone().filter(|p| p.id == id);
        p.map_or_else(|| self.bib.ficha(id), Ok)
    }
    fn repertorios(&self) -> Value {
        let mut r = self.le("repertorios.json");
        if !r["listas"].is_array() {
            // até a 0.3 existia uma lista só
            let ids = self.le("culto.json");
            r = json!({"atual": 0, "listas": [{"nome": "Culto", "ids": if ids.is_array() { ids } else { json!([]) }}]});
        }
        r["versao"] = json!(r["versao"].as_u64().unwrap_or(0));
        r
    }
    /// Grava os repertórios com a versão seguinte. Só com `reps` na mão.
    fn grava_repertorios(&self, mut r: Value) -> R<u64> {
        let n = self.repertorios()["versao"].as_u64().unwrap_or(0) + 1;
        r["versao"] = json!(n);
        grava(&self.arq("repertorios.json"), &serde_json::to_vec(&r).unwrap()).map(|_| n)
    }
    fn manda(&self, c: Cmd) -> R<()> {
        self.tx.lock().unwrap().push(c).map_err(|_| "O som não está respondendo".to_string())
    }
    fn carrega(&self, f: &Ficha, faixas: Arc<Vec<Faixa>>, manter: bool) -> R<()> {
        let j = self.jogo();
        let m = Arc::new(f.monta(faixas, &j.nomes, self.vozes_para(f, &j)));
        *self.ctl.musica.lock().unwrap() = Some(m.clone());
        self.manda(Cmd::Carrega(m, manter))?;
        *self.holy.letra.lock().unwrap() = f.letra.clone();
        *self.holy.aberta.lock().unwrap() = f.id.clone();
        *self.previa.lock().unwrap() = Some(f.clone());
        Ok(())
    }
    fn jogo(&self) -> Arc<vozes::Jogo> {
        self.vozes.lock().unwrap().clone()
    }
    fn vozes_para(&self, f: &Ficha, j: &vozes::Jogo) -> Arc<Vec<Vec<f32>>> {
        let mut g = self.justas.lock().unwrap();
        match &*g {
            Some((b, t, v)) if *b == f.bpm && *t == f.tempos => v.clone(),
            _ => {
                let v = Arc::new(vozes::ajusta(&j.sons, &vozes::numeros(&j.nomes), f.batida(), f.tempos));
                *g = Some((f.bpm, f.tempos, v.clone()));
                v
            }
        }
    }
    fn vista(&self, f: &Ficha) -> Value {
        let j = self.jogo();
        let b: Vec<_> = f
            .blocos()
            .into_iter()
            .map(|(nome, ini, fim)| json!({"nome": nome, "ini": ini, "fim": fim, "voz": vozes::da_parte(&j.nomes, &nome).is_some()}))
            .collect();
        let mut v = serde_json::to_value(f).unwrap_or_default();
        for (k, x) in mostra_cifra(f, 0).as_object().into_iter().flatten() {
            v[k] = x.clone();
        }
        v.as_object_mut().map(|o| (o.remove("cifra_antes"), o.remove("cifrasOutras")));
        v["blocos"] = json!(b);
        v["ordemCerta"] = json!(f.ordem_certa());
        v["comeco"] = json!(f.comeco());
        v["picos"] = json!(f.onda());
        for (x, i) in v["faixas"].as_array_mut().into_iter().flatten().zip(&f.faixas) {
            x["fica"] = json!(i.fica());
        }
        v
    }
    fn avisa_telas(&self, eu: &str) {
        let mut g = self.mudancas.lock().unwrap();
        g.0 += 1;
        let n = g.0;
        g.1.push_back((n, eu.into()));
        if g.1.len() > 128 {
            g.1.pop_front();
        }
    }
    /// Outra tela está editando a música?
    fn ocupada(&self, eu: &str) -> bool {
        self.editor.lock().unwrap().as_ref().is_some_and(|(q, t)| q != eu && t.elapsed() < Duration::from_secs(10))
    }
    /// Tocando agora, ou deram play de `t` para cá. O som leva um instante para começar depois do play.
    fn tocou_desde(&self, play: &Option<Instant>, t: Instant) -> bool {
        self.painel.tocando.load(Relaxed) || play.is_some_and(|p| p + Duration::from_millis(500) >= t)
    }
    fn livre(&self, eu: &str) -> R<()> {
        if self.ocupada(eu) { Err("Alguém está editando a música em outra tela".into()) } else { Ok(()) }
    }
    fn arq(&self, n: &str) -> PathBuf {
        self.bib.raiz.join(n)
    }
    fn le(&self, n: &str) -> Value {
        std::fs::read(self.arq(n)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
    }
}

/// Computador fraco: até 2 núcleos ou menos de 3,5 GB de memória. A tela já abre no modo leve.
fn fraco() -> bool {
    if std::thread::available_parallelism().is_ok_and(|n| n.get() <= 2) {
        return true;
    }
    let kb = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| t.lines().next()?.split_whitespace().nth(1)?.parse::<u64>().ok());
    kb.is_some_and(|k| k < 3_500_000)
}

/// O Linux pode não ter pasta Documentos definida. Fica com a que já guarda músicas; sem nenhuma, "Documentos".
fn sem_documentos(casa: &std::path::Path) -> PathBuf {
    ["Documentos", "Documents"].map(|n| casa.join(n)).into_iter().find(|p| p.join("Multitrack").is_dir()).unwrap_or(casa.join("Documentos"))
}

fn resumo(f: &Ficha) -> Value {
    json!({"cifraSugere": f.cifra_sugere, "temCifra": f.tem_cifra(), "id": f.id, "nome": f.nome, "tom": f.tom, "tom_incerto": f.tom_incerto, "semis": f.semis, "veloc": f.veloc, "capa": f.capa.is_some(), "bpm": f.bpm, "den": f.den, "varia": f.varia, "tempos": f.tempos, "duracao": f.duracao, "partes": f.partes.len(), "faixas": f.faixas.len()})
}

fn estado(a: &App, desde: u64, ate: u64, eu: &str) -> Value {
    if let Some(x) = a.editor.lock().unwrap().as_mut().filter(|x| x.0 == eu) {
        x.1 = Instant::now();
    }
    let p = &a.painel;
    let aberta = a.aberta.lock().unwrap().as_ref().map(|x| (x.0.id.clone(), x.0.faixas.len(), x.0.cifras_versao()));
    let n = aberta.as_ref().map_or(0, |x| x.1);
    let (rev, outros) = {
        let g = a.mudancas.lock().unwrap();
        // se perdeu o fio da história, também atualiza
        let perdeu = g.1.front().is_some_and(|x| x.0 > desde + 1);
        (g.0, perdeu || g.1.iter().any(|x| x.0 > desde && x.1 != eu))
    };
    let tocando = p.tocando.load(Relaxed);
    let pede = if tocando || a.importando.load(Relaxed) { None } else {
        let d = a.depois.lock().unwrap();
        a.pedidos.lock().unwrap().iter().find(|x| !d.contains(&x.id)).map(|x| json!({"id": x.id, "nome": x.nome, "pagina": x.pagina, "titulo": x.titulo}))
    };
    json!({
        "atualizacao": sistema::mostra(a, tocando), "parado": if tocando { Some(0) } else { a.tocou.lock().unwrap().map(|t| t.elapsed().as_millis() as u64) }, "cifraPede": pede, "feito": *a.feito.lock().unwrap(),
        "ms": a.niveis.agora(), "niveis": a.niveis.desde(ate, n), "contando": p.contando.load(Relaxed), "pos": p.pos.load(Relaxed), "tocando": tocando, "atual": p.atual.load(Relaxed), "fila": p.fila.load(Relaxed),
        "sumindo": p.sumindo.load(Relaxed), 
        "aparelho": *a.ctl.aberto.lock().unwrap(), "canais": a.ctl.canais.load(Relaxed),
        "erro": *a.ctl.erro.lock().unwrap(), "blocos": p.blocos.load(Relaxed), "piorUs": p.pior_us.load(Relaxed),
        "rev": rev, "outros": outros, "cifraV": aberta.as_ref().map(|x| x.2), "importou": *a.importou.lock().unwrap(), "id": aberta.map(|x| x.0), "ocupada": a.ocupada(eu), "progresso": *a.progresso.lock().unwrap(),
        "repetir": p.repetir.load(Relaxed), "tomPad": a.pad.load(Relaxed), "holy": *a.holy.erro.lock().unwrap(), "rede": a.rede.on(), "agenda": *a.agenda.lock().unwrap(), "copias": *a.copias.lock().unwrap(), "semHD": a.sem_hd.load(Relaxed),
        "dpV": a.dp.versao.load(Relaxed), "batendo": p.batendo.iter().map(|x| x.load(Relaxed)).collect::<Vec<_>>(), "nuvem": *a.nuvem.erro.lock().unwrap()
    })
}

const LOCAL: &str = "pc";

fn aplica(a: &App, v: &Value) {
    let p = &a.painel;
    let b = |k: &str, d: bool| v[k].as_bool().unwrap_or(d);
    let u = |k: &str, d: u64| v[k].as_u64().unwrap_or(d) as u32;
    // na primeira versão "contar" era sim ou não
    p.contar.store(if v["contar"] == true { 1 } else { u("contar", 0) }, Relaxed);
    p.guias.store(b("guias", true), Relaxed);
    p.conta_guia.store(b("contaGuia", true), Relaxed);
    p.fade_parte.store(u("fadeP", 1), Relaxed);
    p.fade_s.store(u("fadeS", 4), Relaxed);
    p.click_som.store(u("clickSom", 0), Relaxed);
    p.click_sub.store(u("clickSub", 1), Relaxed);
    p.click_forte.store(b("clickForte", true), Relaxed);
    // até a 0.5 só havia ligado (em todas as partes) ou desligado
    p.fala.store(u("fala", if v["guia"] == false { 2 } else { 0 }), Relaxed);
    p.saida.store(v["saida"].as_u64().unwrap_or(0) as u32, Relaxed);
    *a.ctl.quer.lock().unwrap() = v["aparelho"].as_str().unwrap_or("").to_string();
}

/// Várias faixas soltas da mesma pasta são uma música só.
fn pastas(caminhos: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    for c in caminhos {
        let c = if c.is_file() && !compacto::e_zip(&c) { c.parent().map(|x| x.to_path_buf()).unwrap_or(c) } else { c };
        if !v.contains(&c) {
            v.push(c);
        }
    }
    v
}

#[derive(serde::Deserialize)]
struct Mudanca {
    id: String,
    bpm: f64,
    tempos: i64,
    den: i64,
    inicio: f64,
    partes: Vec<Parte>,
    #[serde(default)]
    guias: Vec<Guia>,
    #[serde(default)]
    letra: Letra,
    ordem: Vec<usize>,
    /// faixas movidas ou cortadas; sem valor = ficam como estão
    #[serde(default)]
    cortes: Vec<CorteDe>,
    /// sem valor = fica como está
    #[serde(default, rename = "guiaApp")]
    guia_app: Option<bool>,
    /// de quantos em quantos tempos o click do app bate; sem valor = fica como está
    #[serde(default, rename = "clickPasso")]
    click_passo: Option<f64>,
}
#[derive(serde::Deserialize)]
struct CorteDe {
    arq: String,
    #[serde(flatten)]
    corte: Corte,
}

/// Aplica no som a edição da música aberta; só vai para o disco com `salvar`.
fn muda(a: &App, m: Mudanca, salvar: bool) -> R<Value> {
    let _d = salvar.then(|| a.disco.lock().unwrap());
    let mut g = a.aberta.lock().unwrap();
    let (f, faixas) = g.as_mut().filter(|x| x.0.id == m.id).ok_or(TROCOU)?;
    if salvar && a.refazendo.load(Relaxed) {
        return Err("Espere terminar de preparar o som e salve de novo".into());
    }
    if !(m.bpm == 0.0 || (20.0..=400.0).contains(&m.bpm)) {
        return Err("O BPM precisa ficar entre 20 e 400".into());
    }
    let mut n = f.clone();
    (n.bpm, n.tempos, n.den, n.inicio, n.partes, n.ordem) = (m.bpm, m.tempos.clamp(1, 12), if m.den == 8 { 8 } else { 4 }, m.inicio, m.partes, m.ordem);
    (n.guias, n.letra) = (m.guias, m.letra);
    n.guia_app = m.guia_app.unwrap_or(n.guia_app);
    // o compasso mudou e o click escolhido não cabe mais: bate em todos os tempos
    let passo = m.click_passo.unwrap_or(n.click_passo);
    n.poe_click(if passo > 0.0 { motor::passo_certo(passo, n.tempos) } else { 0.0 });
    n.guias.sort_by_key(|g| g.ini);
    n.letra.marcas.sort_by_key(|g| g.ini);
    n.partes.sort_by_key(|p| p.ini);
    n.corta(&m.cortes.into_iter().map(|c| (c.arq, c.corte)).collect::<Vec<_>>());
    if n.faixas.iter().zip(&f.faixas).any(|(x, y)| x.corte != y.corte) {
        a.bib.desenha(&mut n)?;
    }
    a.carrega(&n, faixas.clone(), true)?;
    if salvar {
        renomeia_trechos(f, &mut n);
        a.bib.salva(&n)?;
        *f = n.clone();
        *a.previa.lock().unwrap() = Some(n.clone());
    }
    drop(g);
    Ok(a.vista(&n))
}
/// Troca o click só desta música: o do app, a cada `passo` tempos, ou (com 0) o que veio nela. Vale na hora, até tocando.
fn click_da_musica(a: &App, id: &str, passo: f64) -> R<Value> {
    let _d = a.disco.lock().unwrap();
    let mut g = a.aberta.lock().unwrap();
    let (f, faixas) = g.as_mut().filter(|x| x.0.id == id).ok_or(TROCOU)?;
    if a.refazendo.load(Relaxed) {
        return Err("Espere terminar de preparar o som e tente de novo".into());
    }
    if !motor::PASSOS.contains(&passo) || (passo > 0.0 && motor::passo_certo(passo, f.tempos.clamp(1, 12)) != passo) {
        return Err("Esse click não cabe no compasso desta música".into());
    }
    let mut n = f.clone();
    n.poe_click(passo);
    a.bib.salva(&n)?;
    a.carrega(&n, faixas.clone(), true)?;
    *f = n.clone();
    drop(g);
    Ok(a.vista(&n))
}
/// Parte que trocou de nome no mesmo lugar: o trecho da cifra vai junto.
fn renomeia_trechos(antes: &Ficha, n: &mut Ficha) {
    let partes = n.partes.clone();
    for c in std::iter::once(&mut n.cifra).chain(n.outras.iter_mut().map(|o| &mut o.cifra)) {
        let mut mudou = false;
        for t in c.trechos.iter_mut() {
            if partes.iter().any(|p| p.nome == t.parte) {
                continue;
            }
            let novo = antes.partes.iter().filter(|p| p.nome == t.parte).find_map(|p| partes.iter().find(|q| q.ini == p.ini));
            if let Some(q) = novo {
                t.parte = q.nome.clone();
                mudou = true;
            }
        }
        c.versao += mudou as u64;
    }
}
const TROCOU: &str = "A música aberta mudou em outra tela";

/// `n` nasceu de `antes` e demorou para ficar pronta. Traz o que salvaram em `agora` nesse meio tempo.
fn leva_o_novo(antes: &Ficha, agora: &Ficha, n: &mut Ficha) {
    let de = |f: &Ficha| (f.cifra.clone(), f.cifra_antes.clone(), f.cifra_sugere.clone(), f.cifra_nome.clone(), f.outras.clone());
    if de(agora) != de(antes) {
        (n.cifra, n.cifra_antes, n.cifra_sugere, n.cifra_nome, n.outras) = de(agora);
        let r = agora.veloc / n.veloc;
        n.cifras_mut().flat_map(|c| &mut c.marcas).for_each(|m| m.ini = (m.ini as f64 * r).round() as i64);
    }
    if agora.nome != antes.nome {
        n.nome = agora.nome.clone();
    }
    if (&agora.tom, agora.tom_incerto) != (&antes.tom, antes.tom_incerto) {
        (n.tom, n.tom_incerto) = (agora.tom.clone(), agora.tom_incerto);
    }
}

/// Troca as faixas da música aberta (nome, saída, tom) e grava.
fn refaz(a: &App, id: &str, manter: bool, mexe: impl FnOnce(&mut Ficha) -> R<()>) -> R<Value> {
    let _um = a.vez()?;
    let ini = Instant::now();
    let (antes, sinal) = {
        let g = a.aberta.lock().unwrap();
        let f = g.as_ref().filter(|x| x.0.id == id).ok_or(TROCOU)?.0.clone();
        a.refazendo.store(true, Relaxed);
        (f, Refazendo(&a.refazendo))
    };
    let mut n = antes.clone();
    mexe(&mut n)?;
    let _f = a.faz_ja();
    if a.bib.vai_direto(id) && !a.bib.falta(&n, true)?.0.is_empty() {
        a.bib.direto.lock().unwrap().remove(id); // tom novo não toca direto do HD
    }
    let r = a.bib.prepara_tom(&n, &|m| *a.progresso.lock().unwrap() = m);
    a.progresso.lock().unwrap().clear();
    r?;
    let _d = a.disco.lock().unwrap();
    let mut g = a.aberta.lock().unwrap();
    let (f, faixas) = g.as_mut().filter(|x| x.0.id == id).ok_or(TROCOU)?;
    // volumes mexidos enquanto as faixas eram preparadas
    for x in n.faixas.iter_mut() {
        if let Some(y) = f.faixas.iter().find(|y| y.arq == x.arq) {
            (x.vol, x.ganho, x.mudo, x.lado) = (y.vol, y.ganho, y.mudo, y.lado);
        }
    }
    leva_o_novo(&antes, f, &mut n);
    let novas = a.bib.abre(&n)?;
    let play = a.play.lock().unwrap();
    // faixa que entra ou sai não corta o som; tom e velocidade mudariam no meio da música
    if (n.semis, n.veloc) != (f.semis, f.veloc) && a.tocou_desde(&play, ini) {
        return Err("Começaram a tocar enquanto o som era preparado. Tente de novo quando parar.".into());
    }
    a.bib.salva(&n)?;
    *faixas = novas;
    a.carrega(&n, faixas.clone(), manter)?;
    *f = n.clone();
    drop(play);
    drop(sinal); // antes de soltar `aberta`: quem esperava já pode salvar
    drop(g);
    a.olha_agenda.store(true, Relaxed);
    Ok(a.vista(&n))
}

/// Muda dados de uma música, aberta ou não, sem tocar nas faixas.
fn mexe(a: &App, id: &str, muda: impl FnOnce(&mut Ficha) -> R<()>) -> R<Value> {
    let aberta = a.aberta.lock().unwrap().as_ref().filter(|x| x.0.id == id).map(|x| x.0.clone());
    if aberta.is_some() {
        if a.painel.tocando.load(Relaxed) {
            return Err("Pare a música antes de mudar isso".into());
        }
        refaz(a, id, true, muda)?;
    } else {
        let _um = a.vez()?;
        let antes = a.bib.ficha(id)?;
        let mut f = antes.clone();
        muda(&mut f)?;
        let _d = a.disco.lock().unwrap();
        if a.aberta.lock().unwrap().as_ref().is_some_and(|x| x.0.id == id) {
            return Err("A música foi aberta enquanto isso. Tente de novo".into());
        }
        leva_o_novo(&antes, &a.bib.ficha(id)?, &mut f);
        a.bib.salva(&f)?;
    }
    a.bib.ficha(id).map(|f| resumo(&f))
}

fn parada(a: &App) -> R<()> {
    if a.painel.tocando.load(Relaxed) { Err("Pare a música antes de mexer nas faixas".into()) } else { Ok(()) }
}

fn abre(a: &App, id: &str) -> R<Value> {
    abre_se(a, id, None)
}
fn nuvem(f: &Ficha) -> bool {
    f.faixas.iter().any(|x| x.origem.as_ref().is_some_and(|o| fonte::na_nuvem(&o.arq)))
}
/// O que falta para tocar sem depender de HD externo nem fazer esperar: quem decide é a tela, antes de abrir.
fn abre_ve(a: &App, id: &str) -> R<Value> {
    let f = a.bib.ficha(id)?;
    let (falta, bytes) = a.bib.falta(&f, false)?;
    if falta.is_empty() {
        return Ok(Value::Null);
    }
    Ok(json!({"nome": f.nome, "bytes": bytes, "direto": a.bib.falta(&f, true)?.0.is_empty(), "nuvem": nuvem(&f)}))
}
/// Das músicas que acabaram de entrar, as que moram em HD externo ou na nuvem: a tela pergunta uma vez só, por todas.
fn novas_ve(a: &App, ids: &[String]) -> R<Value> {
    let (mut fora, mut nomes, mut bytes, mut na_nuvem) = (vec![], vec![], 0, false);
    for id in ids {
        let f = a.bib.ficha(id)?;
        if !f.faixas.iter().any(|x| x.origem.as_ref().is_some_and(|o| fonte::longe(&o.arq))) {
            continue;
        }
        bytes += a.bib.falta(&f, false)?.1;
        na_nuvem |= nuvem(&f);
        fora.push(id);
        nomes.push(f.nome);
    }
    Ok(json!({"ids": fora, "nomes": nomes, "bytes": bytes, "nuvem": na_nuvem}))
}
fn e_dia(d: &str) -> bool {
    d.len() == 10 && d.char_indices().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() })
}
/// Copia as músicas para o computador, mesmo com outra tocando. Ficam até o dia escolhido, ou até o fim de hoje.
fn copia(a: &App, ids: &[String], dia: Option<&str>) -> R<Value> {
    if dia.is_some_and(|d| !e_dia(d) || d < fonte::dia(0).as_str()) {
        return Err("Escolha um dia de hoje em diante".into());
    }
    let _um = a.vez()?;
    a.cancela.store(false, Relaxed);
    let antes: Vec<_> = ids.iter().map(|i| a.bib.ate(i)).collect();
    // marca todas antes de copiar a primeira: se o programa fechar no meio, o trabalho de fundo termina
    for (id, tinha) in ids.iter().zip(&antes) {
        let hoje = fonte::dia(0);
        let d = dia.map_or_else(|| tinha.clone().filter(|t| *t > hoje).unwrap_or(hoje.clone()), str::to_string);
        a.bib.fica_ate(id, &d)?;
    }
    let mut erros = vec![];
    for (n, id) in ids.iter().enumerate() {
        let r = a.bib.ficha(id).and_then(|f| {
            let _f = a.faz_ja();
            let qual = if ids.len() > 1 { format!("{} ({} de {}). ", f.nome, n + 1, ids.len()) } else { String::new() };
            a.bib.prepara(&f, false, usize::MAX, &|| !a.cancela.load(Relaxed), &|m| *a.progresso.lock().unwrap() = format!("{qual}{m}")).map_err(|m| if m == biblioteca::PAREI || ids.len() == 1 { m } else { format!("{}: {m}", f.nome) })
        });
        match r {
            Ok(_) => drop(a.agenda.lock().unwrap().insert(id.clone(), "pronta".into())),
            Err(m) if m == biblioteca::PAREI => {
                // a pessoa desistiu: as que faltam voltam a ser como eram
                for (id, tinha) in ids.iter().zip(&antes).skip(n) {
                    a.bib.fica_ate(id, tinha.as_deref().unwrap_or(""))?;
                }
                erros.push(m);
                break;
            }
            Err(m) => erros.push(m),
        }
        anota_copias(a);
    }
    a.olha_agenda.store(true, Relaxed);
    if erros.is_empty() { Ok(Value::Null) } else { Err(erros.join(". ")) }
}
/// Muda até que dia a cópia de uma música fica no computador. Sem dia, ela sai.
fn guarda(a: &App, id: &str, dia: &str) -> R<Value> {
    if !dia.is_empty() && !e_dia(dia) {
        return Err("Esse dia não existe".into());
    }
    a.bib.fica_ate(id, dia)?;
    anota_copias(a);
    a.olha_agenda.store(true, Relaxed);
    Ok(Value::Null)
}
/// O que a tela marca de verde: só com a cópia inteira. Enquanto a agenda confere de novo, fica como estava.
fn anota_copias(a: &App) {
    let (v, g) = (agendadas(a), a.agenda.lock().unwrap().clone());
    let mut c = a.copias.lock().unwrap();
    *c = v.into_iter().filter(|(i, _)| (g.get(i).is_some_and(|e| e == "pronta") || c.contains_key(i) && g.get(i).is_none_or(|e| e == "fila")) && a.bib.tem_copia(i)).collect();
}
/// A música aberta tocava do HD e a cópia ficou pronta: passa a tocar da cópia, no mesmo ponto, e o HD pode sair.
fn larga_o_hd(a: &App) -> R<()> {
    let Some(id) = a.aberta.lock().unwrap().as_ref().map(|x| x.0.id.clone()).filter(|i| a.bib.vai_direto(i)) else { return Ok(()) };
    if a.agenda.lock().unwrap().get(&id).is_none_or(|e| e != "pronta") || !a.bib.falta(&a.bib.ficha(&id)?, false)?.0.is_empty() {
        return Ok(());
    }
    let mut g = a.aberta.lock().unwrap();
    let Some((f, faixas)) = g.as_mut().filter(|x| x.0.id == id) else { return Ok(()) };
    let play = a.play.lock().unwrap();
    if a.tocou_desde(&play, Instant::now()) {
        return Ok(());
    }
    a.bib.direto.lock().unwrap().remove(&id);
    // com uma edição ainda não salva, continua valendo a edição
    let tela = a.previa.lock().unwrap().clone().filter(|p| p.id == id);
    let r = a.bib.abre(f).and_then(|n| {
        a.carrega(tela.as_ref().unwrap_or(f), n.clone(), true)?;
        *faixas = n;
        Ok(())
    });
    if r.is_err() {
        a.bib.direto.lock().unwrap().insert(id);
    }
    r
}
/// Onde estão os áudios de uma música, para o lápis dela.
fn onde(a: &App, id: &str) -> R<Value> {
    let f = a.bib.ficha(id)?;
    let mut v: Vec<String> = vec![];
    for o in f.faixas.iter().filter_map(|x| x.origem.as_ref()) {
        let p = if o.dentro.is_some() { Some(o.arq.as_path()) } else { o.arq.parent() };
        let p = p.map_or(String::new(), |p| p.to_string_lossy().into());
        if !v.contains(&p) {
            v.push(p);
        }
    }
    let falta = f.faixas.iter().filter_map(|x| x.origem.as_ref()?.acha().err()).next();
    let lista = a.repertorios()["listas"].as_array().into_iter().flatten().filter(|l| l["ids"].as_array().is_some_and(|x| x.iter().any(|y| y == id))).filter_map(|l| Some((l["data"].as_str()?.to_string(), l["nome"].as_str()?.to_string()))).max();
    Ok(json!({"ate": a.bib.ate(id), "lista": lista, "pastas": v, "falta": falta, "antiga": biblioteca::antiga(&f), "nuvem": nuvem(&f), "longe": f.faixas.iter().any(|x| x.origem.as_ref().is_some_and(|o| fonte::longe(&o.arq)))}))
}
/// Sem cópia pronta, toca direto do HD se der: quem quis copiar já passou por `copia`.
fn abre_se(a: &App, id: &str, antes: Option<Option<&str>>) -> R<Value> {
    let ini = Instant::now();
    if a.tocou_desde(&*a.play.lock().unwrap(), ini) {
        return Err("Pare a música antes de trocar".into());
    }
    let _f = a.faz_ja();
    let mut f = a.bib.ficha(id)?;
    let direto = !a.bib.falta(&f, false)?.0.is_empty() && a.bib.falta(&f, true)?.0.is_empty();
    {
        let mut d = a.bib.direto.lock().unwrap();
        if direto { d.insert(id.into()) } else { d.remove(id) };
    }
    let r = a.bib.prepara_tom(&f, &|m| *a.progresso.lock().unwrap() = m);
    a.progresso.lock().unwrap().clear();
    r?;
    let faixas = a.bib.abre(&f)?;
    // a ficha pode ter sido salva enquanto o som era preparado
    let d = a.disco.lock().unwrap();
    let agora = a.bib.ficha(id)?;
    let som = |f: &Ficha| (f.semis, f.veloc, f.faixas.iter().map(|x| (x.arq.clone(), x.fica())).collect::<Vec<_>>());
    if som(&agora) != som(&f) {
        return Err("A música mudou enquanto abria. Abra de novo".into());
    }
    f = agora;
    let mut g = a.aberta.lock().unwrap();
    if antes.is_some_and(|x| x != g.as_ref().map(|x| x.0.id.as_str())) {
        return Err("Abriram outra música enquanto isso".into());
    }
    let play = a.play.lock().unwrap();
    if a.tocou_desde(&play, ini) {
        return Err("Começaram a tocar enquanto a outra música abria. Abra de novo quando parar.".into());
    }
    a.carrega(&f, faixas.clone(), false)?;
    *g = Some((f.clone(), faixas));
    drop((play, g, d));
    a.solos.lock().unwrap().clear();
    a.olha_agenda.store(true, Relaxed);
    Ok(a.vista(&f))
}

/// Meio-dia a mais: o culto que passa da meia-noite não perde as músicas no meio.
const FOLGA_DO_DIA: i64 = 12;
/// As músicas com data de hoje em diante, no repertório ou nelas mesmas, a mais perto primeiro. Vai com o último dia de cada uma.
fn agendadas(a: &App) -> Vec<(String, String)> {
    let (r, hoje) = (a.repertorios(), fonte::dia(FOLGA_DO_DIA));
    let mut v = a.bib.marcadas();
    for l in r["listas"].as_array().into_iter().flatten() {
        let Some(d) = l["data"].as_str() else { continue };
        v.extend(l["ids"].as_array().into_iter().flatten().filter_map(|x| Some((x.as_str()?.to_string(), d.to_string()))));
    }
    v.retain(|x| x.1 >= hoje);
    v.sort_by(|x, y| x.1.cmp(&y.1));
    let mut s: Vec<(String, String)> = vec![];
    for (i, d) in v {
        match s.iter_mut().find(|x| x.0 == i) {
            Some(x) => x.1 = d,
            None => s.push((i, d)),
        }
    }
    s
}
/// Um passo do trabalho de fundo: apaga o que venceu e deixa pronta uma faixa das músicas com data.
/// Devolve se vale continuar logo.
fn cuida_da_agenda(a: &App, olhou: &mut Option<Instant>) -> bool {
    let calmo = || !a.painel.tocando.load(Relaxed) && a.com_pressa.load(Relaxed) == 0;
    if !calmo() || a.importando.load(Relaxed) || a.sem_hd.load(Relaxed) {
        return false;
    }
    let ids: Vec<String> = agendadas(a).into_iter().map(|x| x.0).collect();
    let Ok(_f) = a.fazendo.try_lock() else { return false };
    let de_novo = a.olha_agenda.swap(false, Relaxed);
    if de_novo || olhou.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
        *olhou = Some(Instant::now());
        let mut ficam: std::collections::HashSet<String> = ids.iter().cloned().collect();
        ficam.extend(a.aberta.lock().unwrap().as_ref().map(|x| x.0.id.clone()));
        a.bib.varre(&ficam, &fonte::dia(FOLGA_DO_DIA));
        let mut g = a.agenda.lock().unwrap();
        g.retain(|i, e| ids.contains(i) && (e == "pronta" && !de_novo));
        for i in &ids {
            g.entry(i.clone()).or_insert("fila".into());
        }
        drop(g);
        anota_copias(a);
    }
    if let Err(m) = larga_o_hd(a) {
        eprintln!("não larguei o HD: {m}");
    }
    let Some(id) = ids.iter().find(|i| a.agenda.lock().unwrap().get(*i).is_some_and(|e| e == "fila" || e == "preparando")) else { return false };
    let poe = |t: &str| {
        a.agenda.lock().unwrap().insert(id.clone(), t.into());
        anota_copias(a);
    };
    let r = a.bib.ficha(id).and_then(|f| {
        if !a.bib.falta(&f, false)?.0.is_empty() {
            poe("preparando");
        }
        a.bib.prepara(&f, false, 1, &calmo, &|_| {})
    });
    match r {
        Ok(0) => poe("pronta"),
        Ok(_) => {}
        Err(m) if m == biblioteca::PAREI => return false,
        Err(m) => poe(&m),
    }
    true
}
/// Tocava direto do HD e ele saiu: com a música parada, fecha antes que alguém aperte play.
fn olha_direta(a: &App) {
    let Some(f) = a.aberta.lock().unwrap().as_ref().map(|x| x.0.clone()).filter(|f| a.bib.vai_direto(&f.id)) else { return };
    let sumiu = || a.bib.falta(&f, true).is_err();
    if !sumiu() || { std::thread::sleep(Duration::from_millis(300)); !sumiu() } {
        return;
    }
    let mut g = a.aberta.lock().unwrap();
    let play = a.play.lock().unwrap();
    if g.as_ref().is_some_and(|x| x.0.id == f.id) && !a.tocou_desde(&play, Instant::now()) && solta(a, &mut g).is_ok() {
        drop((play, g));
        a.avisa_telas("");
    }
}

/// Aponta a música para os áudios que estão em `pasta`. Na antiga, confere o som e só então apaga a cópia do programa.
fn religa(a: &App, id: &str, pasta: &Path) -> R<u64> {
    let segue = || {
        while a.painel.tocando.load(Relaxed) && !a.cancela.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(200));
        }
        !a.cancela.load(Relaxed)
    };
    let f = a.bib.ficha(id)?;
    let v = a.bib.liga(&f, pasta, &segue, &|m| *a.progresso.lock().unwrap() = m)?;
    a.bib.ondas(&f).ok(); // o desenho sai do áudio que vai embora
    let _f = a.faz_ja();
    let d = a.disco.lock().unwrap();
    let mut g = a.aberta.lock().unwrap();
    let aberta = g.as_ref().is_some_and(|x| x.0.id == id);
    if aberta {
        let play = a.play.lock().unwrap();
        if a.tocou_desde(&play, Instant::now()) {
            return Err(TOCANDO.into());
        }
        solta(a, &mut g)?;
    }
    let mut n = a.bib.ficha(id)?;
    for x in n.faixas.iter_mut() {
        if let Some((_, o)) = v.iter().find(|y| y.0 == x.arq) {
            x.origem = Some(o.clone());
        }
    }
    a.bib.salva(&n)?;
    drop((g, d));
    let bytes = a.bib.tira_velhas(&n);
    drop(_f);
    a.olha_agenda.store(true, Relaxed);
    if aberta {
        let _ = abre_sozinho(a, id, None);
    }
    Ok(bytes)
}
fn antigas_procura(a: &App) -> R<Value> {
    let _um = a.vez()?;
    a.cancela.store(false, Relaxed);
    *a.progresso.lock().unwrap() = "Procurando os áudios...".into();
    let onde: Vec<PathBuf> = a.lugares().todos().into_iter().map(|l| l.caminho).collect();
    let v = a.bib.acha_antigas(&onde, &|| !a.cancela.load(Relaxed), &|m| *a.progresso.lock().unwrap() = m);
    let r = json!({"achadas": v, "total": a.bib.todas().iter().filter(|f| biblioteca::antiga(f)).count()});
    *a.achadas.lock().unwrap() = v;
    Ok(r)
}
fn antigas_troca(a: &App, ids: Vec<String>) -> R<Value> {
    let _um = a.vez()?;
    a.cancela.store(false, Relaxed);
    // só o que a procura achou: ninguém manda uma pasta qualquer por aqui
    let v: Vec<_> = a.achadas.lock().unwrap().iter().filter(|x| ids.contains(&x.id)).cloned().collect();
    if v.is_empty() {
        return Err("Procure os áudios de novo".into());
    }
    let (mut bytes, mut n, mut erros) = (0, 0, vec![]);
    for x in v {
        match religa(a, &x.id, &x.pasta) {
            Ok(b) => (bytes, n) = (bytes + b, n + 1),
            Err(m) => erros.push(format!("{}: {m}", x.nome)),
        }
        if a.cancela.load(Relaxed) {
            break;
        }
    }
    Ok(json!({"bytes": bytes, "n": n, "erros": erros}))
}

/// Fecha a música aberta. Quem chama já conferiu que nada está tocando.
fn solta(a: &App, g: &mut Option<(Ficha, Arc<Vec<Faixa>>)>) -> R<()> {
    a.manda(Cmd::Solta)?;
    *g = None;
    *a.ctl.musica.lock().unwrap() = None;
    *a.previa.lock().unwrap() = None;
    *a.holy.letra.lock().unwrap() = Default::default();
    a.solos.lock().unwrap().clear();
    Ok(())
}

fn lugar_info(a: &App) -> Value {
    let casa = a.bib.casa.agora();
    let (bytes, livre) = casa.as_ref().map_or((0, None), |p| lugar::espaco(p));
    let (prontas, antigas, antigas_bytes) = a.bib.pesos();
    json!({"prontas": prontas, "antigas": antigas, "antigasBytes": antigas_bytes, "pasta": a.bib.casa.escolhida().to_string_lossy(), "fora": a.bib.casa.fora(), "ligado": casa.is_ok(), "bytes": bytes, "livre": livre})
}

/// Leva todas as músicas para outra pasta ou disco. Sem `para`, de volta para a pasta do programa.
fn muda_lugar(a: &App, para: Option<PathBuf>) -> R<Value> {
    let _um = a.vez()?;
    a.cancela.store(false, Relaxed);
    let casa = &a.bib.casa;
    if casa.agora().is_err() {
        if para.is_some() {
            return Err(lugar::SEM_HD.into());
        }
        casa.esquece()?;
        a.sem_hd.store(false, Relaxed);
        a.avisa_telas("");
        return Ok(json!({"foram": 0, "ficaram": [], "sobrou": 0}));
    }
    let para = para.map_or(Ok(a.bib.raiz.clone()), |p| casa.destino(&p))?;
    let diz = |m: &str| *a.progresso.lock().unwrap() = m.into();
    // o som vem primeiro: a cópia espera a música acabar
    let segue = || {
        while a.painel.tocando.load(Relaxed) && !a.cancela.load(Relaxed) {
            diz("Levando as músicas: esperando a música parar");
            std::thread::sleep(Duration::from_millis(200));
        }
        !a.cancela.load(Relaxed)
    };
    diz("Levando as músicas...");
    let m = casa.copia(&para, &segue, &|m| diz(&m))?;
    let (r, aberta) = loop {
        if !segue() {
            return Err("Parei. As músicas continuam onde estavam.".into());
        }
        {
            let _d = a.disco.lock().unwrap();
            let mut g = a.aberta.lock().unwrap();
            let play = a.play.lock().unwrap();
            if !a.tocou_desde(&play, Instant::now()) && !a.ocupada("") {
                let id = g.as_ref().map(|x| x.0.id.clone());
                if id.is_some() {
                    solta(a, &mut g)?;
                }
                break (casa.troca(&m), id);
            }
        }
        diz("Levando as músicas: esperando pararem de mexer na música");
        std::thread::sleep(Duration::from_millis(300));
    };
    let r = r.map(|(foram, ficaram)| {
        diz("Levando as músicas: apagando as cópias antigas");
        let sobrou = m.limpa(&foram);
        json!({"foram": foram.len(), "ficaram": ficaram, "sobrou": sobrou})
    });
    if let Some(id) = aberta {
        let _ = abre_sozinho(a, &id, None);
    }
    a.avisa_telas("");
    r
}

/// O HD das músicas saiu ou voltou? Roda numa thread só dela, porque um disco lento pode prender a leitura.
fn olha_hd(a: &App) {
    // uma leitura que falhou não é um HD desligado
    let tem = a.bib.casa.agora().is_ok() || { std::thread::sleep(Duration::from_millis(300)); a.bib.casa.agora().is_ok() } || a.bib.casa.procura();
    if a.sem_hd.swap(!tem, Relaxed) != tem {
        return;
    }
    if tem {
        {
            // tela que ficou com os repertórios vazios não pode gravar por cima dos certos
            let _r = a.reps.lock().unwrap();
            let _ = a.grava_repertorios(a.repertorios());
        }
        if a.aberta.lock().unwrap().is_none() {
            prepara(a);
        }
    } else {
        let mut g = a.aberta.lock().unwrap();
        let play = a.play.lock().unwrap();
        // os arquivos dela sumiram: ler de novo derrubaria o programa
        if g.is_some() && !a.tocou_desde(&play, Instant::now()) {
            let _ = solta(a, &mut g);
        }
    }
    a.avisa_telas("");
}

/// Tira a música do programa e de todos os repertórios.
fn apaga(a: &App, id: &str) -> R<()> {
    let _um = a.vez()?;
    solta_para_apagar(a, id)?;
    a.bib.apaga(id)?;
    {
        let _f = a.faz_ja();
        let _ = std::fs::remove_dir_all(a.bib.prontas(id));
    }
    let _r = a.reps.lock().unwrap();
    let (rep, mudou, onde) = sem_ela(a, id);
    grava(&a.arq("apagada.json"), json!({"id": id, "listas": onde}).to_string().as_bytes())?;
    if mudou { a.grava_repertorios(rep).map(|_| ()) } else { Ok(()) }
}
fn solta_para_apagar(a: &App, id: &str) -> R<()> {
    let mut g = a.aberta.lock().unwrap();
    if g.as_ref().is_some_and(|x| x.0.id == id) {
        let play = a.play.lock().unwrap();
        if a.tocou_desde(&play, Instant::now()) {
            return Err("Pare a música antes de apagar".into());
        }
        solta(a, &mut g)?;
    }
    Ok(())
}
/// Os repertórios sem a música, se mudaram, e em que lugar de cada um ela estava.
fn sem_ela(a: &App, id: &str) -> (Value, bool, Vec<Value>) {
    let mut rep = a.le("repertorios.json");
    let (mut mudou, mut onde) = (false, vec![]);
    for l in rep["listas"].as_array_mut().into_iter().flatten() {
        if let Some(ids) = l["ids"].as_array() {
            let n = ids.len();
            onde.extend(ids.iter().position(|x| x == id).map(|i| json!([l["nome"], i])));
            let ids = l["ids"].as_array_mut().unwrap();
            ids.retain(|x| x != id);
            mudou |= ids.len() != n;
        }
    }
    (rep, mudou, onde)
}

/// Apaga tudo da música, sem volta: os áudios originais, as cópias, a configuração e o que foi para a biblioteca.
fn apaga_tudo(a: &App, id: &str, palavra: &str, conta: &str) -> R<Value> {
    if palavra.trim() != sumico::PALAVRA {
        return Err(format!("Para apagar tudo, escreva {}", sumico::PALAVRA));
    }
    let _um = a.vez()?;
    let f = a.bib.ficha(id)?;
    solta_para_apagar(a, id)?;
    // ninguém prepara áudio dela enquanto some
    let _f = a.faz_ja();
    *a.progresso.lock().unwrap() = "Apagando tudo da música".into();
    let bytes = sumico::originais(a, &f, conta)?;
    a.bib.apaga_de_vez(id)?;
    let _ = std::fs::remove_dir_all(a.bib.prontas(id));
    sumico::apagadas(a, &f);
    let guardou = nuvem::esquece(a, &f);
    let _r = a.reps.lock().unwrap();
    let (rep, mudou, _) = sem_ela(a, id);
    if mudou {
        a.grava_repertorios(rep)?;
    }
    guardou?;
    Ok(json!({"bytes": bytes}))
}

/// Traz de volta a última música apagada, no lugar em que estava em cada repertório.
fn desapaga(a: &App, id: &str) -> R<Value> {
    let _um = a.vez()?;
    let f = a.bib.volta(id)?;
    let onde = a.le("apagada.json");
    let _r = a.reps.lock().unwrap();
    let mut rep = a.repertorios();
    for x in onde["listas"].as_array().into_iter().flatten().filter(|_| onde["id"] == id) {
        let l = rep["listas"].as_array_mut().into_iter().flatten().find(|l| l["nome"] == x[0]);
        if let Some(ids) = l.and_then(|l| l["ids"].as_array_mut()).filter(|v| v.iter().all(|y| y != id)) {
            ids.insert((x[1].as_u64().unwrap_or(0) as usize).min(ids.len()), json!(id));
        }
    }
    a.grava_repertorios(rep)?;
    Ok(resumo(&f))
}

/// O repertório de onde a pessoa abriu: é nele que a próxima música é procurada. "" = todas.
/// Não muda a versão: ninguém que esteja editando perde o que fez.
fn poe_atual(a: &App, lista: &str) -> R<()> {
    let _r = a.reps.lock().unwrap();
    let mut r = a.repertorios();
    let k = r["listas"].as_array().into_iter().flatten().position(|l| l["nome"] == lista);
    let antes = (r["atual"].clone(), r["deTodas"].clone());
    match k {
        Some(k) => (r["atual"], r["deTodas"]) = (json!(k), json!(false)),
        None if lista.is_empty() => r["deTodas"] = json!(true),
        None => return Ok(()),
    }
    if (&r["atual"], &r["deTodas"]) == (&antes.0, &antes.1) {
        return Ok(());
    }
    grava(&a.arq("repertorios.json"), &serde_json::to_vec(&r).unwrap())
}
/// As músicas na ordem de tocar.
fn seguidas(a: &App) -> Vec<String> {
    let todas: Vec<String> = a.bib.todas().into_iter().map(|f| f.id).collect();
    let r = a.repertorios();
    if r["deTodas"] == true {
        return todas;
    }
    let k = r["atual"].as_u64().unwrap_or(0) as usize;
    r["listas"][k]["ids"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).filter(|i| todas.iter().any(|t| t == i)).map(str::to_string).collect()
}

/// Volumes, mudos e click como a tela poria. Para quando o programa abre a música sem nenhuma tela.
fn poe_canais(a: &App, f: &Ficha) {
    let (p, aj) = (&a.painel, a.le("ajustes.json"));
    let n = |k: &str, d: f64| aj[k].as_f64().unwrap_or(d) as f32;
    let poe = |i: usize, vol: f32, ganho: f32, calado: bool, lado: f32| {
        p.vol[i].store(vol.clamp(0.0, 1.0).to_bits(), Relaxed);
        p.ganho[i].store(10f32.powf(ganho.clamp(0.0, 10.0) / 20.0).to_bits(), Relaxed);
        p.calado[i].store(calado, Relaxed);
        p.lado[i].store(lado.clamp(-1.0, 1.0).to_bits(), Relaxed);
    };
    for (i, x) in f.faixas.iter().enumerate().take(GUIA) {
        poe(i, x.vol, x.ganho, x.mudo, x.lado);
    }
    match f.faixas.iter().find(|x| x.guia == Some(true) && !f.guia_app) {
        Some(x) => poe(GUIA, x.vol, x.ganho, x.mudo, x.lado),
        None => poe(GUIA, n("guiaVol", 0.8), n("guiaGanho", 0.0), aj["guiaMudo"] == true, n("guiaLado", 0.0)),
    }
    poe(PAD, n("padVol", 0.6), n("padGanho", 0.0), aj["padMudo"] == true, n("padLado", 0.0));
    let click = |x: &&biblioteca::FaixaInfo| projeto::sem_acento(&x.nome).split(|c: char| !c.is_alphanumeric()).any(|w| w.contains("click") || w.contains("clique") || w.contains("metron") || w == "clk" || w == "clic");
    let on = match f.faixas.iter().find(click).filter(|_| f.click_passo == 0.0) {
        // o click da própria música: o do programa só serve para a contagem
        Some(x) => {
            poe(CLICK, n("clickVol", 0.8), 0.0, false, 0.0);
            p.click.store(false, Relaxed);
            !x.mudo
        }
        None => {
            // a música que escolheu o click do app tem o liga e desliga dela: não acende o click nas outras
            let on = if f.click_passo > 0.0 { aj["clickMudo"] != true } else { aj["click"] == true };
            poe(CLICK, n("clickVol", 0.8), n("clickGanho", 0.0), !on, n("clickLado", 0.0));
            p.click.store(on, Relaxed);
            on
        }
    };
    p.click_conta.store(on, Relaxed);
    p.mestre.store(geral(&aj).to_bits(), Relaxed);
}
/// O volume geral que vale agora: MUTE ALL cala tudo e DIM abaixa 15 dB, sem mexer no fader. A mesma conta está em `tela.js`.
fn geral(aj: &Value) -> f32 {
    let v = aj["mestre"].as_f64().unwrap_or(0.8).clamp(0.0, 1.0) as f32;
    if aj["mudoGeral"] == true {
        0.0
    } else if aj["dim"] == true {
        v * 0.42
    } else {
        v
    }
}
/// O programa nunca abre com o geral ou o pad calados: quem calou pode não estar mais ali.
fn solta_geral(raiz: &Path) {
    let p = raiz.join("ajustes.json");
    let Some(mut v) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return };
    if ["mudoGeral", "dim", "padMudo"].iter().any(|k| v[*k] == true) {
        (v["mudoGeral"], v["dim"], v["padMudo"]) = (json!(false), json!(false), json!(false));
        let _ = grava(&p, &serde_json::to_vec(&v).unwrap());
    }
}
fn abre_sozinho(a: &App, id: &str, antes: Option<&str>) -> R<()> {
    abre_se(a, id, Some(antes))?;
    if let Some((f, _)) = a.aberta.lock().unwrap().as_ref() {
        poe_canais(a, f);
    }
    a.avisa_telas("");
    Ok(())
}
/// Ao ligar: a música de antes de reiniciar ou a primeira do repertório, parada. Não depende da janela.
fn prepara(a: &App) {
    if a.sem_hd.load(Relaxed) {
        return; // `olha_hd` chama de novo quando o HD aparecer
    }
    refaz_pedidos(a);
    let volta = a.le("volta.json")["id"].as_str().map(str::to_string);
    let _ = std::fs::remove_file(a.arq("volta.json"));
    for id in volta.into_iter().chain(seguidas(a)).take(5) {
        // alguém já abriu uma pela web: fica a dela
        if a.aberta.lock().unwrap().is_some() || abre_sozinho(a, &id, None).is_ok() {
            return;
        }
    }
}
/// Quando a música acaba sozinha, deixa a próxima do repertório pronta.
fn vai_para_a_proxima(a: &App) {
    let id = a.aberta.lock().unwrap().as_ref().map(|x| x.0.id.clone());
    let (parou, quando) = *a.mandou.lock().unwrap();
    if parou || quando.elapsed() < Duration::from_millis(1500) || a.painel.tocando.load(Relaxed) || a.painel.pos.load(Relaxed) != 0 || a.ocupada("") || a.importando.load(Relaxed) || a.le("ajustes.json")["proxima"] != true {
        return;
    }
    let v = seguidas(a);
    if let Some(n) = v.iter().position(|x| Some(x) == id.as_ref()).and_then(|i| v.get(i + 1)) {
        let _ = abre_sozinho(a, n, id.as_deref());
    }
}

fn sem_zip(caminhos: &[String]) -> R<()> {
    let Some(z) = caminhos.iter().map(Path::new).find(|c| compacto::e_zip(c)) else { return Ok(()) };
    let n = z.file_name().unwrap_or_default().to_string_lossy();
    Err(if compacto::ligado() { format!("{n} entra como música nova, em Procurar música") } else { format!("Extraia o {n} no computador e escolha a pasta que sair dele") })
}
fn abre_zip(a: &App, z: &Path) -> R<compacto::Aberto> {
    compacto::abre(&a.bib.raiz, z, &compacto::LIMITES, &a.cancela, &|| a.painel.tocando.load(Relaxed), &|m| *a.progresso.lock().unwrap() = m)
}

fn importa(a: &App, caminhos: Vec<String>) -> R<Value> {
    if !compacto::ligado() {
        sem_zip(&caminhos)?;
    }
    let caminhos = a.nomes_certos(caminhos)?;
    let _um = a.vez()?;
    a.cancela.store(false, Relaxed);
    let mut v = vec![];
    let r = pastas(caminhos).iter().try_for_each(|c| {
        let aviso = |m| *a.progresso.lock().unwrap() = m;
        if compacto::e_zip(c) && c.is_file() {
            if a.painel.tocando.load(Relaxed) {
                return Err(TOCANDO.to_string());
            }
            let z = abre_zip(a, c)?;
            for (p, arqs) in &z.musicas {
                let f = a.bib.importa_uma(p, arqs.clone(), Some((c, &z)), &aviso)?;
                v.push(resumo(&sugere(a, &f)));
            }
        } else {
            let mut achadas = vec![];
            biblioteca::procura(c, 3, true, usize::MAX, &mut achadas);
            if achadas.is_empty() {
                return Err("Não achei arquivos de áudio nessa pasta".into());
            }
            for (p, arqs) in achadas {
                let f = a.bib.importa_uma(&p, arqs, None, &aviso)?;
                v.push(resumo(&sugere(a, &f)));
            }
        }
        Ok(())
    });
    if r.is_err() && !v.is_empty() {
        a.avisa_telas(""); // as que entraram antes do erro precisam aparecer
    }
    r.map(|_| json!(v))
}

/// Pedida por outro aparelho: responde logo e trabalha em outra thread, mesmo que a tela dele apague.
fn importa_da_rede(a: &Arc<App>, caminhos: Vec<String>, lista: Option<String>) -> R<Value> {
    if !compacto::ligado() {
        sem_zip(&caminhos)?;
    }
    let tocando = |a: &App| if a.painel.tocando.load(Relaxed) { Err("Espere a música parar".to_string()) } else { Ok(()) };
    tocando(a)?;
    let vez = a.vez()?;
    a.cancela.store(false, Relaxed);
    if caminhos.is_empty() || caminhos.len() > 100 {
        return Err("Escolha as pastas das músicas".into());
    }
    if lista.as_ref().is_some_and(|l| !a.repertorios()["listas"].as_array().into_iter().flatten().any(|x| x["nome"] == l.as_str())) {
        return Err("Esse repertório não existe mais".into());
    }
    *a.progresso.lock().unwrap() = "Olhando as pastas...".into();
    let v = explorador::musicas(&a.leituras, &a.lugares(), &caminhos, 10)?;
    tocando(a)?;
    let quantas = v.len();
    let n = a.importou.lock().unwrap().as_ref().and_then(|x| x["n"].as_u64()).unwrap_or(0) + 1;
    let a = a.clone();
    std::thread::spawn(move || {
        let (mut nomes, mut ids, mut erros) = (vec![], vec![], vec![]);
        let mut fila: std::collections::VecDeque<(PathBuf, Vec<PathBuf>, Option<(PathBuf, Arc<compacto::Aberto>)>)> = v.into_iter().map(|(p, arqs)| (p, arqs, None)).collect();
        // `z` segura a pasta provisória do zip até a última música dele entrar
        while let Some((p, arqs, z)) = fila.pop_front() {
            // o som vem primeiro: não disputa o processador com a música que toca
            while a.painel.tocando.load(Relaxed) && !a.cancela.load(Relaxed) {
                *a.progresso.lock().unwrap() = "Esperando a música parar".into();
                std::thread::sleep(Duration::from_millis(200));
            }
            if a.cancela.load(Relaxed) {
                erros.push(compacto::CANCELADA.to_string());
                break;
            }
            let pasta = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            if compacto::e_zip(&p) && arqs.is_empty() {
                match abre_zip(&a, &p) {
                    Ok(z) => {
                        let (zip, z) = (p, Arc::new(z));
                        for (p, arqs) in z.musicas.iter().rev() {
                            fila.push_front((p.clone(), arqs.clone(), Some((zip.clone(), z.clone()))));
                        }
                    }
                    Err(m) => {
                        erros.push(m);
                        if a.cancela.load(Relaxed) {
                            break;
                        }
                    }
                }
                continue;
            }
            // um áudio estragado não pode derrubar a importação calada
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| a.bib.importa_uma(&p, arqs, z.as_ref().map(|z| (z.0.as_path(), &*z.1)), &|m| *a.progresso.lock().unwrap() = m)));
            match r.unwrap_or(Err("não consegui ler os áudios".into())) {
                Ok(f) => {
                    sugere(&a, &f);
                    if let Some(Err(m)) = lista.as_ref().map(|l| poe_no_repertorio(&a, l, &f.id)) {
                        erros.push(format!("{}: {m}", f.nome));
                    }
                    ids.push(f.id);
                    nomes.push(f.nome);
                    a.avisa_telas("");
                }
                Err(m) => erros.push(format!("{pasta}: {m}")),
            }
        }
        drop(fila);
        *a.importou.lock().unwrap() = Some(json!({"n": n, "ok": erros.is_empty(), "erro": erros.join(". "), "nomes": nomes, "ids": ids}));
        drop(vez);
    });
    Ok(json!({"comecou": true, "n": n, "musicas": quantas}))
}

fn poe_no_repertorio(a: &App, lista: &str, id: &str) -> R<()> {
    let _r = a.reps.lock().unwrap();
    let mut rep = a.repertorios();
    let l = rep["listas"].as_array_mut().into_iter().flatten().find(|x| x["nome"] == lista).ok_or("entrou, mas o repertório não existe mais")?;
    match l["ids"].as_array_mut() {
        Some(v) if v.iter().any(|x| x == id) => return Ok(()),
        Some(v) => v.push(json!(id)),
        None => l["ids"] = json!([id]),
    }
    a.grava_repertorios(rep).map(|_| ())
}

fn salva_repertorios(a: &App, mut v: Value, base: Option<u64>, local: bool) -> R<Value> {
    if !v["listas"].as_array().is_some_and(|l| l.iter().all(|x| x["nome"].is_string() && x["ids"].is_array())) {
        return Err("Repertório inválido".into());
    }
    if a.sem_hd.load(Relaxed) {
        // sem as músicas à vista, a tela mandaria as listas vazias
        return Err(lugar::SEM_HD.into());
    }
    let _r = a.reps.lock().unwrap();
    let antes = a.repertorios();
    if base.is_some_and(|b| antes["versao"] != b) {
        return Err("O repertório mudou em outra tela".into());
    }
    if !local {
        // qual está aberto no computador é escolha do computador
        let i = antes["atual"].as_u64().unwrap_or(0) as usize;
        let nome = &antes["listas"][i]["nome"];
        let l = v["listas"].as_array().unwrap();
        let mesmo = |j: usize| l.get(j).is_some_and(|x| x["nome"] == *nome);
        let j = if mesmo(i) { i } else { (0..l.len()).find(|j| mesmo(*j)).unwrap_or(i.min(l.len().saturating_sub(1))) };
        v["atual"] = json!(j);
        match antes.get("deTodas") {
            Some(x) => v["deTodas"] = x.clone(),
            None => drop(v.as_object_mut().map(|o| o.remove("deTodas"))),
        }
    }
    for l in v["listas"].as_array_mut().into_iter().flatten() {
        // só uma data de verdade: é ela que decide o que se apaga
        let certa = l["data"].as_str().is_some_and(e_dia);
        if !certa {
            l.as_object_mut().map(|o| o.remove("data"));
        }
    }
    a.olha_agenda.store(true, Relaxed);
    a.grava_repertorios(v).map(|n| json!({"versao": n}))
}

#[derive(serde::Deserialize)]
struct CifraNova {
    id: String,
    /// qual cifra da música; 0 = a primeira
    #[serde(default)]
    qual: u32,
    texto: String,
    #[serde(default)]
    tom: String,
    #[serde(default)]
    capo: i64,
    #[serde(default)]
    marcas: Vec<cifra::Marca>,
    #[serde(default)]
    apertada: bool,
    #[serde(default)]
    dividida: bool,
    /// não mexer nos acordes; sem valor = fica como está
    fixa: Option<bool>,
    /// sem valor = os que já existem, nas linhas que continuam iguais
    trechos: Option<Vec<cifra::Trecho>>,
    /// velocidade da música quando a tela marcou
    veloc: Option<f64>,
    /// versão que a tela tinha
    versao: Option<u64>,
    /// texto de uma foto: a cifra que havia fica guardada para desfazer
    #[serde(default)]
    guarda: bool,
}

/// Guarda a cifra sem recarregar o som nem gravar a edição de partes que ainda não foi salva.
fn salva_cifra(a: &App, c: CifraNova) -> R<Value> {
    if c.texto.len() > cifra::MAIOR {
        return Err("Essa cifra é grande demais".into());
    }
    if !(0..=11).contains(&c.capo) {
        return Err("O capotraste vai até a casa 11".into());
    }
    let tom = if c.tom.trim().is_empty() { String::new() } else { projeto::tom(&c.tom).ok_or("Tom da cifra inválido")? };
    let texto = cifra::limpa(&c.texto);
    let linhas = cifra::le(&texto).linhas;
    let certas: std::collections::HashSet<usize> = linhas.iter().map(|l| l.i).collect();
    let mut marcas = c.marcas;
    marcas.retain(|m| certas.contains(&m.linha));
    marcas.sort_by_key(|m| m.ini);
    marcas.truncate(5000);
    let n = grava_cifra(a, &c.id, c.qual, |f| {
        mesma_versao(f, c.versao)?;
        let r = c.veloc.filter(|v| (0.1..=10.0).contains(v)).map_or(1.0, |v| v / f.veloc);
        marcas.iter_mut().for_each(|x| x.ini = ((x.ini as f64 * r).round() as i64).clamp(0, f.duracao));
        marcas.dedup_by_key(|x| x.ini);
        let trechos = trechos_certos(c.trechos.unwrap_or_else(|| leva_trechos(&f.cifra, &texto, &certas)), &certas);
        if c.guarda && !f.cifra.texto.trim().is_empty() {
            f.cifra_antes = Some(f.cifra.clone());
        }
        let fixa = c.fixa.unwrap_or(f.cifra.fixa) && !texto.trim().is_empty();
        f.cifra = cifra::Cifra { fixa, texto, tom, capo: c.capo as u8, apertada: c.apertada && !marcas.is_empty(), dividida: c.dividida && !trechos.is_empty(), marcas, trechos, versao: f.cifra.versao + 1 };
        if !f.cifra.texto.trim().is_empty() && f.cifra_sugere.as_deref() == Some("pendente") {
            f.cifra_sugere = Some("feita".into()); // a pessoa pôs a dela: não há mais o que perguntar
        }
        Ok(())
    })?;
    a.pedidos.lock().unwrap().retain(|x| x.id != n.id || n.cifra_sugere.as_deref() == Some("pendente"));
    Ok(mostra_cifra(&n, c.qual))
}
/// A cifra pedida e a lista com todas as da música.
fn mostra_cifra(f: &Ficha, qual: u32) -> Value {
    let uma = |q: u32, nome: &str, c: &cifra::Cifra, desfaz: bool| json!({"qual": q, "nome": nome, "cifra": c, "cifraLinhas": cifra::le(&c.texto).linhas, "cifraDesfaz": desfaz});
    let todas: Vec<Value> = std::iter::once(uma(0, &f.cifra_nome, &f.cifra, f.cifra_antes.is_some())).chain(f.outras.iter().map(|o| uma(o.qual, &o.nome, &o.cifra, o.antes.is_some()))).collect();
    let x = todas.iter().find(|x| x["qual"] == qual).unwrap_or(&todas[0]);
    json!({"qual": x["qual"], "cifra": x["cifra"], "cifraLinhas": x["cifraLinhas"], "cifraDesfaz": x["cifraDesfaz"], "cifraV": f.cifras_versao(), "cifras": todas})
}
#[derive(serde::Deserialize)]
struct MexeCifras {
    id: String,
    /// "cria", "nome" ou "tira"
    acao: String,
    #[serde(default)]
    qual: u32,
    #[serde(default)]
    nome: String,
    versao: Option<u64>,
}
/// Cria, muda o nome ou apaga uma das cifras da música.
fn mexe_cifras(a: &App, c: MexeCifras) -> R<Value> {
    let nome = cifra::nome_certo(&c.nome);
    let mut qual = c.qual;
    let n = grava_ficha(a, &c.id, |f| {
        if c.acao != "tira" {
            let igual = |x: &str| projeto::sem_acento(x).eq_ignore_ascii_case(&projeto::sem_acento(&nome));
            if nome.is_empty() {
                return Err("Escreva o nome do instrumento".into());
            }
            let outra = |q: u32| c.acao == "cria" || q != c.qual;
            if (outra(0) && igual(&f.cifra_nome)) || f.outras.iter().any(|o| outra(o.qual) && igual(&o.nome)) {
                return Err(format!("Esta música já tem uma cifra com o nome {nome}"));
            }
        }
        match c.acao.as_str() {
            "cria" => {
                if f.outras.len() + 1 >= cifra::QUANTAS {
                    return Err(format!("Cabem até {} cifras por música", cifra::QUANTAS));
                }
                qual = f.outras.iter().map(|o| o.qual).max().unwrap_or(0) + 1;
                // o número pode ter sido de uma apagada: a versão mais alta não deixa uma tela atrasada gravar nesta
                let versao = f.cifras_mut().map(|c| c.versao).max().unwrap_or(0) + 1;
                f.outras.push(cifra::Outra { qual, nome, cifra: cifra::Cifra { versao, ..Default::default() }, antes: None });
                Ok(())
            }
            "nome" if c.qual == 0 => {
                f.cifra_nome = nome;
                Ok(())
            }
            "nome" => f.outras.iter_mut().find(|o| o.qual == c.qual).map(|o| o.nome = nome).ok_or("Essa cifra foi apagada em outra tela".into()),
            "tira" => {
                f.na_cifra(c.qual, |f| mesma_versao(f, c.versao))?;
                if c.qual == 0 {
                    if f.outras.is_empty() {
                        return Err("Esta é a única cifra da música".into());
                    }
                    // a seguinte passa a ser a primeira
                    let versao = f.cifras_mut().map(|c| c.versao).max().unwrap_or(0) + 1;
                    let o = f.outras.remove(0);
                    (f.cifra, f.cifra_antes, f.cifra_nome) = (cifra::Cifra { versao, ..o.cifra }, o.antes, o.nome);
                } else {
                    f.outras.retain(|o| o.qual != c.qual);
                }
                qual = 0;
                Ok(())
            }
            _ => Err("Pedido inválido".into()),
        }
    })?;
    Ok(mostra_cifra(&n, qual))
}
/// `grava_ficha` com a cifra `qual` no lugar da primeira.
fn grava_cifra(a: &App, id: &str, qual: u32, muda: impl FnOnce(&mut Ficha) -> R<()>) -> R<Ficha> {
    grava_ficha(a, id, |f| f.na_cifra(qual, muda))
}
fn mesma_versao(f: &Ficha, v: Option<u64>) -> R<()> {
    if v.is_some_and(|v| v != f.cifra.versao) { Err("Outra pessoa mudou a cifra".into()) } else { Ok(()) }
}
fn trechos_certos(mut v: Vec<cifra::Trecho>, certas: &std::collections::HashSet<usize>) -> Vec<cifra::Trecho> {
    v.iter_mut().for_each(|t| t.parte = t.parte.trim().chars().take(40).collect());
    v.retain(|t| certas.contains(&t.linha));
    // a mesma linha pode servir a duas partes: Refrão 1 e Refrão 3 com a mesma letra
    v.sort_by_key(|t| t.linha);
    let mut ja = std::collections::HashSet::new();
    v.retain(|t| ja.insert((t.linha, t.parte.clone())));
    v.truncate(200);
    v
}
/// Trechos seguem o texto novo. Se a primeira linha de um sumiu, ele começa na próxima dele que ficou.
fn leva_trechos(antes: &cifra::Cifra, texto: &str, certas: &std::collections::HashSet<usize>) -> Vec<cifra::Trecho> {
    if antes.trechos.is_empty() {
        return vec![];
    }
    let m = cifra::linhas_que_ficam(&antes.texto, texto);
    let total = antes.texto.split('\n').count();
    antes.trechos.iter().filter_map(|t| {
        let fim = antes.trechos.iter().map(|x| x.linha).filter(|l| *l > t.linha).min().unwrap_or(total);
        let linha = (t.linha..fim).filter_map(|l| m.get(&l)).find(|l| certas.contains(l))?;
        Some(cifra::Trecho { linha: *linha, parte: t.parte.clone() })
    }).collect()
}

const CONFIG_RUIM: &str = "Esse arquivo de configuração está estragado";
const CONFIG_ANTES: &str = "config_antes.json";

/// As configurações das músicas pedidas; lista vazia = de todas que têm alguma.
fn config_tira(a: &App, ids: Vec<String>) -> R<Value> {
    let fichas = if ids.is_empty() { a.bib.todas() } else { ids.iter().map(|i| a.bib.ficha(i)).collect::<R<Vec<_>>>()? };
    let v: Vec<config::Item> = fichas.iter().map(config::tira).filter(|i| !i.vazio()).collect();
    if v.is_empty() {
        return Err(if ids.is_empty() { "Nenhuma música tem partes, guias ou cifra para exportar" } else { "Essa música ainda não tem partes, guias nem cifra para exportar" }.into());
    }
    Ok(json!({"multitrack": config::FORMATO, "versao": env!("CARGO_PKG_VERSION"), "musicas": v}))
}
/// Troca a configuração de uma música, aberta ou não. `mexe` recebe a ficha; devolve o que a tela precisa saber.
fn config_troca(a: &App, id: &str, mexe: impl FnOnce(&mut Ficha) -> R<Value>) -> R<Value> {
    let _um = a.vez()?;
    let _d = a.disco.lock().unwrap();
    let mut g = a.aberta.lock().unwrap();
    let mut aberta = g.as_mut().filter(|x| x.0.id == id);
    if aberta.is_some() && a.tocou_desde(&*a.play.lock().unwrap(), Instant::now()) {
        return Err(TOCANDO.into());
    }
    let mut n = aberta.as_ref().map_or_else(|| a.bib.ficha(id), |x| Ok(x.0.clone()))?;
    let cortes = |f: &Ficha| f.faixas.iter().map(|x| x.corte).collect::<Vec<_>>();
    let antes = cortes(&n);
    let mut r = mexe(&mut n)?;
    if cortes(&n) != antes {
        a.bib.desenha(&mut n)?;
    }
    a.bib.salva(&n)?;
    if let Some(x) = aberta.as_mut() {
        a.carrega(&n, x.1.clone(), false)?;
        x.0 = n.clone();
    }
    drop(g);
    a.pedidos.lock().unwrap().retain(|x| x.id != n.id || n.cifra_sugere.as_deref() == Some("pendente"));
    r["musica"] = resumo(&n);
    Ok(r)
}
fn config_usa(a: &App, id: &str, i: &config::Item, quais: config::Quais) -> R<Value> {
    config_troca(a, id, |f| {
        let antes = f.clone();
        let q = config::poe(i, f, quais);
        if q == config::Quais::default() {
            return Err("Nada desse arquivo serve para essa gravação".into());
        }
        // para o Desfazer
        grava(&a.bib.pasta(id)?.join(CONFIG_ANTES), &serde_json::to_vec(&json!({"ficha": antes, "quais": q})).map_err(|e| e.to_string())?)?;
        Ok(json!({"quais": q}))
    })
}
fn config_desfaz(a: &App, id: &str) -> R<Value> {
    let p = a.bib.pasta(id)?.join(CONFIG_ANTES);
    let mut v: Value = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or("Não há o que desfazer")?;
    let ruim = |_| "Não há o que desfazer".to_string();
    let (antes, q) = (serde_json::from_value(v["ficha"].take()).map_err(ruim)?, serde_json::from_value(v["quais"].take()).map_err(ruim)?);
    let r = config_troca(a, id, |f| config::volta(antes, f, q).map(|_| json!({})))?;
    let _ = std::fs::remove_file(p);
    Ok(r)
}

/// Muda só a parte da cifra na ficha, aberta ou não, sem recarregar o som nem gravar a edição de partes não salva.
/// Grava com `aberta` solta: o disco pode demorar e as telas continuam. Quem grava a ficha espera em `disco`.
fn grava_ficha(a: &App, id: &str, muda: impl FnOnce(&mut Ficha) -> R<()>) -> R<Ficha> {
    let _d = a.disco.lock().unwrap();
    let aberta = a.aberta.lock().unwrap().as_ref().filter(|x| x.0.id == id).map(|x| x.0.clone());
    let mut n = aberta.map_or_else(|| a.bib.ficha(id), Ok)?;
    muda(&mut n)?;
    a.bib.salva(&n)?;
    let leva = |f: &mut Ficha| (f.cifra, f.cifra_antes, f.cifra_sugere, f.cifra_nome, f.outras) = (n.cifra.clone(), n.cifra_antes.clone(), n.cifra_sugere.clone(), n.cifra_nome.clone(), n.outras.clone());
    let mut g = a.aberta.lock().unwrap();
    if let Some((f, _)) = g.as_mut().filter(|x| x.0.id == id) {
        leva(f);
        if let Some(p) = a.previa.lock().unwrap().as_mut().filter(|p| p.id == id) {
            leva(p);
        }
    }
    drop(g);
    Ok(n)
}

fn a_pasta(a: &App) -> R<Arc<pasta::Pasta>> {
    a.pasta.lock().unwrap().clone().ok_or("Escolha primeiro a pasta de cifras em PDF, em Ajustes".into())
}
fn pasta_info(a: &App) -> Value {
    a.pasta.lock().unwrap().as_ref().map_or(Value::Null, |p| p.info())
}
fn com_previa((nota, p): (u32, &pasta::Pagina)) -> Value {
    let mut v = p.mostra();
    v["nota"] = json!(nota);
    v["previa"] = json!(p.texto.lines().take(12).collect::<Vec<_>>().join("\n"));
    v
}
/// Música que acabou de entrar: se a pasta tem uma cifra parecida, deixa a pergunta pronta.
fn sugere(a: &App, f: &Ficha) -> Ficha {
    let Some(p) = a.pasta.lock().unwrap().clone() else { return f.clone() };
    let Some((_, x)) = p.procura(&f.nome).into_iter().next().filter(|_| !f.tem_cifra()) else { return f.clone() };
    let Ok(n) = grava_ficha(a, &f.id, |f| {
        f.cifra_sugere = Some("pendente".into());
        Ok(())
    }) else { return f.clone() };
    a.pedidos.lock().unwrap().push(Pedido { id: n.id.clone(), nome: n.nome.clone(), pagina: x.pagina, titulo: x.titulo.clone() });
    n
}
/// Ao abrir, com pasta nova ou com nome trocado: quem ainda espera resposta e a melhor sugestão para cada um.
fn refaz_pedidos(a: &App) {
    let p = a.pasta.lock().unwrap().clone();
    let v = a.bib.todas().into_iter().filter(|f| f.cifra_sugere.as_deref() == Some("pendente")).filter_map(|f| {
        let (_, x) = p.as_ref()?.procura(&f.nome).into_iter().next()?;
        Some(Pedido { id: f.id, nome: f.nome, pagina: x.pagina, titulo: x.titulo.clone() })
    }).collect();
    *a.pedidos.lock().unwrap() = v;
}
fn responde_pasta(a: &App, id: &str, resposta: &str) -> R<()> {
    match resposta {
        "depois" => {
            a.depois.lock().unwrap().insert(id.into());
        }
        "recusada" => {
            grava_ficha(a, id, |f| {
                // outra tela pode ter dito "É esta" antes
                if f.cifra_sugere.as_deref() == Some("pendente") {
                    f.cifra_sugere = Some("recusada".into());
                }
                Ok(())
            })?;
            a.pedidos.lock().unwrap().retain(|x| x.id != id);
        }
        _ => return Err("resposta inválida".into()),
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct UsaPagina {
    id: String,
    #[serde(default)]
    qual: u32,
    pagina: usize,
    versao: Option<u64>,
    #[serde(default)]
    trocar: bool,
    /// o texto de antes com a página no fim, para medley
    texto: Option<String>,
    trechos: Option<Vec<cifra::Trecho>>,
    /// quando a folha e os acordes não concordam, a pessoa diz
    tom: Option<String>,
    capo: Option<u8>,
}
/// "É esta": põe a página da pasta na música. A cifra que havia fica guardada para desfazer.
fn usa_pagina(a: &App, u: UsaPagina) -> R<Value> {
    let pasta = a_pasta(a)?;
    let p = pasta.pagina(u.pagina)?;
    let texto = cifra::limpa(u.texto.as_deref().unwrap_or(&p.texto));
    if texto.len() > cifra::MAIOR || texto.trim().is_empty() {
        return Err("Essa cifra é grande demais".into());
    }
    let tom = u.tom.as_deref().filter(|t| !t.trim().is_empty()).map(|t| projeto::tom(t).ok_or("Tom da cifra inválido")).transpose()?;
    if u.capo.is_some_and(|c| c > 11) {
        return Err("O capotraste vai até a casa 11".into());
    }
    let certas = cifra::le(&texto).linhas.iter().map(|l| l.i).collect();
    let n = grava_cifra(a, &u.id, u.qual, |f| {
        mesma_versao(f, u.versao)?;
        let tinha = !f.cifra.texto.trim().is_empty();
        let junta = u.texto.is_some() && tinha;
        if tinha && !u.trocar && !junta {
            return Err("Essa música já tem uma cifra".into());
        }
        // juntar mantém o tom e o capotraste de quem já estava, e as marcas das linhas que ficaram
        let (tom_, capo) = if junta { (f.cifra.tom.clone(), f.cifra.capo) } else { (p.escrito().0, p.capo) };
        let marcas = if junta {
            let m = cifra::linhas_que_ficam(&f.cifra.texto, &texto);
            f.cifra.marcas.iter().filter_map(|x| Some(cifra::Marca { ini: x.ini, linha: *m.get(&x.linha)? })).collect()
        } else {
            vec![]
        };
        let trechos = u.trechos.unwrap_or_else(|| if junta { leva_trechos(&f.cifra, &texto, &certas) } else { vec![] });
        let nova = cifra::Cifra { fixa: f.cifra.fixa, texto, tom: tom.unwrap_or(tom_), capo: u.capo.unwrap_or(capo), apertada: junta && f.cifra.apertada, dividida: junta && f.cifra.dividida, marcas, trechos: trechos_certos(trechos, &certas), versao: f.cifra.versao + 1 };
        let antes = std::mem::replace(&mut f.cifra, nova);
        f.cifra_antes = tinha.then_some(antes);
        f.cifra_sugere = Some("feita".into());
        Ok(())
    })?;
    a.pedidos.lock().unwrap().retain(|x| x.id != n.id || n.cifra_sugere.as_deref() == Some("pendente"));
    Ok(mostra_cifra(&n, u.qual))
}
/// Chave "Tom de acordo com a cifra": leva a música para o tom em que a cifra soa. A tela chama depois de pôr a cifra.
/// `certo`: a pessoa confirmou o tom que o app achou. `volta`: desfaz, com os semitons de antes.
fn tom_da_cifra(a: &App, id: &str, certo: bool, volta: Option<i32>) -> R<Value> {
    let f = a.ficha_de(id)?;
    if volta.is_none() && a.le("ajustes.json")["tomCifra"] != true {
        return Ok(json!({"como": "desligada"}));
    }
    let conta = |f: &Ficha| pasta::semis_ate(&f.tom, &f.cifra.tom, f.cifra.capo);
    let n = match volta {
        Some(n) => n.clamp(-6, 6),
        None if f.cifra.texto.trim().is_empty() || f.cifra.tom.is_empty() => return Ok(json!({"como": "sem_tom"})),
        None => match conta(&f) {
            None => return Ok(json!({"como": "musica_sem_tom"})),
            // tom que ninguém conferiu: mudar em cima de um palpite errado desafinaria com a banda
            Some(n) if f.tom_incerto && !certo => return Ok(json!({"como": "confira", "de": f.tom, "semis": n})),
            Some(n) => n,
        },
    };
    if n != f.semis || (certo && f.tom_incerto) {
        mexe(a, id, |x| {
            if volta.is_none() && conta(x) != Some(n) {
                return Err("A cifra mudou enquanto isso. Tente de novo".into());
            }
            x.semis = n;
            x.tom_incerto &= !certo;
            Ok(())
        })?;
    }
    let g = a.aberta.lock().unwrap();
    let vista = g.as_ref().filter(|x| x.0.id == id).map(|x| a.vista(&x.0));
    Ok(json!({"como": if n == f.semis { "igual" } else { "mudou" }, "semis": n, "antes": f.semis, "musica": vista}))
}
fn desfaz_cifra(a: &App, id: &str, qual: u32, versao: Option<u64>) -> R<Value> {
    let n = grava_cifra(a, id, qual, |f| {
        mesma_versao(f, versao)?;
        let mut antes = f.cifra_antes.take().ok_or("Não há cifra anterior para voltar")?;
        antes.versao = f.cifra.versao + 1;
        f.cifra_antes = Some(std::mem::replace(&mut f.cifra, antes));
        Ok(())
    })?;
    Ok(mostra_cifra(&n, qual))
}

/// Recebe o PDF das cifras (da rede ou do disco) e refaz o índice. Um por vez.
fn nova_pasta(a: &App, de: &mut dyn std::io::Read, nome: &str) -> R<Value> {
    if a.painel.tocando.load(Relaxed) {
        return Err(TOCANDO.into());
    }
    let _um = a.vez()?;
    let diz = |m: String| *a.progresso.lock().unwrap() = m;
    diz("Recebendo a pasta de cifras...".into());
    let dir = a.arq("cifras");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let chegou = dir.join("chegando.pdf");
    let r = pasta::recebe(de, &chegou, Duration::from_secs(300), &|n| diz(format!("Recebendo a pasta de cifras: {:.1} MB", n as f64 / 1e6))).and_then(|_| {
        diz("Lendo as cifras do PDF...".into());
        pasta::guarda(&dir, &chegou, nome)
    });
    let _ = std::fs::remove_file(&chegou);
    *a.pasta.lock().unwrap() = Some(Arc::new(r?));
    refaz_pedidos(a);
    Ok(pasta_info(a))
}

/// Lê a foto de uma cifra. Só devolve o texto: quem põe na música é a pessoa, depois de conferir.
fn le_foto(a: &App, de: &mut dyn std::io::Read) -> R<Value> {
    if a.painel.tocando.load(Relaxed) {
        return Err(TOCANDO.into());
    }
    let _um = a.vez()?;
    let r = foto::recebe(&a.bib.raiz, de, &|m| *a.progresso.lock().unwrap() = m);
    a.progresso.lock().unwrap().clear();
    r
}

/// Uma cifra avulsa em PDF. Com letras, é o texto do próprio PDF; escaneada, passa pelo leitor de fotos.
fn le_pdf(a: &App, de: &mut dyn std::io::Read) -> R<Value> {
    if a.painel.tocando.load(Relaxed) {
        return Err(TOCANDO.into());
    }
    let _um = a.vez()?;
    let diz = |m: String| *a.progresso.lock().unwrap() = m;
    let dir = a.arq("cifra-chegando");
    let _ = std::fs::remove_dir_all(&dir); // sobra de quando o programa fechou no meio
    let r = (|| {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let pdf = dir.join("cifra.pdf");
        pasta::recebe(de, &pdf, Duration::from_secs(300), &|_| {})?;
        diz("Lendo o PDF...".into());
        match pasta::avulsa(&pdf, &dir)? {
            Ok(v) => Ok(v),
            // a tela oferece baixar o leitor e manda de novo
            Err(_) if !foto::tem() => Ok(json!({"precisaLeitor": true})),
            Err(folhas) => foto::le_folhas(&folhas, &dir, &diz),
        }
    })();
    let _ = std::fs::remove_dir_all(&dir);
    a.progresso.lock().unwrap().clear();
    r
}

/// Toca os dois lados da saída: a voz nos fones e o pad na banda.
fn som_teste(a: &Arc<App>) -> R<()> {
    let i = vozes::acha(&a.jogo().nomes, "Refrão").unwrap_or(0);
    a.manda(Cmd::Aviso(i))?;
    if a.pad.load(Relaxed) < 0 {
        faz(a, "pad", Some(7))?;
        let a = a.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2500));
            if a.pad.load(Relaxed) == 7 {
                let _ = faz(&a, "pad", None);
            }
        });
    }
    Ok(())
}

fn faz(a: &App, o: &str, v: Option<i64>) -> R<()> {
    let n = v.unwrap_or(0).max(0);
    if matches!(o, "toca" | "fade") && a.instalando.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("Instalando a atualização. O programa já volta.".into());
    }
    let mut play = a.play.lock().unwrap();
    match o {
        "toca" => *play = Some(Instant::now()),
        "fade" if !a.painel.tocando.load(Relaxed) => *play = Some(Instant::now()),
        "para" | "pausa" => *play = None,
        _ => {}
    }
    if o != "pad" && o != "repetir" {
        *a.mandou.lock().unwrap() = (matches!(o, "para" | "pausa" | "fade"), Instant::now());
    }
    a.manda(match o {
        "toca" => Cmd::Toca,
        "pausa" => Cmd::Pausa,
        "para" => Cmd::Para,
        "pula" => Cmd::Pula(n as usize, true),
        "pula_ja" => Cmd::Pula(n as usize, false),
        "vai" => Cmd::Vai(n),
        "fade" => Cmd::Fade,
        "repetir" => {
            a.painel.repetir.store(n > 0, Relaxed);
            return Ok(());
        }
        "pad" => {
            let k = v.filter(|x| (0..12).contains(x));
            a.pad.store(k.unwrap_or(-1), Relaxed);
            Cmd::Pad(k.map(|k| a.pads.lock().unwrap()[k as usize].get_or_insert_with(|| Arc::new(gera_pad(k as u32))).clone()))
        }
        _ => return Err("comando desconhecido".into()),
    })
}

fn pacotes(a: &App) -> Value {
    let mut l: Vec<String> = std::fs::read_dir(a.arq("guias")).into_iter().flatten().flatten().filter(|x| x.path().is_dir()).map(|x| x.file_name().to_string_lossy().to_string()).collect();
    l.sort();
    json!({"lista": l, "usa": a.le("voz.json")["usa"].as_str().unwrap_or(""), "extras": a.jogo().extras})
}

fn usa_voz(a: &App, nome: &str) -> R<()> {
    if a.painel.tocando.load(Relaxed) {
        return Err("Pare a música antes de trocar a voz".into());
    }
    if nome.contains(['/', '\\', ':']) || nome.starts_with('.') {
        return Err("pacote inválido".into());
    }
    let p = (!nome.is_empty()).then(|| a.arq("guias").join(nome)).filter(|p| p.is_dir());
    let j = Arc::new(vozes::com_pacote(&a.minhas, p.as_deref()));
    a.manda(Cmd::Vozes(j.sons.clone()))?;
    *a.vozes.lock().unwrap() = j;
    *a.justas.lock().unwrap() = None;
    if let Some((f, faixas)) = a.aberta.lock().unwrap().as_ref() {
        a.carrega(f, faixas.clone(), true)?;
    }
    grava(&a.arq("voz.json"), &serde_json::to_vec(&json!({"usa": nome})).unwrap())
}

/// Copia um pacote de guias para junto das músicas.
fn guarda_pacote(a: &App, pasta: &std::path::Path) -> R<String> {
    let dentro = |p: &std::path::Path| std::fs::read_dir(p).into_iter().flatten().flatten().map(|x| x.path()).filter(|x| x.is_dir()).collect::<Vec<_>>();
    let mut p = pasta.to_path_buf();
    let mut v = biblioteca::audios(&p);
    if v.is_empty() {
        if let Some(x) = dentro(&p).into_iter().find(|x| !biblioteca::audios(x).is_empty()) {
            v = biblioteca::audios(&x);
            p = x;
        }
    }
    let total: u64 = v.iter().filter_map(|x| x.metadata().ok()).map(|m| m.len()).sum();
    if v.is_empty() {
        return Err("Não achei áudios nessa pasta. Se for um zip, extraia antes.".into());
    }
    if v.len() > 300 || total > 150 << 20 {
        return Err("Isso é grande demais para um pacote de guias. É a pasta de uma música?".into());
    }
    let nome: String = p.file_name().unwrap_or_default().to_string_lossy().chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    let nome = nome.trim().to_string();
    let vai = a.arq("guias").join(&nome);
    std::fs::create_dir_all(&vai).map_err(|e| e.to_string())?;
    for x in v {
        std::fs::copy(&x, vai.join(x.file_name().unwrap_or_default())).map_err(|e| e.to_string())?;
    }
    Ok(nome)
}

fn rede_info(a: &App) -> Value {
    let e = a.rede.enderecos();
    let qr = e.first().map(|u| a.rede.qr(u)).unwrap_or_default();
    json!({"enderecos": e, "qr": qr, "nome": a.rede.nome(), "erro": *a.rede.erro.lock().unwrap()})
}

fn liga_rede(a: &Arc<App>) {
    a.rede.insiste(da_rede(a));
}
fn da_rede(a: &Arc<App>) -> rede::Atende {
    let sem_nome = |eu: &str| if eu.is_empty() || eu == LOCAL { Err("tela sem nome".to_string()) } else { Ok(()) };
    let (b, c) = (a.clone(), a.clone());
    rede::Atende {
        chama: Arc::new(move |c, v, eu| {
            sem_nome(eu)?;
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| executa(&b, c, v, eu))).unwrap_or(Err(DEFEITO.into()))
        }),
        envia: Arc::new(move |qual, de, nome, onde| {
            if qual == "dp_envia" {
                return drumpad::recebe(&c, de, nome, onde);
            }
            if qual == "foto_envia" || qual == "cifra_pdf_envia" {
                // a leitura demora: se o celular apagar a tela no meio, ele busca o resultado depois
                let r = if qual == "foto_envia" { le_foto(&c, de) } else { le_pdf(&c, de) };
                *c.foto.lock().unwrap() = Some((nome.to_string(), r.clone()));
                return r;
            }
            let r = nova_pasta(&c, de, nome);
            anota_feito(&c, "cifras_envia", "", &r);
            c.avisa_telas("");
            r
        }),
    }
}

/// Só no computador: encerrar de vez deixaria o notebook escondido sem ninguém para abrir de novo.
const SO_AQUI: [&str; 2] = ["fecha", "config_grava"];
const DEFEITO: &str = "Algo deu errado no computador. Tente de novo.";
const TOCANDO: &str = "Pare a música antes de fazer isso";
/// Pesados demais para dividir o processador com o som.
const PARADO: [&str; 15] = ["foto_baixa", "religa", "antigas_procura", "antigas_troca", "lugar_muda", "apaga", "apaga_tudo", "desliga", "soma", "pacote", "fala", "completa", "cifras_pasta", "saida_som", "som_teste"];
/// Demoram: o resultado fica em `estado.feito` para quem perdeu a conexão no meio.
const DEMORAM: [&str; 15] = ["foto_baixa", "copia", "religa", "antigas_procura", "antigas_troca", "lugar_muda", "soma", "pacote", "completa", "fala", "tom", "tom_cifra", "veloc", "faixa", "cifras_pasta"];

fn anota_feito(a: &App, c: &str, id: &str, r: &R<Value>) {
    let mut g = a.feito.lock().unwrap();
    let n = g.as_ref().and_then(|x| x["n"].as_u64()).unwrap_or(0) + 1;
    *g = Some(json!({"n": n, "c": c, "id": id, "ok": r.is_ok(), "texto": r.as_ref().err().cloned().unwrap_or_default()}));
}

/// Mandar o token guardado para um endereço novo seria entregá-lo a quem pediu a troca.
fn holy_da_rede(antes: &holy::Config, endereco: &str, token: Option<&str>) -> R<()> {
    let limpo = |e: &str| {
        let e = e.trim().trim_start_matches("http://").trim_end_matches('/').to_lowercase();
        if e.is_empty() { "127.0.0.1:8091".to_string() } else if e.contains(':') { e } else { format!("{e}:8091") }
    };
    let novo = limpo(endereco);
    if novo == limpo(&antes.endereco) {
        return Ok(());
    }
    if !novo.parse::<std::net::SocketAddrV4>().is_ok_and(|x| rede::de_casa((*x.ip()).into())) {
        return Err("Use o número de IP do computador do Holyrics na rede daqui. Ex.: 192.168.0.10".into());
    }
    if !antes.token.is_empty() && token.is_none_or(|t| t.trim().is_empty()) {
        return Err("Para mudar o endereço, escreva o token de novo".into());
    }
    Ok(())
}

fn holy_info(a: &App) -> Value {
    let c = a.holy.cfg.lock().unwrap();
    json!({"ligado": c.ligado, "endereco": c.endereco, "temToken": !c.token.is_empty(), "permissoes": holy::PERMISSOES})
}

/// Todos os comandos, venham da janela do programa ou do navegador de outro aparelho.
fn executa(a: &Arc<App>, cmd: &str, v: Value, eu: &str) -> R<Value> {
    fn le<T: serde::de::DeserializeOwned>(v: &Value, k: &str) -> R<T> {
        serde_json::from_value(v[k].clone()).map_err(|_| format!("faltou ou veio errado: {k}"))
    }
    let local = eu == LOCAL;
    if !local && SO_AQUI.contains(&cmd) {
        return Err("Isso só dá para fazer no computador".into());
    }
    let id_pedido = v["id"].as_str().unwrap_or("").to_string();
    let qual = v["qual"].as_u64().unwrap_or(0) as u32;
    // comandos que as outras telas precisam ver
    let mostra = matches!(cmd, "salva_repertorios" | "salva_ajustes" | "completa" | "poe_capa" | "cria" | "soma" | "apaga" | "apaga_tudo" | "tira_faixa" | "abre" | "muda" | "faixa" | "tom" | "tom_cifra" | "veloc" | "voz" | "pacote" | "renomeia" | "salva_volumes" | "solos" | "click" | "click_musica" | "saida_som" | "apaga_desfaz" | "cifras_pasta" | "cifras_responde" | "cifras_usa" | "cifra_desfaz" | "atualiza" | "procura_atualizacao" | "inicia_junto" | "config_usa" | "config_desfaz" | "nuvem_usa" | "religa" | "antigas_troca") || (cmd == "importa" && local);
    // tudo aqui dentro, até o que sai antes da hora: a tela espera o resultado em `estado.feito`
    let faz_isso = || -> R<Value> {
        if PARADO.contains(&cmd) && a.painel.tocando.load(Relaxed) {
            return Err(TOCANDO.into());
        }
        match cmd {
        "estado" => Ok(estado(a, v["desde"].as_u64().unwrap_or(0), v["ate"].as_u64().unwrap_or(0), eu)),
        "inicio" => {
            let rev = a.mudancas.lock().unwrap().0;
            let todas = a.bib.todas();
            let musica = a.vista_aberta();
            let mut resumos: Vec<Value> = todas.iter().map(resumo).collect();
            let depois = a.depois.lock().unwrap().clone();
            for x in resumos.iter_mut().filter(|x| x["cifraSugere"] == "pendente" && x["id"].as_str().is_some_and(|i| depois.contains(i))) {
                x["cifraSugere"] = json!("depois");
            }
            Ok(json!({"sistema": std::env::consts::OS, "abreZip": compacto::ligado(), "iniciaJunto": sistema::inicia_junto(a), "cifras": pasta_info(a), "rev": rev, "versao": env!("CARGO_PKG_VERSION"), "biblioteca": resumos, "repertorios": a.repertorios(), "ajustes": a.le("ajustes.json"), "pacotes": pacotes(a), "musica": musica, "solos": *a.solos.lock().unwrap(), "holy": holy_info(a), "fraco": fraco()}))
        }
        "salva_repertorios" => salva_repertorios(a, v["v"].clone(), v["base"].as_u64(), local),
        "salva_ajustes" => {
            let v = v["v"].as_object().ok_or("Ajustes inválidos")?;
            let _r = a.reps.lock().unwrap();
            let mut n = a.le("ajustes.json");
            if !n.is_object() {
                n = json!({});
            }
            // a tela manda só o que mudou; por onde o som sai, da rede, só com `saida_som`
            for (k, x) in v.iter().filter(|x| local || !matches!(x.0.as_str(), "aparelho" | "saida")) {
                n[k] = x.clone();
            }
            aplica(a, &n);
            grava(&a.arq("ajustes.json"), &serde_json::to_vec(&n).unwrap()).map(|_| Value::Null)
        }
        "saida_som" => {
            let (aparelho, saida): (String, u64) = (le(&v, "aparelho")?, le(&v, "saida")?);
            if aparelho.len() > 300 || saida > 2 {
                return Err("Saída de som inválida".into());
            }
            let _r = a.reps.lock().unwrap();
            let mut n = a.le("ajustes.json");
            if !n.is_object() {
                n = json!({});
            }
            (n["aparelho"], n["saida"]) = (json!(aparelho), json!(saida));
            aplica(a, &n);
            grava(&a.arq("ajustes.json"), &serde_json::to_vec(&n).unwrap()).map(|_| Value::Null)
        }
        "som_teste" => som_teste(a).map(|_| Value::Null),
        "importa" if local => importa(a, le(&v, "caminhos")?),
        "importa" => importa_da_rede(a, le(&v, "caminhos")?, v["lista"].as_str().filter(|l| !l.is_empty()).map(str::to_string)),
        // para entre uma música e outra
        "lugar" => Ok(lugar_info(a)),
        "lugar_muda" => {
            a.livre(eu)?;
            let p = match v["caminho"].as_str() {
                None if v["volta"] == true => None,
                None => return Err("Escolha uma pasta".into()),
                Some(c) if local => Some(PathBuf::from(c)),
                Some(c) => Some(explorador::confere(&a.leituras, &a.lugares(), c)?),
            };
            muda_lugar(a, p)
        }
        "religa" => {
            a.livre(eu)?;
            let c: String = le(&v, "caminho")?;
            let p = if local { a.nomes_certos(vec![c])?.remove(0) } else { explorador::confere(&a.leituras, &a.lugares(), &c)? };
            let _um = a.vez()?;
            a.cancela.store(false, Relaxed);
            religa(a, &id_pedido, &p).map(|b| json!({"bytes": b}))
        }
        "antigas_procura" => antigas_procura(a),
        "antigas_troca" => {
            a.livre(eu)?;
            antigas_troca(a, le(&v, "ids")?)
        }
        "cancela_importa" => {
            a.cancela.store(true, Relaxed);
            Ok(Value::Null)
        }
        "pastas" | "pasta_padrao" => {
            let mut c = v["caminho"].as_str().unwrap_or("").to_string();
            if cmd == "pasta_padrao" {
                if !c.is_empty() {
                    c = explorador::confere(&a.leituras, &a.lugares(), &c)?.to_string_lossy().into();
                }
                grava(&a.arq("explorador.json"), &serde_json::to_vec(&json!({"padrao": c})).unwrap())?;
            }
            let padrao = a.le("explorador.json")["padrao"].as_str().unwrap_or("").to_string();
            explorador::pastas(&a.leituras, &explorador::Lugares { pdf: v["pdf"] == true, ..a.lugares() }, &c, &padrao).map(|p| json!(p))
        }
        "cifra" => {
            Ok(mostra_cifra(&a.ficha_de(&le::<String>(&v, "id")?)?, qual))
        }
        "config_tira" => config_tira(a, le(&v, "ids")?),
        "config_grava" => {
            let c = PathBuf::from(le::<String>(&v, "caminho")?);
            let c = if c.extension().is_some_and(|x| x.eq_ignore_ascii_case("multitrack")) { c } else { PathBuf::from(format!("{}.multitrack", c.display())) };
            let r = config_tira(a, le(&v, "ids")?)?;
            grava(&c, &serde_json::to_vec(&r).map_err(|e| e.to_string())?).map_err(|_| "Não consegui gravar nesse lugar. Escolha outra pasta")?;
            Ok(json!({"arquivo": c.file_name().unwrap_or_default().to_string_lossy(), "musicas": r["musicas"].as_array().map_or(0, Vec::len)}))
        }
        "config_ve" => {
            let mut i: config::Item = le(&v, "item").map_err(|_| CONFIG_RUIM)?;
            i.confere()?;
            Ok(config::acha(&i, &a.bib.todas()))
        }
        "config_usa" => {
            a.livre(eu)?;
            let mut i: config::Item = le(&v, "item").map_err(|_| CONFIG_RUIM)?;
            i.confere()?;
            config_usa(a, &id_pedido, &i, le(&v, "quais")?)
        }
        "nuvem" => Ok(nuvem::info(a)),
        "nuvem_liga" => nuvem::liga(a, le(&v, "ligado")?, v["repo"].as_str().unwrap_or(""), v["nome"].as_str().unwrap_or(""), v["token"].as_str()),
        "nuvem_lista" => nuvem::lista(a, v["guardada"] != true),
        "nuvem_usa" => {
            a.livre(eu)?;
            nuvem::usa(a, &id_pedido, &le::<String>(&v, "sha")?, le(&v, "quais")?)
        }
        "dp" => drumpad::mostra(a),
        "dp_bate" => drumpad::bate(a, le(&v, "n")?, le(&v, "dedo")?).map(|_| Value::Null),
        "dp_cala" => a.manda(Cmd::Cala).map(|_| Value::Null),
        "dp_vol" => drumpad::volume(a, le(&v, "vol")?, v["fim"] == true),
        "dp_salva" => drumpad::muda(a, le(&v, "v")?),
        "dp_som" => {
            let c: Vec<String> = le(&v, "caminhos")?;
            let c = if local { a.nomes_certos(c)? } else { c.iter().map(|x| explorador::confere(&a.leituras, &a.lugares(), x)).collect::<R<_>>()? };
            let c: Vec<(PathBuf, String)> = c.into_iter().map(|p| (p.clone(), p.file_name().unwrap_or_default().to_string_lossy().into())).collect();
            drumpad::poe(a, le(&v, "preset")?, le(&v, "grupo")?, le(&v, "pad")?, &c)
        }
        "config_desfaz" => {
            a.livre(eu)?;
            config_desfaz(a, &id_pedido)
        }
        "foto_tem" => Ok(json!(foto::tem())),
        "foto_baixa" => {
            let _um = a.vez()?;
            let r = foto::instala(&|m| *a.progresso.lock().unwrap() = m);
            a.progresso.lock().unwrap().clear();
            r.map(|_| Value::Null)
        }
        "foto_le" => {
            use base64::Engine;
            let b = base64::engine::general_purpose::STANDARD.decode(le::<String>(&v, "dados")?).map_err(|_| "Não consegui abrir essa foto")?;
            le_foto(a, &mut b.as_slice())
        }
        "cifra_pdf" => {
            use base64::Engine;
            let b = base64::engine::general_purpose::STANDARD.decode(le::<String>(&v, "dados")?).map_err(|_| "Não consegui abrir esse PDF")?;
            le_pdf(a, &mut b.as_slice())
        }
        // o resultado de uma foto mandada pela rede, para quem perdeu a resposta
        "foto_lida" => {
            let pediu: String = le(&v, "pedido")?;
            match a.foto.lock().unwrap().as_ref().filter(|x| x.0 == pediu) {
                Some((_, r)) => r.clone(),
                None => Ok(Value::Null),
            }
        }
        "cifra_salva" => salva_cifra(a, serde_json::from_value(v).map_err(|e| format!("Cifra inválida: {e}"))?),
        "cifras_info" => Ok(pasta_info(a)),
        "cifras_pasta" => {
            let c: String = le(&v, "caminho")?;
            let p = if local { a.nomes_certos(vec![c])?.remove(0) } else { explorador::confere(&a.leituras, &a.lugares(), &c)? };
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
                return Err("Escolha um arquivo PDF".into());
            }
            let mut f = std::fs::File::open(&p).map_err(|_| "Não consegui abrir esse PDF. O pendrive saiu?")?;
            nova_pasta(a, &mut f, &p.file_name().unwrap_or_default().to_string_lossy())
        }
        "cifras_procura" => {
            let p = a_pasta(a)?;
            let t = match v["texto"].as_str() {
                Some(t) => t.chars().take(200).collect(),
                None => a.ficha_de(&le::<String>(&v, "id")?)?.nome,
            };
            Ok(json!(p.procura(&t).into_iter().map(com_previa).collect::<Vec<_>>()))
        }
        "cifras_pagina" => {
            let (pasta, n) = (a_pasta(a)?, le(&v, "pagina")?);
            let p = pasta.pagina(n)?;
            let mut r = p.mostra();
            (r["texto"], r["cifraLinhas"]) = (json!(p.texto), json!(cifra::le(&p.texto).linhas));
            Ok(r)
        }
        "tom_cifra" => {
            a.livre(eu)?;
            tom_da_cifra(a, &id_pedido, v["certo"] == true, v["volta"].as_i64().map(|n| n as i32))
        }
        "cifras_usa" => usa_pagina(a, serde_json::from_value(v).map_err(|e| format!("Pedido inválido: {e}"))?),
        "cifra_desfaz" => desfaz_cifra(a, &id_pedido, qual, v["versao"].as_u64()),
        "cifra_outra" => mexe_cifras(a, serde_json::from_value(v).map_err(|e| format!("Pedido inválido: {e}"))?),
        "cifras_responde" => responde_pasta(a, &id_pedido, &le::<String>(&v, "resposta")?).map(|_| Value::Null),
        "cifra_encaixa" => {
            let t: String = le(&v, "texto")?;
            if t.len() > cifra::MAIOR {
                return Err("Essa cifra é grande demais".into());
            }
            Ok(json!(cifra::encaixa(&a.ficha_de(&le::<String>(&v, "id")?)?, &t)))
        }
        // música vazia: só o andamento e o tamanho; as faixas entram depois
        "cria" => {
            let (nome, tom): (String, String) = (le(&v, "nome")?, le(&v, "tom")?);
            Ok(resumo(&sugere(a, &a.bib.cria(&nome, &tom, le(&v, "bpm")?, le(&v, "tempos")?, le(&v, "den")?, le(&v, "compassos")?)?)))
        }
        "soma" => {
            a.livre(eu)?;
            parada(a)?;
            let c: Vec<String> = le(&v, "caminhos")?;
            sem_zip(&c)?;
            // da rede, só o que o explorador mostraria
            let c = if local { a.nomes_certos(c)? } else { c.iter().map(|x| explorador::confere(&a.leituras, &a.lugares(), x)).collect::<R<_>>()? };
            refaz(a, &le::<String>(&v, "id")?, true, |f| a.bib.soma(f, &c, &|m| *a.progresso.lock().unwrap() = m))
        }
        "tira_faixa" => {
            a.livre(eu)?;
            parada(a)?;
            let arq: String = le(&v, "arq")?;
            refaz(a, &le::<String>(&v, "id")?, true, |f| a.bib.tira(f, &arq))
        }
        "apaga" => {
            a.livre(eu)?;
            apaga(a, &le::<String>(&v, "id")?).map(|_| Value::Null)
        }
        "apaga_tudo_ve" => sumico::ve(a, &id_pedido),
        "apaga_tudo" => {
            a.livre(eu)?;
            apaga_tudo(a, &id_pedido, &le::<String>(&v, "palavra")?, &le::<String>(&v, "conta")?)
        }
        "desliga" => {
            a.livre(eu)?;
            if a.importando.load(Relaxed) || a.instalando.load(Relaxed) {
                return Err("Espere terminar o que já está em andamento".into());
            }
            sistema::desliga().map(|_| Value::Null)
        }
        "apaga_desfaz" => desapaga(a, &id_pedido),
        "abre_ve" => abre_ve(a, &id_pedido),
        "copia" => {
            a.livre(eu)?;
            let ids: Vec<String> = if v["ids"].is_null() { vec![id_pedido.clone()] } else { le(&v, "ids")? };
            copia(a, &ids, v["dia"].as_str())
        }
        "novas_ve" => novas_ve(a, &le::<Vec<String>>(&v, "ids")?),
        "guarda" => guarda(a, &id_pedido, &le::<String>(&v, "dia")?),
        "onde" => onde(a, &id_pedido),
        "abre" => {
            a.livre(eu)?;
            let r = abre(a, &id_pedido)?;
            if let Some(l) = v["lista"].as_str() {
                poe_atual(a, l)?;
            }
            Ok(r)
        }
        "edita" => {
            a.livre(eu)?;
            *a.editor.lock().unwrap() = le::<bool>(&v, "sim")?.then(|| (eu.to_string(), Instant::now()));
            Ok(Value::Null)
        }
        "muda" => {
            a.livre(eu)?;
            muda(a, le(&v, "m")?, le(&v, "salvar")?)
        }
        "click_musica" => {
            a.livre(eu)?;
            click_da_musica(a, &le::<String>(&v, "id")?, le(&v, "passo")?)
        }
        "renomeia" => {
            let (id, nome, tom): (String, String, String) = (le(&v, "id")?, le(&v, "nome")?, le(&v, "tom")?);
            let nome: String = nome.trim().chars().take(80).collect();
            if nome.is_empty() {
                return Err("A música precisa de um nome".into());
            }
            let d = a.disco.lock().unwrap();
            let mut g = a.aberta.lock().unwrap();
            if let Some((f, _)) = g.as_mut().filter(|x| x.0.id == id) {
                f.tom_incerto &= f.tom == tom;
                (f.nome, f.tom) = (nome.clone(), tom.clone());
                if let Some(p) = a.previa.lock().unwrap().as_mut() {
                    (p.nome, p.tom, p.tom_incerto) = (nome, tom, f.tom_incerto);
                }
                a.bib.salva(f)?;
                let r = resumo(f);
                drop((g, d));
                return Ok(r);
            }
            let mut f = a.bib.ficha(&id)?;
            f.tom_incerto &= f.tom == tom;
            (f.nome, f.tom) = (nome, tom);
            a.bib.salva(&f)?;
            Ok(resumo(&f))
        }
        "faixa" => {
            a.livre(eu)?;
            let (i, nome, fones, fica): (usize, String, bool, bool) = (le(&v, "i")?, le(&v, "nome")?, le(&v, "fones")?, le(&v, "fica")?);
            refaz(a, &le::<String>(&v, "id")?, true, |f| {
                let toca = a.painel.tocando.load(Relaxed) && f.semis != 0;
                let x = f.faixas.get_mut(i).ok_or("faixa inválida")?;
                if toca && x.fica() != fica {
                    return Err("Pare a música antes de mudar isso".into());
                }
                if !nome.trim().is_empty() {
                    x.nome = nome.trim().chars().take(40).collect();
                }
                (x.fones, x.fixa) = (fones, Some(fica));
                Ok(())
            })
        }
        "tom" => {
            a.livre(eu)?;
            if a.painel.tocando.load(Relaxed) {
                return Err("Pare a música antes de mudar o tom".into());
            }
            let s: i32 = le(&v, "semis")?;
            refaz(a, &le::<String>(&v, "id")?, true, |f| {
                f.semis = s.clamp(-6, 6);
                Ok(())
            })
        }
        // toca mais devagar ou mais rápido, sem mudar o tom
        "veloc" => {
            a.livre(eu)?;
            if a.painel.tocando.load(Relaxed) {
                return Err("Pare a música antes de mudar a velocidade".into());
            }
            let b: f64 = le(&v, "bpm")?;
            refaz(a, &le::<String>(&v, "id")?, false, |f| f.acelera(b))
        }
        // partes que a faixa guia fala; a tela mostra e a pessoa decide se salva
        "ouve_guia" => {
            let f = a.previa.lock().unwrap().clone().filter(|f| v["id"] == f.id.as_str()).ok_or(TROCOU)?;
            if f.bpm <= 0.0 {
                return Err("Primeiro diga o andamento da música".into());
            }
            let (p, nao) = a.bib.ouve_guia(&f)?;
            Ok(json!({"partes": p, "nao": nao, "fala": fala::tem()}))
        }
        // baixa o reconhecedor de voz, uma vez só
        "fala" => {
            let _um = a.vez()?;
            let r = fala::instala(&|m| *a.progresso.lock().unwrap() = m);
            a.progresso.lock().unwrap().clear();
            r.map(|_| Value::Null)
        }
        // acha o que falta na música: tom, partes e capa
        "completa" => {
            a.livre(eu)?;
            let (mut fez, mut guia) = (vec![], false);
            let r = mexe(a, &le::<String>(&v, "id")?, |f| {
                fez = a.bib.completa(f)?;
                guia = f.faixas.iter().any(|x| x.guia.unwrap_or_else(|| biblioteca::e_guia(&x.nome)));
                Ok(())
            })?;
            Ok(json!({"fez": fez, "musica": r, "fala": fala::tem() || !guia}))
        }
        "capas" => {
            use base64::Engine;
            let v = analise::procura(&le::<String>(&v, "nome")?)?;
            let mut vistas = std::collections::HashSet::new();
            let v: Vec<_> = v.into_iter().filter(|d| vistas.insert(d.url.clone())).take(8).collect();
            let fotos: Vec<_> = std::thread::scope(|s| v.iter().map(|d| s.spawn(|| analise::imagem(&d.url, 200))).collect::<Vec<_>>().into_iter().map(|t| t.join().ok().and_then(|r| r.ok())).collect());
            Ok(json!(v.iter().zip(fotos).filter_map(|(d, b)| Some(json!({"artista": d.artista, "nome": d.nome, "album": d.album, "url": d.url, "img": format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(b?))}))).collect::<Vec<_>>()))
        }
        "poe_capa" => {
            a.livre(eu)?;
            let b = analise::imagem(&le::<String>(&v, "url")?, 600)?;
            mexe(a, &le::<String>(&v, "id")?, |f| a.bib.poe_capa(f, &b))
        }
        "capa" => {
            use base64::Engine;
            let (tipo, b) = a.bib.capa(&le::<String>(&v, "id")?)?;
            Ok(json!(format!("data:{tipo};base64,{}", base64::engine::general_purpose::STANDARD.encode(b))))
        }
        // escolhe quem fala as guias; vazio = a voz do programa
        "voz" => {
            usa_voz(a, &le::<String>(&v, "nome")?)?;
            Ok(pacotes(a))
        }
        "pacote" => {
            let c: String = le(&v, "pasta")?;
            let p = if local { PathBuf::from(c) } else { explorador::confere(&a.leituras, &a.lugares(), &c)? };
            let _um = a.vez()?;
            *a.progresso.lock().unwrap() = "Copiando as vozes...".into();
            let nome = guarda_pacote(a, &p)?;
            usa_voz(a, &nome)?;
            Ok(pacotes(a))
        }
        "canal" => {
            let bits = le::<f32>(&v, "vol")?.clamp(0.0, 1.0).to_bits();
            let i = match le::<String>(&v, "c")?.as_str() {
                "mestre" => {
                    a.painel.mestre.store(bits, Relaxed);
                    return Ok(Value::Null);
                }
                "guia" => GUIA,
                "pad" => PAD,
                "click" => CLICK,
                n => n.parse::<usize>().ok().filter(|i| *i < GUIA).ok_or("canal inválido")?,
            };
            a.painel.vol[i].store(bits, Relaxed);
            if let Some(g) = v["ganho"].as_f64() {
                a.painel.ganho[i].store(10f32.powf(g.clamp(0.0, 10.0) as f32 / 20.0).to_bits(), Relaxed);
            }
            if let Some(l) = v["lado"].as_f64() {
                a.painel.lado[i].store((l as f32).clamp(-1.0, 1.0).to_bits(), Relaxed);
            }
            a.painel.calado[i].store(le(&v, "calado")?, Relaxed);
            Ok(Value::Null)
        }
        "solos" => {
            *a.solos.lock().unwrap() = le(&v, "v")?;
            Ok(Value::Null)
        }
        // click do app: junto com a música e na contagem
        "click" => {
            a.painel.click.store(le(&v, "junto")?, Relaxed);
            a.painel.click_conta.store(le(&v, "conta")?, Relaxed);
            Ok(Value::Null)
        }
        // desenho de cada faixa, para a tela de mover e cortar
        "ondas" => {
            let f = a.aberta.lock().unwrap().as_ref().filter(|x| v["id"] == x.0.id.as_str()).ok_or(TROCOU)?.0.clone();
            let um = |o: &Vec<f32>| {
                let mx = o.iter().cloned().fold(1e-4f32, f32::max);
                o.iter().map(|v| (v / mx * 255.0) as u8).collect::<Vec<_>>()
            };
            Ok(json!(f.faixas.iter().zip(a.bib.ondas(&f)?.iter()).map(|(x, o)| (x.arq.clone(), um(o))).collect::<std::collections::HashMap<_, _>>()))
        }
        // descobre o andamento da música aberta; com `bpm`, só encaixa os tempos nele
        "acha_andamento" => {
            let (f, faixas) = a.aberta.lock().unwrap().clone().ok_or("Nenhuma música aberta")?;
            let c = acha_tempo(&faixas, &f, v["bpm"].as_f64()).ok_or("Não consegui achar o andamento sozinho. Bata o tempo junto com a música")?;
            Ok(json!({"bpm": c.bpm, "inicio": c.inicio}))
        }
        // a pessoa bateu junto com a música: `t` diz em que ponto dela caiu cada batida
        "tap" => {
            let (f, faixas) = a.aberta.lock().unwrap().clone().filter(|x| v["id"] == x.0.id.as_str()).ok_or(TROCOU)?;
            let t: Vec<f64> = le(&v, "t")?;
            if t.len() > 2000 || t.iter().any(|q| !q.is_finite() || q.abs() > 1e10) {
                return Err("Não entendi as batidas".into());
            }
            // as partes marcadas agora ajudam, mesmo antes de salvar
            let previa = a.previa.lock().unwrap().clone().filter(|p| p.id == f.id);
            let p = if f.partes.is_empty() { previa.map_or(vec![], |p| p.partes) } else { f.partes.clone() };
            let r = tap::cruza(&t, &biblioteca::ataques_da_musica(&faixas, &f), &f, &p.iter().map(|p| p.ini).collect::<Vec<_>>())?;
            Ok(json!({"bpm": r.bpm, "tempos": r.tempos, "den": 4, "inicio": r.inicio, "certeza": r.certeza}))
        }
        "salva_volumes" => {
            let vols: Vec<(f32, bool, f32, f32)> = le(&v, "vols")?;
            let id: String = le(&v, "id")?;
            let _d = a.disco.lock().unwrap();
            let mut g = a.aberta.lock().unwrap();
            if let Some((f, _)) = g.as_mut().filter(|x| x.0.id == id && x.0.faixas.len() == vols.len()) {
                for (x, (v, m, l, g)) in f.faixas.iter_mut().zip(vols) {
                    (x.vol, x.mudo, x.lado, x.ganho) = (v, m, l.clamp(-1.0, 1.0), g.clamp(0.0, 10.0));
                }
                a.bib.salva(f)?;
            }
            Ok(Value::Null)
        }
        "faz" => faz(a, &le::<String>(&v, "o")?, v["v"].as_i64()).map(|_| Value::Null),
        "avisa" => {
            let i = vozes::acha(&a.jogo().nomes, &le::<String>(&v, "voz")?).ok_or("Essa voz não existe")?;
            a.manda(Cmd::Aviso(i)).map(|_| Value::Null)
        }
        "aparelhos" => Ok(json!(som::aparelhos())),
        "rede" => Ok(rede_info(a)),
        "reinicia" => sistema::reinicia(a, eu).map(|_| Value::Null),
        "atualiza" => sistema::atualiza(a, le(&v, "sim")?, eu).map(|_| Value::Null),
        "procura_atualizacao" => sistema::procura(a),
        "inicia_junto" => sistema::muda_inicio(a, le(&v, "sim")?),
        "holy" => {
            let mut c = a.holy.cfg.lock().unwrap().clone();
            c.ligado = le(&v, "ligado")?;
            let endereco: String = le(&v, "endereco")?;
            if !local {
                match holy_da_rede(&c, &endereco, v["token"].as_str()) {
                    // desligar vale sempre, com o que já estava guardado
                    Err(_) if !c.ligado => {
                        grava(&a.arq("holyrics.json"), &serde_json::to_vec(&c).unwrap())?;
                        *a.holy.cfg.lock().unwrap() = c;
                        return Ok(holy_info(a));
                    }
                    r => r?,
                }
            }
            c.endereco = endereco;
            if let Some(t) = v["token"].as_str().filter(|t| !t.trim().is_empty()) {
                c.token = t.trim().into();
            }
            if c.ligado {
                holy::chama(&c, "CheckPermissions", json!({"actions": holy::PERMISSOES}))?;
            }
            grava(&a.arq("holyrics.json"), &serde_json::to_vec(&c).unwrap())?;
            *a.holy.cfg.lock().unwrap() = c;
            Ok(holy_info(a))
        }
        // nome da música no data show; sem texto, desiste
        "titulo" => {
            let texto: String = le::<String>(&v, "texto")?.trim().chars().take(120).collect();
            let musica: String = le(&v, "id")?;
            let letra = a.bib.todas().iter().find(|f| f.id == musica).map(|f| f.letra.id.clone()).unwrap_or_default();
            *a.holy.titulo.lock().unwrap() = Some(holy::Titulo { texto, musica, letra, segundos: v["segundos"].as_u64().unwrap_or(0).min(600) });
            Ok(Value::Null)
        }
        "holy_procura" => {
            let c = a.holy.cfg.lock().unwrap().clone();
            holy::procura(&c, &le::<String>(&v, "texto")?)
        }
        "holy_letra" => {
            let c = a.holy.cfg.lock().unwrap().clone();
            Ok(json!(holy::letra(&c, &le::<String>(&v, "id")?)?))
        }
        "fecha" => {
            if let Some(j) = a.janela.get() {
                j.exit(0);
            }
            Ok(Value::Null)
        }
        _ => Err("comando desconhecido".into()),
        }
    };
    // um defeito num trabalho demorado também precisa chegar na tela
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(faz_isso)).unwrap_or(Err(DEFEITO.into()));
    if DEMORAM.contains(&cmd) {
        anota_feito(a, cmd, &id_pedido, &r);
    }
    if matches!(cmd, "renomeia" | "apaga" | "apaga_tudo" | "apaga_desfaz") && r.is_ok() {
        refaz_pedidos(a);
    }
    if mostra && r.is_ok() {
        // quem pediu um trabalho demorado pode ter perdido a resposta
        a.avisa_telas(if DEMORAM.contains(&cmd) && !local { "" } else { eu });
    }
    r
}

/// Comandos rápidos: na ordem em que a tela mandou.
#[tauri::command]
fn api(app: AppHandle, c: String, v: Value) -> R<Value> {
    executa(&app.state::<Arc<App>>(), &c, v, LOCAL)
}

/// Os que leem disco, rede ou fazem conta: fora da thread da janela.
#[tauri::command]
async fn api_lenta(app: AppHandle, c: String, v: Value) -> R<Value> {
    tauri::async_runtime::spawn_blocking(move || executa(&app.state::<Arc<App>>(), &c, v, LOCAL)).await.map_err(|e| e.to_string())?
}

fn main() {
    folha::se_pediram();
    foto::se_pediram();
    #[cfg(windows)]
    troca::se_pediram();
    // sem placa de vídeo boa, a janela do Linux gastava mais de um núcleo inteiro e faltava processador para o som:
    // assim ela redesenha só o que mudou
    #[cfg(target_os = "linux")]
    if fraco() && std::env::var_os("WEBKIT_DISABLE_COMPOSITING_MODE").is_none() {
        std::env::set_var("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
    }
    let mut app = tauri::Builder::default();
    // com biblioteca de teste, pode abrir ao lado do app de verdade
    if std::env::var_os("MULTITRACK_PASTA").is_none() {
        app = app.plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(j) = app.get_webview_window("main") {
                let _ = j.unminimize();
                let _ = j.set_focus();
            }
        }));
    }
    let r = app
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let raiz = match std::env::var_os("MULTITRACK_PASTA") {
                Some(p) => PathBuf::from(p),
                None => app.path().document_dir().or_else(|_| app.path().home_dir().map(|h| sem_documentos(&h)))?.join("Multitrack"),
            };
            let (a, motor, lx) = App::novo(raiz)?;
            let a = Arc::new(a);
            // antes de tudo que demora: é por aqui que mexem no notebook, e que a atualização confere se deu certo
            liga_rede(&a);
            fala::mora_em(&a.bib.raiz);
            foto::mora_em(&a.bib.raiz);
            let (painel, ctl, niveis) = (a.painel.clone(), a.ctl.clone(), a.niveis.clone());
            let _ = a.janela.set(app.handle().clone());
            let p = app.path();
            let fixos = [("Pasta pessoal", p.home_dir()), ("Documentos", p.document_dir()), ("Downloads", p.download_dir()), ("Músicas", p.audio_dir())];
            *a.lugares.lock().unwrap() = explorador::Lugares { fixos: fixos.into_iter().filter_map(|(n, c)| Some(explorador::Lugar { nome: n.into(), caminho: c.ok()? })).collect(), discos: true, pdf: false };
            if let Ok(c) = serde_json::from_value(a.le("holyrics.json")) {
                *a.holy.cfg.lock().unwrap() = c;
            }
            holy::segue(a.holy.clone(), painel.clone());
            aplica(&a, &a.le("ajustes.json"));
            sistema::primeira_vez(&a);
            sistema::vigia(a.clone());
            #[cfg(windows)]
            troca::avisa(a.clone());
            sistema::cuida(a.clone());
            nuvem::cuida(a.clone());
            app.manage(a.clone());
            std::thread::spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| prepara(&a)));
                let mut tocava = false;
                loop {
                    std::thread::sleep(Duration::from_millis(100));
                    let toca = a.painel.tocando.load(Relaxed);
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if toca {
                            *a.tocou.lock().unwrap() = Some(Instant::now());
                        }
                        if tocava && !toca {
                            vai_para_a_proxima(&a);
                        }
                    }));
                    tocava = toca;
                }
            });
            let p = painel.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(20));
                niveis.anota(&p);
            });
            som::vigia(motor, painel, ctl, lx);
            let a = app.state::<Arc<App>>().inner().clone();
            let b = a.clone();
            std::thread::spawn(move || {
                let mut olhou = None;
                loop {
                    let mais = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cuida_da_agenda(&b, &mut olhou))).unwrap_or(false);
                    std::thread::sleep(Duration::from_millis(if mais { 50 } else { 1500 }));
                }
            });
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(2));
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| olha_direta(&a)));
                if a.bib.casa.fora() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| olha_hd(&a)));
                }
            });
            Ok(())
        })
        .on_window_event(|j, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                let a = j.state::<Arc<App>>();
                let motivo = if a.painel.tocando.load(Relaxed) { "tocando" } else if a.importando.load(Relaxed) { "importando" } else { "" };
                if !motivo.is_empty() {
                    api.prevent_close();
                    let _ = j.emit("fechar", motivo);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![api, api_lenta])
        .run(tauri::generate_context!());
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod teste {
    use super::*;

    /// O programa sem janela nem som, numa pasta própria.
    fn app(nome: &str) -> (explorador::teste::Casa, Arc<App>, Motor) {
        let (c, l) = explorador::teste::casa(nome);
        let (a, m, _) = App::novo(c.0.join("app")).unwrap();
        *a.lugares.lock().unwrap() = l;
        (c, Arc::new(a), m)
    }
    fn pc(a: &Arc<App>, c: &str, v: Value) -> R<Value> {
        executa(a, c, v, LOCAL)
    }
    fn web(a: &Arc<App>, c: &str, v: Value) -> R<Value> {
        executa(a, c, v, "celular")
    }
    fn cria(a: &Arc<App>, nome: &str) -> String {
        pc(a, "cria", json!({"nome": nome, "tom": "G", "bpm": 120.0, "tempos": 4, "den": 4, "compassos": 20})).unwrap()["id"].as_str().unwrap().into()
    }
    fn som(p: &std::path::Path) {
        let n = 48000 * 2u32;
        let mut b = [b"RIFF".as_slice(), &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &48000u32.to_le_bytes(), &96000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
        b.extend((0..n / 2).flat_map(|i| ((i % 100 * 200) as i16).to_le_bytes()));
        std::fs::write(p, b).unwrap();
    }
    fn espera(a: &App) -> Value {
        for _ in 0..600 {
            if !a.importando.load(Relaxed) {
                return a.importou.lock().unwrap().clone().unwrap();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("a importação não acabou");
    }

    fn pesados(p: &Path) -> Vec<String> {
        let mut v = vec![];
        for x in std::fs::read_dir(p).into_iter().flatten().flatten() {
            if x.path().is_dir() { v.extend(pesados(&x.path())) } else if x.path().extension().is_some_and(|e| e == "pcm") { v.push(x.path().display().to_string()) }
        }
        v
    }
    /// Deixa a música como a 1.2.0 deixava: com o áudio guardado no programa.
    fn vira_antiga(a: &App, id: &str) -> Ficha {
        let mut f = a.bib.ficha(id).unwrap();
        let casa = a.bib.pasta(id).unwrap();
        for x in f.faixas.iter_mut() {
            let (ch, d) = biblioteca::decodifica(&x.origem.take().unwrap().arq).unwrap();
            assert_eq!(ch, x.canais);
            std::fs::write(casa.join(&x.arq), d.iter().flat_map(|v| biblioteca::quantiza(*v)).collect::<Vec<u8>>()).unwrap();
        }
        f.tom = "Ab".into();
        a.bib.salva(&f).unwrap();
        let _ = std::fs::remove_file(casa.join("ondas.json"));
        f
    }
    /// Sem o motor rodando ninguém solta os áudios: a ordem de carregar sai da fila aqui.
    fn esvazia(a: &App) {
        let (tx, _) = rtrb::RingBuffer::new(256);
        *a.tx.lock().unwrap() = tx;
    }
    fn agenda_toda(a: &App) {
        let mut olhou = None;
        for _ in 0..50 {
            if !cuida_da_agenda(a, &mut olhou) {
                return;
            }
        }
        panic!("a agenda não acaba");
    }
    #[test]
    fn toca_do_lugar_original_sem_copia() {
        let (c, a, _m) = app("original");
        let p = c.0.join("lugar/Perto");
        std::fs::create_dir_all(&p).unwrap();
        crate::fonte::teste::wav(&p.join("Baixo.wav"), 44100, 2, 16, &vec![0.2; 44100 * 4]);
        som(&p.join("Voz.wav"));
        let antes: Vec<_> = ["Baixo.wav", "Voz.wav"].iter().map(|n| std::fs::read(p.join(n)).unwrap()).collect();
        let id = pc(&a, "importa", json!({"caminhos": [p]})).unwrap()[0]["id"].as_str().unwrap().to_string();
        assert!(pesados(&a.bib.raiz).is_empty(), "sobrou áudio no programa: {:?}", pesados(&a.bib.raiz));
        assert!(web(&a, "abre_ve", json!({"id": id})).unwrap().is_null());
        web(&a, "abre", json!({"id": id})).unwrap();
        web(&a, "ondas", json!({"id": id})).unwrap();
        assert!(pesados(&a.bib.raiz).is_empty());
        // tom mudado precisa de áudio pronto; de volta ao original, ele sai
        web(&a, "tom", json!({"id": id, "semis": 2})).unwrap();
        assert_eq!(pesados(&a.bib.raiz).len(), 2);
        web(&a, "tom", json!({"id": id, "semis": 0})).unwrap();
        let outra = cria(&a, "Outra");
        web(&a, "abre", json!({"id": outra})).unwrap();
        cuida_da_agenda(&a, &mut None);
        assert!(pesados(&a.bib.raiz).is_empty(), "{:?}", pesados(&a.bib.raiz));
        // apagar a música não encosta no original
        web(&a, "apaga", json!({"id": id})).unwrap();
        for (n, b) in ["Baixo.wav", "Voz.wav"].iter().zip(&antes) {
            assert!(std::fs::read(p.join(n)).unwrap() == *b, "mexeu no original {n}");
        }
    }
    #[test]
    fn hd_externo_copia_ate_o_dia() {
        let (c, a, _m) = app("agenda");
        let hd = c.0.join("lugar/hd externo");
        let mut ids = vec![];
        for n in ["Um", "Dois"] {
            std::fs::create_dir_all(hd.join(n)).unwrap();
            som(&hd.join(n).join("Baixo.wav"));
            som(&hd.join(n).join("Voz.wav"));
            ids.push(pc(&a, "importa", json!({"caminhos": [hd.join(n)]})).unwrap()[0]["id"].as_str().unwrap().to_string());
        }
        let limpa = || drop(std::fs::remove_dir_all(a.bib.raiz.join("prontas")));
        limpa();
        // fora do plano: a tela pergunta. Direto não copia nada
        let v = web(&a, "abre_ve", json!({"id": ids[0]})).unwrap();
        assert!(v["direto"] == true && v["bytes"].as_u64() == Some(192000), "{v}");
        web(&a, "abre", json!({"id": ids[0]})).unwrap();
        assert!(a.bib.vai_direto(&ids[0]) && pesados(&a.bib.raiz).is_empty());
        // copiar na hora fica até o fim do dia
        web(&a, "copia", json!({"id": ids[1]})).unwrap();
        assert!(web(&a, "abre_ve", json!({"id": ids[1]})).unwrap().is_null());
        web(&a, "abre", json!({"id": ids[1]})).unwrap();
        assert!(!a.bib.vai_direto(&ids[1]));
        web(&a, "abre", json!({"id": ids[0]})).unwrap();
        cuida_da_agenda(&a, &mut None);
        assert_eq!(pesados(&a.bib.raiz).len(), 2);
        a.bib.fica_ate(&ids[1], "2020-01-01").unwrap();
        cuida_da_agenda(&a, &mut None);
        assert!(pesados(&a.bib.raiz).is_empty());
        // com data no repertório, as duas ficam prontas sozinhas
        let poe = |d: &str| {
            let r = a.repertorios();
            pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "Culto", "ids": ids, "data": d}]}, "base": r["versao"]})).unwrap();
        };
        poe("2999-01-30");
        agenda_toda(&a);
        assert_eq!(pesados(&a.bib.raiz).len(), 4);
        assert!(ids.iter().all(|i| a.agenda.lock().unwrap()[i] == "pronta"), "{:?}", a.agenda.lock().unwrap());
        // o HD saiu: toca igual
        web(&a, "abre", json!({"id": ids[1]})).unwrap();
        esvazia(&a);
        drop(_m);
        std::fs::rename(&hd, c.0.join("lugar/guardado")).unwrap();
        for i in &ids {
            assert!(web(&a, "abre_ve", json!({"id": i})).unwrap().is_null());
            web(&a, "abre", json!({"id": i})).unwrap();
        }
        // o dia passou: as cópias saem, menos a da música aberta
        poe("2020-01-30");
        agenda_toda(&a);
        assert_eq!(pesados(&a.bib.raiz).len(), 2);
        assert!(a.agenda.lock().unwrap().is_empty());
        let e = web(&a, "abre", json!({"id": ids[0]})).unwrap_err();
        assert!(e.contains(fonte::SUMIU), "{e}");
        // data que não é data não vale
        poe("9999");
        assert!(a.repertorios()["listas"][0]["data"].is_null());
        // sem o HD, a agenda diz por quê, e volta quando ele aparece
        poe("2999-01-30");
        agenda_toda(&a);
        assert!(a.agenda.lock().unwrap()[&ids[0]].contains(fonte::SUMIU));
        std::fs::rename(c.0.join("lugar/guardado"), &hd).unwrap();
        agenda_toda(&a);
        assert_eq!(a.agenda.lock().unwrap()[&ids[0]], "pronta");
    }
    #[test]
    fn copia_todas_as_que_entraram() {
        let (c, a, _m) = app("varias");
        let hd = c.0.join("lugar/hd externo");
        for n in ["Um", "Dois", "Três"] {
            std::fs::create_dir_all(hd.join(n)).unwrap();
            som(&hd.join(n).join("Voz.wav"));
        }
        std::fs::create_dir_all(c.0.join("lugar/Daqui")).unwrap();
        som(&c.0.join("lugar/Daqui/Voz.wav"));
        let v = pc(&a, "importa", json!({"caminhos": [hd.join("Um"), hd.join("Dois"), hd.join("Três"), c.0.join("lugar/Daqui")]})).unwrap();
        let todas: Vec<String> = v.as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap().to_string()).collect();
        assert_eq!(todas.len(), 4);
        let _ = std::fs::remove_dir_all(a.bib.raiz.join("prontas"));
        // uma pergunta só, pelas três que estão no HD
        let r = web(&a, "novas_ve", json!({"ids": todas})).unwrap();
        let ids: Vec<String> = serde_json::from_value(r["ids"].clone()).unwrap();
        assert!(ids.len() == 3 && r["bytes"] == 3 * 96000, "{r}");
        // aberta direto do HD, passa para a cópia sozinha
        web(&a, "abre", json!({"id": ids[0]})).unwrap();
        assert!(a.bib.vai_direto(&ids[0]));
        let ate = |i: &str| estado(&a, 0, 0, "x")["copias"][i].clone();
        assert!(ate(&ids[0]).is_null());
        web(&a, "copia", json!({"ids": ids, "dia": "2999-01-30"})).unwrap();
        assert_eq!(pesados(&a.bib.raiz).len(), 3);
        assert!(ids.iter().all(|i| ate(i) == "2999-01-30"));
        esvazia(&a);
        agenda_toda(&a);
        assert!(!a.bib.vai_direto(&ids[0]) && ids.iter().all(|i| ate(i) == "2999-01-30"));
        assert!(ate(todas.iter().find(|i| !ids.contains(i)).unwrap()).is_null());
        // copiar de novo sem dizer o dia não encurta a data
        web(&a, "copia", json!({"id": ids[1]})).unwrap();
        assert_eq!(ate(&ids[1]), "2999-01-30");
        // muda a data no lápis; a do repertório segura a cópia se for depois
        web(&a, "guarda", json!({"id": ids[1], "dia": "2999-03-01"})).unwrap();
        assert_eq!(ate(&ids[1]), "2999-03-01");
        let r = a.repertorios();
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "Culto", "ids": [ids[2]], "data": "2999-02-02"}]}, "base": r["versao"]})).unwrap();
        for i in &ids[1..] {
            web(&a, "guarda", json!({"id": i, "dia": ""})).unwrap();
        }
        esvazia(&a);
        agenda_toda(&a);
        assert!(ate(&ids[1]).is_null() && ate(&ids[2]) == "2999-02-02" && ate(&ids[0]) == "2999-01-30");
        assert_eq!(pesados(&a.bib.raiz).len(), 2);
        assert_eq!(web(&a, "onde", json!({"id": ids[2]})).unwrap()["lista"], json!(["2999-02-02", "Culto"]));
        // só a data, sem cópia: o trabalho de fundo copia
        web(&a, "guarda", json!({"id": ids[1], "dia": "2999-01-01"})).unwrap();
        assert!(ate(&ids[1]).is_null());
        agenda_toda(&a);
        assert_eq!(ate(&ids[1]), "2999-01-01");
        // uma que falha não impede as outras
        for i in &ids {
            web(&a, "guarda", json!({"id": i, "dia": ""})).unwrap();
        }
        let _ = web(&a, "abre", json!({"id": todas.iter().find(|i| !ids.contains(i)).unwrap()})).unwrap();
        esvazia(&a);
        let r = a.repertorios();
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "Culto", "ids": []}]}, "base": r["versao"]})).unwrap();
        agenda_toda(&a);
        assert!(pesados(&a.bib.raiz).is_empty() && estado(&a, 0, 0, "x")["copias"] == json!({}));
        let some = a.bib.ficha(&ids[0]).unwrap().faixas[0].origem.as_ref().unwrap().arq.clone();
        std::fs::rename(&some, some.with_extension("x")).unwrap();
        assert!(web(&a, "copia", json!({"ids": ids})).is_err());
        assert!(ate(&ids[0]).is_null() && ate(&ids[1]) == fonte::dia(0) && ate(&ids[2]) == fonte::dia(0));
        for d in ["2020-01-01", "amanhã", ""] {
            assert!(web(&a, "copia", json!({"id": ids[1], "dia": d})).is_err());
        }
        assert!(web(&a, "guarda", json!({"id": "../x", "dia": "2999-01-01"})).is_err());
    }
    #[test]
    fn direto_do_hd_fecha_se_ele_sai() {
        let (c, a, _m) = app("saiu");
        let p = c.0.join("lugar/hd externo/Uma");
        std::fs::create_dir_all(&p).unwrap();
        som(&p.join("Voz.wav"));
        let id = pc(&a, "importa", json!({"caminhos": [p]})).unwrap()[0]["id"].as_str().unwrap().to_string();
        std::fs::remove_dir_all(a.bib.raiz.join("prontas")).unwrap();
        web(&a, "abre", json!({"id": id})).unwrap();
        olha_direta(&a);
        assert!(a.aberta.lock().unwrap().is_some());
        // o arquivo some de verdade só quando o cabo sai; aqui, a ficha passa a apontar para o vazio
        a.aberta.lock().unwrap().as_mut().unwrap().0.faixas[0].origem.as_mut().unwrap().arq = c.0.join("nada/Voz.wav");
        olha_direta(&a);
        assert!(a.aberta.lock().unwrap().is_none());
    }
    #[test]
    fn musica_antiga_troca_so_se_o_som_for_igual() {
        let (c, a, _m) = app("antigas");
        let p = c.0.join("lugar/Antiga");
        std::fs::create_dir_all(&p).unwrap();
        crate::fonte::teste::wav(&p.join("01 Baixo.wav"), 44100, 1, 24, &(0..88200).map(|i| (i as f32 * 0.03).sin() * 0.4).collect::<Vec<_>>());
        som(&p.join("02 Voz.wav"));
        let id = pc(&a, "importa", json!({"caminhos": [p]})).unwrap()[0]["id"].as_str().unwrap().to_string();
        let f = vira_antiga(&a, &id);
        let casa = a.bib.pasta(&id).unwrap();
        web(&a, "abre", json!({"id": id})).unwrap();
        assert_eq!(a.bib.pesos().1, 1);
        // outro áudio com o mesmo nome não serve, e nada some
        let voz = std::fs::read(p.join("02 Voz.wav")).unwrap();
        let mut outro = voz.clone();
        let n = outro.len();
        outro[n - 100] ^= 0x40;
        outro[n - 99] ^= 0x40;
        std::fs::write(p.join("02 Voz.wav"), &outro).unwrap();
        let v = web(&a, "antigas_procura", json!({})).unwrap();
        assert_eq!(v["achadas"].as_array().unwrap().len(), 1, "{v}");
        let r = web(&a, "antigas_troca", json!({"ids": [id]})).unwrap();
        assert!(r["n"] == 0 && r["erros"][0].as_str().unwrap().contains("Voz"), "{r}");
        assert_eq!(pesados(&casa).len(), 2);
        // o certo entra, com a música aberta, e as marcas ficam
        std::fs::write(p.join("02 Voz.wav"), &voz).unwrap();
        let r = web(&a, "antigas_troca", json!({"ids": [id]})).unwrap();
        assert!(r["n"] == 1 && r["bytes"].as_u64() == Some(288_000), "{r}");
        assert!(pesados(&a.bib.raiz).is_empty());
        let n = a.bib.ficha(&id).unwrap();
        assert!(!biblioteca::antiga(&n) && n.nome == f.nome && n.tom == "Ab");
        assert!(a.aberta.lock().unwrap().as_ref().is_some_and(|x| x.0.id == id));
        // mudou de pasta: mostra onde está
        web(&a, "abre", json!({"id": cria(&a, "Outra")})).unwrap();
        esvazia(&a);
        drop(_m);
        std::fs::rename(&p, c.0.join("lugar/Nova casa")).unwrap();
        assert!(web(&a, "abre", json!({"id": id})).is_err());
        assert!(web(&a, "onde", json!({"id": id})).unwrap()["falta"].is_string());
        assert!(web(&a, "religa", json!({"id": id, "caminho": c.0.join("lugar/Música 2")})).is_err());
        assert!(web(&a, "religa", json!({"id": id, "caminho": c.0.join("fora")})).is_err(), "pela rede, só o que o explorador mostra");
        web(&a, "religa", json!({"id": id, "caminho": c.0.join("lugar/Nova casa")})).unwrap();
        web(&a, "abre", json!({"id": id})).unwrap();
    }

    #[test]
    fn configuracao_vai_e_volta_por_arquivo() {
        let (c, a, _m) = app("config");
        let pasta = c.0.join("Minha Música");
        std::fs::create_dir_all(&pasta).unwrap();
        // volume que varia, para a onda ter desenho
        for (k, nome) in ["Baixo.wav", "Voz.wav"].iter().enumerate() {
            let q = 48000 * 20u32;
            let n = q * 2;
            let mut b = [b"RIFF".as_slice(), &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &48000u32.to_le_bytes(), &96000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
            b.extend((0..q).flat_map(|i| ((i % 100 * (20 + 40 * ((i / 48000 * (7 + k as u32)) % 5))) as i16).to_le_bytes()));
            std::fs::write(pasta.join(nome), b).unwrap();
        }
        let duas: Vec<String> = (0..2).map(|_| pc(&a, "importa", json!({"caminhos": [pasta.to_string_lossy()]})).unwrap()[0]["id"].as_str().unwrap().into()).collect();
        let (de, para) = (&duas[0], &duas[1]);
        assert_ne!(de, para);
        assert!(pc(&a, "config_tira", json!({"ids": [para]})).is_err() || !a.bib.ficha(para).unwrap().partes.is_empty());
        let mut f = a.bib.ficha(de).unwrap();
        (f.bpm, f.partes, f.guia_app) = (100.0, vec![Parte { nome: "Verso".into(), ini: 48000 }, Parte { nome: "Refrão".into(), ini: 480000 }], true);
        f.guias = vec![Guia { voz: "cresce".into(), ini: 240000 }];
        f.cifra = cifra::Cifra { texto: "C  G\nverso um\nF  G\nrefrao".into(), tom: "C".into(), capo: 2, apertada: true, marcas: vec![cifra::Marca { ini: 96000, linha: 1 }], ..Default::default() };
        a.bib.salva(&f).unwrap();
        // a de destino toca 25% mais rápida: os tempos se ajustam
        let mut g = a.bib.ficha(para).unwrap();
        (g.bpm, g.partes, g.nome) = (100.0, vec![], "Outro nome".into());
        g.acelera(125.0).unwrap();
        a.bib.salva(&g).unwrap();
        let vazia = pc(&a, "cria", json!({"nome": "Minha Música ao vivo", "tom": "G", "bpm": 120.0, "tempos": 4, "den": 4, "compassos": 20})).unwrap()["id"].as_str().unwrap().to_string();

        let item = web(&a, "config_tira", json!({"ids": [de]})).unwrap()["musicas"][0].clone();
        let v = web(&a, "config_ve", json!({"item": item})).unwrap();
        let nivel = |id: &str| v["musicas"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["nivel"].clone();
        assert_eq!((nivel(de), nivel(para), nivel(&vazia)), (json!("igual"), json!("igual"), json!("outra")));
        assert_eq!(v["sugerida"], json!(de), "o nome desempata");

        let tudo = json!({"partes": true, "guias": true, "cifra": true, "letra": true});
        for aberta in [false, true] {
            if aberta {
                pc(&a, "abre", json!({"id": para})).unwrap();
            }
            let r = web(&a, "config_usa", json!({"id": para, "item": item, "quais": tudo})).unwrap();
            assert_eq!(r["quais"], json!({"partes": true, "guias": true, "cifra": true, "letra": false}));
            let n = a.bib.ficha(para).unwrap();
            assert_eq!((n.bpm, n.partes[1].ini, n.guias[0].ini, n.cifra.marcas[0].ini, n.guia_app, n.cifra.capo), (125.0, 384000, 192000, 76800, true, 2));
            assert_eq!(n.nome, "Outro nome");
            if aberta {
                assert_eq!(a.aberta.lock().unwrap().as_ref().unwrap().0.partes, n.partes);
            }
            web(&a, "config_desfaz", json!({"id": para})).unwrap();
            let n = a.bib.ficha(para).unwrap();
            assert!(n.partes.is_empty() && n.guias.is_empty() && !n.guia_app && n.cifra.texto.is_empty());
            assert!(web(&a, "config_desfaz", json!({"id": para})).is_err());
        }
        // noutra gravação só entra o texto da cifra
        web(&a, "config_usa", json!({"id": vazia, "item": item, "quais": tudo})).unwrap();
        let n = a.bib.ficha(&vazia).unwrap();
        assert!(n.partes.is_empty() && n.cifra.marcas.is_empty() && !n.cifra.apertada && n.cifra.texto.contains("refrao"));
        assert!(web(&a, "config_usa", json!({"id": vazia, "item": item, "quais": {"partes": true}})).is_err());
        // arquivo mexido e gravação no computador
        let mut ruim = item.clone();
        ruim["bpm"] = json!(9e9);
        assert!(web(&a, "config_ve", json!({"item": ruim})).is_err() && web(&a, "config_ve", json!({"item": {"nome": 3}})).is_err());
        assert!(web(&a, "config_grava", json!({"caminho": "x", "ids": []})).is_err());
        let p = c.0.join("Todas");
        assert_eq!(pc(&a, "config_grava", json!({"caminho": p.to_string_lossy(), "ids": []})).unwrap()["arquivo"], "Todas.multitrack");
        let v: Value = serde_json::from_slice(&std::fs::read(c.0.join("Todas.multitrack")).unwrap()).unwrap();
        assert!(v["multitrack"] == 1 && v["musicas"].as_array().unwrap().len() >= 2);
    }
    #[test]
    fn historico_tem_esta_versao() {
        let t = include_str!("../ui/historico.js");
        assert!(t.split("v:'").nth(1).is_some_and(|x| x.starts_with(&format!("{}'", env!("CARGO_PKG_VERSION")))), "falta a versão nova em ui/historico.js");
    }
    #[test]
    fn rede_faz_quase_tudo() {
        let (_c, a, _m) = app("permitido");
        assert_eq!(web(&a, "fecha", json!({})).unwrap_err(), "Isso só dá para fazer no computador");
        for c in ["holy", "apaga", "completa", "poe_capa", "soma", "pacote", "saida_som", "atualiza", "inicia_junto", "cifras_pasta", "cifras_usa", "cifras_responde", "cifra_desfaz", "apaga_desfaz", "apaga_tudo", "desliga"] {
            let e = web(&a, c, json!({})).unwrap_err();
            assert!(!e.contains("desconhecido") && !e.contains("no computador\""), "{c}: {e}");
        }
        a.painel.tocando.store(true, Relaxed);
        for c in PARADO.into_iter().chain(["reinicia", "atualiza"]) {
            assert!(web(&a, c, json!({"sim": true})).is_err_and(|e| e.contains("Pare a música")), "{c}");
        }
        assert_eq!(nova_pasta(&a, &mut &b"%PDF-"[..], "x").unwrap_err(), TOCANDO);
    }
    #[test]
    fn click_do_app_so_numa_musica() {
        let (c, a, _m) = app("clickmusica");
        let pasta = c.0.join("Com Click");
        std::fs::create_dir_all(&pasta).unwrap();
        for nome in ["Click.wav", "Voz.wav"] {
            let n = 48000 * 8u32;
            let mut b = [b"RIFF".as_slice(), &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &48000u32.to_le_bytes(), &96000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
            b.extend((0..n / 2).flat_map(|i| ((i % 100 * 20) as i16).to_le_bytes()));
            std::fs::write(pasta.join(nome), b).unwrap();
        }
        let id = pc(&a, "importa", json!({"caminhos": [pasta.to_string_lossy()]})).unwrap()[0]["id"].as_str().unwrap().to_string();
        let mut f = a.bib.ficha(&id).unwrap();
        (f.bpm, f.tempos, f.den) = (348.0, 12, 8);
        a.bib.salva(&f).unwrap();
        let pede = |p: f64| web(&a, "click_musica", json!({"id": id, "passo": p}));
        assert!(pede(2.0).is_err(), "só na música aberta");
        pc(&a, "abre", json!({"id": id})).unwrap();
        let mudos = || a.bib.ficha(&id).unwrap().faixas.iter().map(|x| (x.nome.contains("Click"), x.mudo)).collect::<std::collections::BTreeMap<_, _>>();
        let toca = || { poe_canais(&a, &a.bib.ficha(&id).unwrap()); (a.painel.click.load(Relaxed), a.painel.calado[CLICK].load(Relaxed)) };
        assert!(!mudos()[&true] && !toca().0);
        a.painel.tocando.store(true, Relaxed); // vale com a música tocando
        let v = pede(4.0).unwrap();
        assert_eq!((&v["clickPasso"], &v["bpm"], mudos()[&true], mudos()[&false]), (&json!(4.0), &json!(348.0), true, false));
        assert_eq!(toca(), (true, false), "toca mesmo com o click das outras desligado");
        pc(&a, "salva_ajustes", json!({"v": {"clickMudo": true}})).unwrap();
        assert_eq!(toca(), (false, true));
        assert!(pede(5.0).is_err() && pede(-1.0).is_err());
        a.painel.tocando.store(false, Relaxed);
        // vai no arquivo de configuração, e a edição das partes não apaga
        let item = web(&a, "config_tira", json!({"ids": [id]})).unwrap()["musicas"][0].clone();
        assert_eq!(item["clickPasso"], json!(4.0));
        assert!(pede(0.0).unwrap()["clickPasso"].is_null() && !mudos()[&true] && !toca().0);
        web(&a, "config_usa", json!({"id": id, "item": item, "quais": {"partes": false, "guias": true, "cifra": false, "letra": false}})).unwrap();
        assert!(a.bib.ficha(&id).unwrap().click_passo == 4.0 && mudos()[&true]);
        web(&a, "config_desfaz", json!({"id": id})).unwrap();
        assert!(a.bib.ficha(&id).unwrap().click_passo == 0.0 && !mudos()[&true]);
    }
    #[test]
    fn painel_ligado_por_http() {
        use std::io::{Read, Write};
        let (_c, a, _m) = app("painel");
        // quem tinha o painel desligado na versão antiga não fica sem ele
        std::fs::write(a.arq("rede.json"), r#"{"ligada":false,"pin":"123456"}"#).unwrap();
        a.rede.liga(da_rede(&a), 7373..7473).unwrap();
        let r = pc(&a, "rede", json!({})).unwrap();
        assert!(r["erro"] == "" && r["nome"].as_str().is_some_and(|n| n.is_empty() || n.ends_with(&format!(".local:{}/", *a.rede.porta.lock().unwrap()))), "{r}");
        let pede = |c: &str, corpo: &[u8], cab: &str| {
            let p = *a.rede.porta.lock().unwrap();
            let mut s = std::net::TcpStream::connect(("127.0.0.1", p)).unwrap();
            s.write_all(format!("POST /api/{c} HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nX-Eu: w1\r\nConnection: close\r\n{cab}Content-Length: {}\r\n\r\n", corpo.len()).as_bytes()).unwrap();
            s.write_all(corpo).unwrap();
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let mut o = String::new();
            s.read_to_string(&mut o).unwrap_or_else(|e| panic!("{c} {cab:?}: {e} {o}"));
            o
        };
        assert!(pede("estado", b"{}", "").contains(r#""rede":true"#));
        assert!(pede("fecha", b"{}", "").starts_with("HTTP/1.1 400"));
        assert!(pede("cifras_envia", b"isto nao e pdf", "X-Nome: a.pdf\r\n").ends_with("Esse arquivo não é um PDF"));
        let e = estado(&a, 0, 0, "w1");
        assert_eq!((&e["feito"]["c"], &e["feito"]["ok"], &e["feito"]["n"]), (&json!("cifras_envia"), &json!(false), &json!(1)));
        {
            let pdf = pasta::teste::pdf(&[&["  7 - RIO DE LUZ (B)", "Capotraste na 4a casa", "G          D", "Vem o rio de luz", "Em         C9", "Lavar a rua"], &["8 - MESA POSTA", "C   G", "Mesa posta", "F   C", "Casa aberta"]]);
            let t = pede("cifras_envia", &pdf, "X-Nome: Louvor%20novo.pdf\r\n");
            assert!(t.starts_with("HTTP/1.1 200") && t.contains(r#""musicas":2"#) && t.contains(r#""nome":"Louvor novo.pdf""#), "{t}");
            assert_eq!(std::fs::read(a.arq("cifras/pasta.pdf")).unwrap(), pdf);
            assert!(!a.arq("cifras/chegando.pdf").exists() && !a.arq("cifras/chegando.txt").exists());
            // cortado no meio, mesmo que o pedaço seja um PDF inteiro, não troca a pasta boa
            let t = pede("cifras_envia", &pasta::teste::pdf(&[&["9 - OUTRA (C)", "C  G", "Outra"]]), "Content-Length: 999999\r\n");
            assert!(t.contains("parou no meio") && !a.arq("cifras/chegando.pdf").exists(), "{t}");
            assert_eq!(std::fs::read(a.arq("cifras/pasta.pdf")).unwrap(), pdf);
            // um PDF sem texto não estraga a pasta que já valia
            assert!(pede("cifras_envia", &pasta::teste::pdf(&[&[]]), "").contains("feito de fotos"));
            // cifra avulsa: devolve o texto para conferir e não mexe na pasta nem na música
            let uma = pasta::teste::pdf(&[&["Tom: G", "Capotraste na 2a casa", "G          D", "Vem o rio de luz", "Em         C9"], &["Lavar a rua"]]);
            let t = pede("cifra_pdf_envia", &uma, "X-Nome: p1\r\n");
            let r: Value = serde_json::from_str(t.split("\r\n\r\n").nth(1).unwrap()).unwrap_or_else(|_| panic!("{t}"));
            assert_eq!((&r["tom"], &r["capo"], r["texto"].as_str().unwrap()), (&json!("G"), &json!(2), "Tom: G\nG          D\nVem o rio de luz\nEm         C9\nLavar a rua"));
            assert_eq!(web(&a, "foto_lida", json!({"pedido": "p1"})).unwrap()["texto"], r["texto"]);
            let muitas = vec![&["C  G", "Um verso", "F  C", "Outro"][..]; 9];
            assert!(pede("cifra_pdf_envia", &pasta::teste::pdf(&muitas), "").contains("9 páginas"));
            assert!(pede("cifra_pdf_envia", &pasta::teste::pdf(&[&[]]), "").contains("não tem letras"));
            assert!(pede("cifra_pdf_envia", b"isto nao e pdf", "").contains("não é um PDF"));
            assert!(!a.arq("cifra-chegando").exists() && std::fs::read(a.arq("cifras/pasta.pdf")).unwrap() == pdf);
            a.painel.tocando.store(true, Relaxed);
            assert!(pede("cifra_pdf_envia", &uma, "").contains("Pare a música"));
            a.painel.tocando.store(false, Relaxed);
            let p = web(&a, "cifras_pagina", json!({"pagina": 1})).unwrap();
            assert_eq!((&p["titulo"], &p["tom"], &p["capo"], &p["escrito"], &p["confere"]), (&json!("RIO DE LUZ"), &json!("B"), &json!(4), &json!("G"), &json!(true)));
        }
    }
    #[test]
    fn cifra_da_pasta_do_pedido_ao_desfazer() {
        let (_c, a, _m) = app("dapasta");
        let velha = cria(&a, "Rio de Luz");
        *a.pasta.lock().unwrap() = Some(Arc::new(pasta::Pasta { nome: "P".into(), quando: 1, paginas: pasta::le(pasta::teste::TEXTO) }));
        let pede = |a: &Arc<App>| web(a, "estado", json!({})).unwrap()["cifraPede"].clone();
        assert!(pede(&a).is_null(), "música que já existia não abre pergunta");
        let (id, longe) = (cria(&a, "Rio de Luz - Banda"), cria(&a, "Longe - Banda"));
        cria(&a, "Saudade - Fulano");
        assert_eq!(pede(&a), json!({"id": id, "nome": "Rio de Luz - Banda", "pagina": 1, "titulo": "RIO DE LUZ"}));
        a.painel.tocando.store(true, Relaxed);
        assert!(pede(&a).is_null());
        a.painel.tocando.store(false, Relaxed);
        let sugere = |id: &str| web(&a, "inicio", json!({})).unwrap()["biblioteca"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap()["cifraSugere"].clone();
        web(&a, "cifras_responde", json!({"id": id, "resposta": "depois"})).unwrap();
        assert_eq!((pede(&a)["id"].as_str(), sugere(&id)), (Some(longe.as_str()), json!("depois")));
        web(&a, "cifras_responde", json!({"id": longe, "resposta": "recusada"})).unwrap();
        assert_eq!((pede(&a), sugere(&longe), a.bib.ficha(&longe).unwrap().cifra_sugere.as_deref()), (Value::Null, json!("recusada"), Some("recusada")));
        assert!(web(&a, "cifras_responde", json!({"id": id, "resposta": "talvez"})).is_err());
        assert_eq!(web(&a, "cifras_procura", json!({"id": velha})).unwrap()[0]["nota"], 100);
        // "É esta": o tom gravado é o dos acordes, não o que soa
        web(&a, "abre", json!({"id": id})).unwrap();
        let r = web(&a, "cifras_usa", json!({"id": id, "pagina": 1, "versao": 0})).unwrap();
        assert_eq!((&r["cifra"]["tom"], &r["cifra"]["capo"], &r["cifra"]["versao"], &r["cifraDesfaz"]), (&json!("G"), &json!(4), &json!(1), &json!(false)));
        assert_eq!(sugere(&id), "feita");
        let v = web(&a, "inicio", json!({})).unwrap()["musica"].clone();
        assert!(v["cifra"] == r["cifra"] && v.get("cifra_antes").is_none());
        // já tem: só troca se mandarem, e dá para voltar
        assert!(web(&a, "cifras_usa", json!({"id": id, "pagina": 2, "versao": 1})).unwrap_err().contains("já tem"));
        assert_eq!(web(&a, "cifras_usa", json!({"id": id, "pagina": 2, "versao": 0, "trocar": true})).unwrap_err(), "Outra pessoa mudou a cifra");
        assert_eq!(web(&a, "cifras_usa", json!({"id": id, "pagina": 2, "versao": 1, "trocar": true})).unwrap()["cifraDesfaz"], true);
        let d = web(&a, "cifra_desfaz", json!({"id": id, "versao": 2})).unwrap();
        assert_eq!((&d["cifra"]["texto"], &d["cifra"]["versao"]), (&r["cifra"]["texto"], &json!(3)));
        // juntar: continua no tom e no capotraste de quem já estava
        let junto = format!("{}\n\nC   G\nLonge eu fui", r["cifra"]["texto"].as_str().unwrap());
        let j = web(&a, "cifras_usa", json!({"id": id, "pagina": 3, "versao": 3, "texto": junto, "trechos": [{"linha": 0, "parte": "Verso"}, {"linha": 999, "parte": "X"}]})).unwrap();
        assert_eq!((&j["cifra"]["tom"], &j["cifra"]["capo"], j["cifra"]["trechos"].as_array().unwrap().len()), (&json!("G"), &json!(4), 0));
        assert_eq!(a.bib.ficha(&id).unwrap().cifra.texto, junto);
    }
    #[test]
    fn musica_vai_para_o_tom_da_cifra() {
        let (_c, a, _m) = app("tomcifra");
        let (id, outra) = (cria(&a, "Teste"), cria(&a, "Outra"));
        let poe = |id: &str, tom: &str, capo: u8| web(&a, "cifra_salva", json!({"id": id, "texto": "G\nSanto", "tom": tom, "capo": capo})).unwrap();
        let vai = |id: &str| web(&a, "tom_cifra", json!({"id": id})).unwrap();
        web(&a, "abre", json!({"id": id})).unwrap();
        poe(&id, "A", 0);
        assert_eq!(vai(&id)["como"], "desligada");
        assert_eq!(a.bib.ficha(&id).unwrap().semis, 0);
        web(&a, "salva_ajustes", json!({"v": {"tomCifra": true}})).unwrap();
        // música em G
        for (tom, capo, n) in [("A", 0, 2), ("E", 0, -3), ("Db", 0, 6), ("Em", 0, 0), ("Gm", 0, 0), ("Bm", 0, -5), ("G", 2, 2), ("D", 5, 0)] {
            poe(&id, tom, capo);
            let r = vai(&id);
            assert_eq!((&r["semis"], &r["musica"]["semis"], a.bib.ficha(&id).unwrap().semis), (&json!(n), &json!(n), n), "{tom} capo {capo}");
        }
        // sem mudar nada, não refaz o som
        assert_eq!(vai(&id)["como"], "igual");
        poe(&id, "A", 0);
        // tocando não mexe, e a cifra continua lá
        a.painel.tocando.store(true, Relaxed);
        assert!(web(&a, "tom_cifra", json!({"id": id})).unwrap_err().contains("Pare a música"));
        a.painel.tocando.store(false, Relaxed);
        assert_eq!(a.bib.ficha(&id).unwrap().cifra.tom, "A");
        assert_eq!((&vai(&id)["antes"], &web(&a, "tom_cifra", json!({"id": id, "volta": 0})).unwrap()["semis"]), (&json!(0), &json!(0)));
        // música que não está aberta, com o tom que o app só palpitou
        let mut f = a.bib.ficha(&outra).unwrap();
        f.tom_incerto = true;
        a.bib.salva(&f).unwrap();
        poe(&outra, "F", 0);
        let r = vai(&outra);
        assert_eq!((&r["como"], &r["de"], &r["semis"], a.bib.ficha(&outra).unwrap().semis), (&json!("confira"), &json!("G"), &json!(-2), 0));
        assert_eq!(web(&a, "tom_cifra", json!({"id": outra, "certo": true})).unwrap()["musica"], Value::Null);
        let f = a.bib.ficha(&outra).unwrap();
        assert_eq!((f.semis, f.tom_incerto), (-2, false));
        web(&a, "renomeia", json!({"id": outra, "nome": "Outra", "tom": ""})).unwrap();
        assert_eq!(vai(&outra)["como"], "musica_sem_tom");
    }
    #[test]
    fn trechos_seguem_o_texto_e_o_nome_da_parte() {
        let (_c, a, _m) = app("trechos");
        let id = cria(&a, "Teste");
        let salva = |x: Value| web(&a, "cifra_salva", json!({"id": id, "texto": x["t"], "trechos": x["r"]})).unwrap()["cifra"]["trechos"].clone();
        let r = json!([{"linha": 0, "parte": "Verso"}, {"linha": 2, "parte": " Refrão "}, {"linha": 9, "parte": "Fora"}]);
        assert_eq!(salva(json!({"t": "um\ndois\ntrês", "r": r})), json!([{"linha": 0, "parte": "Verso"}, {"linha": 2, "parte": "Refrão"}]));
        // editou o texto sem mandar trechos: vão para onde as linhas foram
        assert_eq!(salva(json!({"t": "zero\num\ntrês"})), json!([{"linha": 1, "parte": "Verso"}, {"linha": 2, "parte": "Refrão"}]));
        // sem parte ("fora da música") também fica; sumiu a primeira linha, começa na seguinte
        salva(json!({"t": "um\ndois\ntrês\nquatro", "r": [{"linha": 0, "parte": "Verso"}, {"linha": 1, "parte": ""}, {"linha": 3, "parte": "Refrão"}]}));
        assert_eq!(salva(json!({"t": "um\ntrês\nquatro"})), json!([{"linha": 0, "parte": "Verso"}, {"linha": 1, "parte": ""}, {"linha": 2, "parte": "Refrão"}]));
        // a mesma linha serve a duas partes, e a repetida igual sai
        let r = json!([{"linha": 0, "parte": "Refrão 1"}, {"linha": 0, "parte": "Refrão 3"}, {"linha": 0, "parte": "Refrão 1"}, {"linha": 1, "parte": "Ponte"}]);
        let duas = json!([{"linha": 1, "parte": "Refrão 1"}, {"linha": 1, "parte": "Refrão 3"}, {"linha": 2, "parte": "Ponte"}]);
        salva(json!({"t": "um\ntrês\nquatro", "r": r}));
        assert_eq!(salva(json!({"t": "zero\num\ntrês\nquatro"})), duas);
        salva(json!({"t": "um\ntrês\nquatro", "r": [{"linha": 0, "parte": "Verso"}, {"linha": 1, "parte": ""}, {"linha": 2, "parte": "Refrão"}]}));
        web(&a, "abre", json!({"id": id})).unwrap();
        let m = |n: &str, salvar: bool| web(&a, "muda", json!({"salvar": salvar, "m": {"id": id, "bpm": 120.0, "tempos": 4, "den": 4, "inicio": 0.0, "partes": [{"nome": "Verso", "ini": 0}, {"nome": n, "ini": 96000}], "ordem": []}})).unwrap();
        m("Refrão", true);
        let v = m("Coro", true);
        assert_eq!((&v["cifra"]["trechos"][2]["parte"], &v["cifra"]["versao"]), (&json!("Coro"), &json!(8)));
        assert_eq!(web(&a, "cifra", json!({"id": id})).unwrap()["cifra"], v["cifra"]);
    }
    #[test]
    fn importa_zip_pela_rede() {
        if !compacto::teste::tem() {
            return;
        }
        let (c, a, _m) = app("zip");
        let l = a.bib.raiz.join("lugar");
        std::fs::create_dir_all(&l).unwrap();
        a.lugares.lock().unwrap().fixos = vec![explorador::Lugar { nome: "L".into(), caminho: l.clone() }];
        // um segundo de silêncio em wav
        let mut w = b"RIFF".to_vec();
        w.extend(96036u32.to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        w.extend(48000u32.to_le_bytes());
        w.extend(96000u32.to_le_bytes());
        w.extend(b"\x02\0\x10\0data");
        w.extend(96000u32.to_le_bytes());
        w.extend(vec![0; 96000]);
        let z = l.join("Rio de Luz.zip");
        std::fs::write(&z, compacto::teste::zip(&[("Pacote/Baixo.wav", &w, 0o100644, false), ("Pacote/Bateria.wav", &w, 0o100644, false)])).unwrap();
        std::fs::write(l.join("ruim.7z"), b"nada").unwrap();
        let fora = a.bib.raiz.join("fora.zip");
        std::fs::copy(&z, &fora).unwrap();
        let pede = |p: &Path| web(&a, "importa", json!({"caminhos": [p.to_string_lossy()]}));
        assert!(pede(&fora).is_err(), "fora dos lugares");
        a.painel.tocando.store(true, Relaxed);
        assert!(pede(&z).unwrap_err().contains("parar"));
        a.painel.tocando.store(false, Relaxed);
        assert_eq!(web(&a, "inicio", json!({})).unwrap()["abreZip"], true);
        web(&a, "importa", json!({"caminhos": [l.join("ruim.7z").to_string_lossy(), z.to_string_lossy()]})).unwrap();
        let r = (0..600).find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            a.importou.lock().unwrap().clone()
        }).expect("não terminou");
        assert!(r["nomes"] == json!(["Rio de Luz"]) && r["erro"].as_str().unwrap().contains("ruim.7z"), "{r}");
        assert_eq!(a.bib.ficha("Rio de Luz").unwrap().faixas.len(), 2);
        assert!(!a.bib.raiz.join("abrindo").exists() && z.exists());
        drop(c);
    }
    /// Alguém dá play enquanto outra música (ou o som de outro tom) ainda é preparada.
    #[test]
    fn play_no_meio_nao_e_cortado() {
        let (_c, a, mut m) = app("nomeio");
        let ids: Vec<String> = ["Um", "Dois"].iter().map(|n| cria(&a, n)).collect();
        web(&a, "abre", json!({"id": ids[0]})).unwrap();
        let mut som = [0f32; 960];
        let mut no_meio = |a: &Arc<App>, m: &mut Motor, c: &'static str, v: Value| {
            m.preenche(&mut som, 2);
            let d = a.disco.lock().unwrap(); // segura a troca bem no fim da preparação
            let b = a.clone();
            let t = std::thread::spawn(move || web(&b, c, v));
            std::thread::sleep(Duration::from_millis(700));
            web(a, "faz", json!({"o": "toca"})).unwrap();
            drop(d);
            let r = t.join().unwrap();
            for _ in 0..20 {
                m.preenche(&mut som, 2);
            }
            assert!(a.painel.tocando.load(Relaxed), "{c} cortou a música");
            assert_eq!(a.aberta.lock().unwrap().as_ref().unwrap().0.id, "Um");
            web(a, "faz", json!({"o": "para"})).unwrap();
            for _ in 0..20 {
                m.preenche(&mut som, 2);
            }
            assert!(!a.painel.tocando.load(Relaxed));
            r
        };
        assert!(no_meio(&a, &mut m, "abre", json!({"id": ids[1]})).unwrap_err().contains("Começaram a tocar"));
        assert!(no_meio(&a, &mut m, "tom", json!({"id": ids[0], "semis": 2})).unwrap_err().contains("Começaram a tocar"));
        assert_eq!(a.bib.ficha(&ids[0]).unwrap().semis, 0);
        // logo depois do play, antes de o som começar, também não troca nem apaga
        web(&a, "faz", json!({"o": "toca"})).unwrap();
        assert!(web(&a, "abre", json!({"id": ids[1]})).is_err() && web(&a, "apaga", json!({"id": ids[0]})).is_err());
        web(&a, "faz", json!({"o": "para"})).unwrap();
        // o programa não troca sozinho a música que alguém acabou de abrir
        assert!(abre_sozinho(&a, &ids[1], None).is_err());
        web(&a, "abre", json!({"id": ids[1]})).unwrap();
    }
    #[test]
    fn todo_trabalho_demorado_avisa_o_fim() {
        let (_c, a, _m) = app("feito");
        for (i, c) in DEMORAM.iter().filter(|c| !["fala", "antigas_procura"].contains(c)).enumerate() {
            assert!(web(&a, c, json!({"id": "nada"})).is_err());
            let f = a.feito.lock().unwrap().clone().unwrap();
            assert_eq!((f["c"].as_str(), f["n"].as_u64(), f["ok"].as_bool()), (Some(*c), Some(i as u64 + 1), Some(false)));
        }
    }
    #[test]
    fn sem_lixeira_a_apagada_nao_volta() {
        let (_c, a, _m) = app("semlixo");
        let ids: Vec<String> = ["Um", "Dois"].iter().map(|n| cria(&a, n)).collect();
        std::fs::write(a.bib.raiz.join("musicas").join(&ids[0]).join("sem_lixeira"), b"").unwrap();
        web(&a, "apaga", json!({"id": ids[0]})).unwrap();
        web(&a, "apaga", json!({"id": ids[1]})).unwrap();
        assert!(a.bib.todas().is_empty() && a.arq("apagadas").join(&ids[0]).exists());
        web(&a, "apaga_desfaz", json!({"id": ids[1]})).unwrap();
        // mesmo nome outra vez: as duas ficam guardadas
        assert_eq!(cria(&a, "Um"), ids[0]);
        web(&a, "apaga", json!({"id": ids[0]})).unwrap();
        assert!(a.arq("apagadas").join(format!("{} (1)", ids[0])).exists() && a.arq("apagadas").join(&ids[0]).exists());
        std::fs::remove_file(a.arq("apagadas").join(format!("{} (1)", ids[0])).join("sem_lixeira")).unwrap();
        std::fs::remove_dir_all(a.arq("apagadas")).unwrap();
    }
    #[test]
    fn apaga_tudo_ate_o_original() {
        let (c, a, _m) = app("tudo");
        let b = c.0.join("lugar/Multitracks");
        let faz = |pasta: &str, nomes: &[&str]| {
            let p = b.join(pasta);
            std::fs::create_dir_all(&p).unwrap();
            nomes.iter().for_each(|n| som(&p.join(n)));
            p
        };
        let importa = |p: &Path| pc(&a, "importa", json!({"caminhos": [p]})).unwrap()[0]["id"].as_str().unwrap().to_string();
        let ve = |id: &str| web(&a, "apaga_tudo_ve", json!({"id": id})).unwrap();
        let vai = |id: &str, palavra: &str, conta: &Value| web(&a, "apaga_tudo", json!({"id": id, "palavra": palavra, "conta": conta}));
        let p = faz("Emaús - Morada/MultiTracks", &["Baixo.wav", "Voz.wav"]);
        std::fs::write(b.join("Emaús - Morada/capa.jpg"), b"x").unwrap();
        let vizinha = faz("Moisés", &["Baixo.wav"]);
        let (id, fica) = (importa(&p), importa(&vizinha));
        // uma cópia dela, apagada do jeito comum, e a mesma gravação duas vezes no programa
        let copia = importa(&p);
        assert_ne!(copia, id);
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "A", "ids": [id, fica]}]}})).unwrap();
        // com outra música usando os mesmos áudios, eles ficam
        let v = ve(&id);
        assert!(v["alvos"].as_array().unwrap().is_empty() && v["outras"].as_array().unwrap().len() == 1, "{v}");
        web(&a, "apaga", json!({"id": copia})).unwrap();
        let v = ve(&id);
        let x = &v["alvos"][0];
        assert!(v["alvos"].as_array().unwrap().len() == 1 && x["pasta"] == true && x["arquivos"] == 3 && x["extras"] == 1 && x["onde"].as_str().unwrap().ends_with("Morada"), "{v}");
        // sem a palavra certa, nada
        for t in ["", "deletar", "APAGAR"] {
            assert!(vai(&id, t, &v["conta"]).unwrap_err().contains("DELETAR"));
        }
        // entrou um arquivo na pasta depois de a lista aparecer: mostra de novo antes
        std::fs::write(p.join("novo.txt"), b"x").unwrap();
        assert!(vai(&id, "DELETAR", &v["conta"]).unwrap_err().contains("Nada foi apagado"));
        assert!(p.join("Voz.wav").is_file() && a.bib.ficha(&id).is_ok());
        vai(&id, "DELETAR", &ve(&id)["conta"]).unwrap();
        assert!(!b.join("Emaús - Morada").exists() && b.is_dir() && vizinha.join("Baixo.wav").is_file());
        assert!(!a.bib.pasta(&id).unwrap().exists() && !a.bib.prontas(&id).exists());
        assert_eq!(std::fs::read_dir(a.arq("apagadas")).unwrap().count(), 0, "sobrou a cópia do Desfazer");
        assert_eq!((a.repertorios()["listas"][0]["ids"].clone(), a.bib.todas().len()), (json!([fica]), 1));
        assert!(std::fs::read_dir(a.arq("musicas")).unwrap().count() == 1);
        // a pasta dela guarda outra música, que nem está no programa: só saem os áudios dela, mesmo os somente leitura
        let solta = faz("Variadas", &["Santo.wav", "Coro.wav"]);
        let (s, outra) = (importa(&solta), faz("Variadas/Aline", &["Baixo.wav"]));
        let mut q = solta.join("Santo.wav").metadata().unwrap().permissions();
        q.set_readonly(true);
        std::fs::set_permissions(solta.join("Santo.wav"), q).unwrap();
        let v = ve(&s);
        assert!(v["alvos"].as_array().unwrap().len() == 2 && v["alvos"][0]["pasta"] == false, "{v}");
        vai(&s, "DELETAR", &v["conta"]).unwrap();
        assert!(!solta.join("Santo.wav").exists() && !solta.join("Coro.wav").exists() && outra.join("Baixo.wav").is_file());
        // HD desligado: a lista avisa, e o resto sai
        std::fs::rename(&vizinha, b.join("longe")).unwrap();
        let v = ve(&fica);
        assert!(v["alvos"].as_array().unwrap().is_empty() && v["faltam"].as_array().unwrap().len() == 1, "{v}");
        vai(&fica, "DELETAR", &v["conta"]).unwrap();
        assert!(b.join("longe/Baixo.wav").is_file() && a.bib.todas().is_empty());
    }
    #[test]
    fn apaga_e_desfaz() {
        let (_c, a, _m) = app("desfaz");
        let ids: Vec<String> = ["Um", "Dois", "Três"].iter().map(|n| cria(&a, n)).collect();
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "A", "ids": ids}, {"nome": "B", "ids": [ids[1]]}]}})).unwrap();
        web(&a, "abre", json!({"id": ids[1]})).unwrap();
        web(&a, "apaga", json!({"id": ids[1]})).unwrap();
        assert_eq!((a.bib.todas().len(), a.repertorios()["listas"][1]["ids"].clone()), (2, json!([])));
        web(&a, "apaga_desfaz", json!({"id": ids[1]})).unwrap();
        let r = a.repertorios();
        assert_eq!((&r["listas"][0]["ids"], &r["listas"][1]["ids"], a.bib.todas().len()), (&json!(ids), &json!([ids[1]]), 3));
        assert!(web(&a, "apaga_desfaz", json!({"id": ids[1]})).is_err());
    }
    #[test]
    fn proxima_e_primeira_sem_janela() {
        let (_c, a, _m) = app("proxima");
        let ids: Vec<String> = ["Zé", "Ana", "Bia"].iter().map(|n| cria(&a, n)).collect();
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "A", "ids": ["sumiu", ids[0], ids[2]]}, {"nome": "B", "ids": [ids[2], ids[1]]}]}})).unwrap();
        pc(&a, "salva_ajustes", json!({"v": {"proxima": true, "mestre": 0.5, "click": true, "padVol": 0.3}})).unwrap();
        let aberta = || a.aberta.lock().unwrap().as_ref().map(|x| x.0.id.clone()).unwrap();
        prepara(&a);
        assert_eq!(aberta(), ids[0]);
        assert_eq!([&a.painel.mestre, &a.painel.vol[PAD]].map(|x| f32::from_bits(x.load(Relaxed))), [0.5, 0.3]);
        assert!(a.painel.click.load(Relaxed) && !a.painel.tocando.load(Relaxed));
        let acabou = |o: &str| {
            faz(&a, o, None).unwrap();
            a.mandou.lock().unwrap().1 = Instant::now() - Duration::from_secs(5);
            *a.play.lock().unwrap() = None;
            vai_para_a_proxima(&a);
            aberta()
        };
        assert_eq!(acabou("para"), ids[0], "quem parou não quer a próxima");
        assert_eq!(acabou("toca"), ids[2]);
        assert_eq!(acabou("toca"), ids[2], "era a última");
        // aberta a partir de outro repertório, segue nele; sem mudar a versão de quem está editando
        let versao = a.repertorios()["versao"].clone();
        web(&a, "abre", json!({"id": ids[2], "lista": "B"})).unwrap();
        assert_eq!((acabou("toca"), a.repertorios()["versao"].clone()), (ids[1].clone(), versao));
        web(&a, "abre", json!({"id": ids[1], "lista": ""})).unwrap();
        assert_eq!(acabou("toca"), ids[2], "todas, por nome");
        // depois de reiniciar volta na mesma
        std::fs::write(a.arq("volta.json"), json!({"id": ids[0]}).to_string()).unwrap();
        *a.aberta.lock().unwrap() = None;
        prepara(&a);
        assert!(aberta() == ids[0] && !a.arq("volta.json").exists());
    }
    #[test]
    fn token_do_holyrics_nao_vai_para_endereco_novo() {
        let (_c, a, _m) = app("token");
        *a.holy.cfg.lock().unwrap() = holy::Config { ligado: false, endereco: "192.168.0.5".into(), token: "segredo".into() };
        let pede = |e: &str, t: &str| web(&a, "holy", json!({"ligado": false, "endereco": e, "token": t}));
        let liga = |e: &str, t: &str| web(&a, "holy", json!({"ligado": true, "endereco": e, "token": t}));
        assert!(liga("192.168.0.66", "").unwrap_err().contains("token de novo"));
        assert!(liga("", "").unwrap_err().contains("token de novo"));
        for e in ["8.8.8.8", "site.com", "site.com:80", "192.168.0.5@site.com"] {
            assert!(liga(e, "outro").unwrap_err().contains("número de IP"), "{e}");
        }
        let r = pede("http://192.168.0.5:8091/", "").unwrap();
        assert!(r["temToken"] == true && !r.to_string().contains("segredo"));
        pede("192.168.0.66", "outro").unwrap();
        assert_eq!(a.holy.cfg.lock().unwrap().token, "outro");
        // salvo por nome no computador: continua valendo, e desligar funciona com qualquer coisa escrita
        *a.holy.cfg.lock().unwrap() = holy::Config { ligado: true, endereco: "Som-PC".into(), token: "segredo".into() };
        assert!(holy_da_rede(&a.holy.cfg.lock().unwrap(), "som-pc:8091", None).is_ok());
        assert_eq!(pede("site.com", "x").unwrap()["ligado"], false);
        let c = a.holy.cfg.lock().unwrap();
        assert_eq!((c.ligado, c.endereco.as_str(), c.token.as_str()), (false, "Som-PC", "segredo"));
    }
    #[test]
    fn ajustes_da_rede_nao_trocam_a_saida() {
        let (_c, a, _m) = app("ajustes");
        pc(&a, "salva_ajustes", json!({"v": {"aparelho": "Mesa", "saida": 1, "contar": 1}})).unwrap();
        web(&a, "salva_ajustes", json!({"v": {"aparelho": "Outro", "saida": 0, "contar": 2}})).unwrap();
        assert_eq!(a.le("ajustes.json"), json!({"aparelho": "Mesa", "saida": 1, "contar": 2}));
        assert_eq!(*a.ctl.quer.lock().unwrap(), "Mesa");
        assert!(web(&a, "salva_ajustes", json!({})).is_err());
        web(&a, "saida_som", json!({"aparelho": "Outro", "saida": 0})).unwrap();
        assert_eq!(a.le("ajustes.json"), json!({"aparelho": "Outro", "saida": 0, "contar": 2}));
        assert!(web(&a, "saida_som", json!({"aparelho": "Outro", "saida": 9})).is_err());
    }
    #[test]
    fn mute_all_e_dim_nao_mexem_no_fader_nem_ficam_presos() {
        let (_c, a, _m) = app("geral");
        let g = |v: Value| geral(&v);
        assert_eq!([g(json!({"mestre": 0.5})), g(json!({"mestre": 0.5, "mudoGeral": true, "dim": true})), g(json!({"mestre": 0.5, "dim": true}))], [0.5, 0.0, 0.21]);
        pc(&a, "salva_ajustes", json!({"v": {"mestre": 0.7, "mudoGeral": true, "dim": true, "padMudo": true}})).unwrap();
        solta_geral(&a.bib.raiz);
        assert_eq!(a.le("ajustes.json"), json!({"mestre": 0.7, "mudoGeral": false, "dim": false, "padMudo": false}));
    }
    #[test]
    fn repertorio_com_versao_antiga_e_recusado() {
        let (_c, a, _m) = app("versao");
        let l = |n: &[&str]| n.iter().map(|x| json!({"nome": x, "ids": []})).collect::<Vec<_>>();
        assert_eq!(pc(&a, "inicio", json!({})).unwrap()["repertorios"]["versao"], 0);
        assert_eq!(pc(&a, "salva_repertorios", json!({"base": 0, "v": {"atual": 1, "deTodas": true, "listas": l(&["A", "B"])}})).unwrap(), json!({"versao": 1}));
        assert_eq!(web(&a, "salva_repertorios", json!({"base": 0, "v": {"listas": l(&["X"])}})).unwrap_err(), "O repertório mudou em outra tela");
        assert!(web(&a, "salva_repertorios", json!({"base": 1, "v": {"listas": 3}})).is_err());
        assert!(web(&a, "salva_repertorios", json!({"base": 1})).is_err());
        // o celular pôs um repertório na frente e estava vendo outro: o do computador continua sendo o B
        assert_eq!(web(&a, "salva_repertorios", json!({"base": 1, "v": {"atual": 0, "deTodas": false, "listas": l(&["Novo", "A", "B"])}})).unwrap()["versao"], 2);
        let r = a.repertorios();
        assert_eq!((&r["atual"], &r["deTodas"], &r["versao"]), (&json!(2), &json!(true), &json!(2)));
    }
    /// Conteúdo de cada arquivo de música dentro de `p`.
    fn conteudo(p: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut m = std::collections::BTreeMap::new();
        for d in std::fs::read_dir(p.join("musicas")).into_iter().flatten().flatten() {
            for x in std::fs::read_dir(d.path()).unwrap().flatten() {
                m.insert(format!("{}/{}", d.file_name().to_string_lossy(), x.file_name().to_string_lossy()), std::fs::read(x.path()).unwrap());
            }
        }
        m
    }
    #[test]
    fn musicas_mudam_de_disco_e_voltam() {
        let (c, a, _m) = app("lugar");
        som(&c.0.join("lugar/Música 2/01 Baixo.wav"));
        let id = pc(&a, "importa", json!({"caminhos": [c.0.join("lugar/Música 2").to_string_lossy()]})).unwrap()[0]["id"].as_str().unwrap().to_string();
        vira_antiga(&a, &id);
        let outra = cria(&a, "Outra");
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "A", "ids": [id, outra]}]}})).unwrap();
        web(&a, "abre", json!({"id": id})).unwrap();
        let antes = conteudo(&a.bib.raiz);
        let hd = c.0.join("lugar");
        let vai = json!({"caminho": hd.to_string_lossy()});
        // fora dos lugares, tocando, dentro da própria pasta e na nuvem: nada muda
        assert!(web(&a, "lugar_muda", json!({"caminho": c.0.join("fora").to_string_lossy()})).is_err());
        assert!(web(&a, "lugar_muda", json!({})).is_err());
        a.painel.tocando.store(true, Relaxed);
        assert!(web(&a, "lugar_muda", vai.clone()).is_err());
        a.painel.tocando.store(false, Relaxed);
        assert!(pc(&a, "lugar_muda", json!({"caminho": a.bib.raiz.join("musicas").to_string_lossy()})).is_err());
        let nuvem = c.0.join("OneDrive - Igreja");
        std::fs::create_dir_all(&nuvem).unwrap();
        assert!(pc(&a, "lugar_muda", json!({"caminho": nuvem.to_string_lossy()})).unwrap_err().contains("internet"));
        assert!(!a.bib.casa.fora() && conteudo(&a.bib.raiz) == antes);
        // vai: uma cópia só, igual, e a música aberta continua aberta
        let r = web(&a, "lugar_muda", vai.clone()).unwrap();
        // no Windows, a que estava aberta ainda está presa: sai quando o programa abrir de novo
        assert_eq!((&r["foram"], &r["ficaram"], &r["sobrou"]), (&json!(2), &json!([]), &json!(cfg!(windows) as u8)));
        let la = hd.join("Multitrack");
        assert_eq!(a.bib.todas().len(), 2);
        esvazia(&a);
        drop(_m);
        App::novo(a.bib.raiz.clone()).unwrap();
        assert!(conteudo(&la) == antes && conteudo(&a.bib.raiz).is_empty() && !la.join("chegando").exists());
        assert_eq!(a.aberta.lock().unwrap().as_ref().map(|x| x.0.id.clone()), Some(id.clone()));
        assert!(web(&a, "lugar_muda", vai).unwrap_err().contains("já estão"));
        let i = web(&a, "lugar", json!({})).unwrap();
        assert!(i["fora"] == true && i["ligado"] == true && i["bytes"].as_u64() == Some(antes.values().map(|b| b.len() as u64).sum()), "{i}");
        // o programa que abre depois acha as músicas lá
        let (b, _m2, _) = App::novo(a.bib.raiz.clone()).unwrap();
        assert_eq!(b.bib.todas().len(), 2);
        // de volta
        solta(&a, &mut a.aberta.lock().unwrap()).unwrap();
        esvazia(&a);
        let r = web(&a, "lugar_muda", json!({"volta": true})).unwrap();
        assert_eq!((&r["foram"], &r["sobrou"]), (&json!(2), &json!(0)));
        assert!(conteudo(&a.bib.raiz) == antes && conteudo(&la).is_empty() && !a.bib.casa.fora() && !a.arq("lugar.json").exists());
    }
    #[test]
    fn hd_desligado_nao_perde_repertorio() {
        let (c, a, _m) = app("semhd");
        let id = cria(&a, "Uma");
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "A", "ids": [id]}]}})).unwrap();
        pc(&a, "lugar_muda", json!({"caminho": c.0.join("lugar").to_string_lossy()})).unwrap();
        web(&a, "abre", json!({"id": id})).unwrap();
        let (la, longe) = (c.0.join("lugar/Multitrack"), c.0.join("lugar/desligado"));
        let versao = a.repertorios()["versao"].clone();
        // solta a música antes, que é o que o Windows exige para a pasta sair do lugar
        solta(&a, &mut a.aberta.lock().unwrap()).unwrap();
        std::fs::rename(&la, &longe).unwrap();
        olha_hd(&a);
        assert_eq!(web(&a, "estado", json!({})).unwrap()["semHD"], true);
        assert!(web(&a, "inicio", json!({})).unwrap()["biblioteca"].as_array().unwrap().is_empty());
        let vazia = json!({"base": versao, "v": {"atual": 0, "listas": [{"nome": "A", "ids": []}]}});
        assert_eq!(web(&a, "salva_repertorios", vazia.clone()).unwrap_err(), lugar::SEM_HD);
        for (k, v) in [("cria", json!({"nome": "X", "tom": "", "bpm": 100.0, "tempos": 4, "den": 4, "compassos": 8})), ("abre", json!({"id": id})), ("apaga", json!({"id": id}))] {
            assert_eq!(web(&a, k, v).unwrap_err(), lugar::SEM_HD, "{k}");
        }
        assert!(!la.exists(), "nada pode nascer no lugar do HD");
        // outro disco no mesmo caminho não é o nosso
        std::fs::create_dir_all(la.join("musicas")).unwrap();
        olha_hd(&a);
        assert!(a.sem_hd.load(Relaxed));
        std::fs::remove_dir_all(&la).unwrap();
        // voltou: a lista está inteira, a música abre sozinha e a tela atrasada não grava por cima
        std::fs::rename(&longe, &la).unwrap();
        olha_hd(&a);
        assert_eq!(web(&a, "estado", json!({})).unwrap()["semHD"], false);
        assert_eq!(a.repertorios()["listas"][0]["ids"], json!([id]));
        assert!(a.aberta.lock().unwrap().is_some());
        assert!(web(&a, "salva_repertorios", vazia).unwrap_err().contains("mudou em outra tela"));
        // perdeu o HD de vez: dá para seguir sem ele
        solta(&a, &mut a.aberta.lock().unwrap()).unwrap();
        std::fs::rename(&la, &longe).unwrap();
        olha_hd(&a);
        web(&a, "lugar_muda", json!({"volta": true})).unwrap();
        assert!(!a.sem_hd.load(Relaxed));
        cria(&a, "Nova");
    }
    #[test]
    fn mudanca_parada_ou_repetida_nao_estraga() {
        let (c, a, _m) = app("parada");
        let id = cria(&a, "Uma");
        let (antes, la) = (conteudo(&a.bib.raiz), c.0.join("lugar/Multitrack"));
        assert!(a.bib.casa.copia(&la, &|| false, &|_| {}).is_err());
        assert!(!la.exists() && conteudo(&a.bib.raiz) == antes);
        // o que mudou durante a cópia também vai
        let m = a.bib.casa.copia(&la, &|| true, &|_| {}).unwrap();
        pc(&a, "renomeia", json!({"id": id, "nome": "Nome novo", "tom": "D"})).unwrap();
        cria(&a, "Entrou agora");
        let (foram, _) = a.bib.casa.troca(&m).unwrap();
        assert_eq!((foram.len(), m.limpa(&foram)), (2, 0));
        drop(m);
        assert_eq!(a.bib.ficha(&id).unwrap().nome, "Nome novo");
        // outro computador, mesmo HD: a de lá vale e a daqui não some
        let (b, _m2, _) = App::novo(c.0.join("app2")).unwrap();
        let b = Arc::new(b);
        assert_eq!((cria(&b, "Uma"), cria(&b, "Só daqui")), (id.clone(), "Só daqui".to_string()));
        let r = pc(&b, "lugar_muda", json!({"caminho": c.0.join("lugar").to_string_lossy()})).unwrap();
        assert_eq!((&r["foram"], &r["ficaram"]), (&json!(1), &json!([id])));
        assert_eq!((b.bib.ficha(&id).unwrap().nome.as_str(), b.bib.todas().len()), ("Nome novo", 3));
        assert!(c.0.join("app2/musicas").join(&id).join("musica.json").exists());
        assert_eq!(a.bib.todas().len(), 3, "o primeiro computador continua reconhecendo o HD");
    }
    #[test]
    fn importa_pela_rede() {
        let (c, a, _m) = app("importa");
        let p = |s: &str| c.0.join(s).to_string_lossy().to_string();
        std::fs::remove_file(c.0.join("lugar/Música 2/01 Baixo.wav")).unwrap();
        som(&c.0.join("lugar/Música 2/Baixo.wav"));
        std::fs::write(c.0.join("lugar/Música 10/ruim.wav"), b"nada").unwrap();
        pc(&a, "salva_repertorios", json!({"v": {"atual": 0, "listas": [{"nome": "Culto", "ids": []}]}})).unwrap();
        assert!(web(&a, "importa", json!({"caminhos": [p("fora")], "lista": "Culto"})).is_err());
        assert!(web(&a, "importa", json!({"caminhos": [p("lugar")], "lista": "Sumiu"})).is_err());
        a.painel.tocando.store(true, Relaxed);
        assert_eq!(web(&a, "importa", json!({"caminhos": [p("lugar")]})).unwrap_err(), "Espere a música parar");
        a.painel.tocando.store(false, Relaxed);
        {
            let _v = a.vez().unwrap();
            assert!(web(&a, "importa", json!({"caminhos": [p("lugar")]})).unwrap_err().contains("andamento"));
            assert!(pc(&a, "importa", json!({"caminhos": [p("lugar")]})).unwrap_err().contains("andamento"));
        }
        let rev = a.mudancas.lock().unwrap().0;
        assert_eq!(web(&a, "importa", json!({"caminhos": [p("lugar")], "lista": "Culto"})).unwrap(), json!({"comecou": true, "n": 1, "musicas": 2}));
        let r = espera(&a);
        assert_eq!((&r["n"], &r["ok"], r["nomes"].as_array().unwrap().len()), (&json!(1), &json!(false), 1), "{r}");
        assert!(r["erro"].as_str().unwrap().contains("Música 10"), "{r}");
        let id = a.bib.todas()[0].id.clone();
        assert_eq!(a.repertorios()["listas"][0]["ids"], json!([id]));
        // quem pediu também precisa se atualizar
        let e = web(&a, "estado", json!({"desde": rev})).unwrap();
        assert!(e["outros"] == true && e["importou"]["n"] == 1 && e["progresso"] == "", "{e}");
        // lista vazia é "Só em Todas as músicas": entra sem mexer em repertório
        let antes = a.repertorios();
        assert_eq!(web(&a, "importa", json!({"caminhos": [p("lugar/Música 2")], "lista": ""})).unwrap()["n"], 2);
        assert_eq!((&espera(&a)["ok"], a.repertorios()), (&json!(true), antes));
        // outra, cancelada antes de começar a música
        assert_eq!(web(&a, "importa", json!({"caminhos": [p("lugar/Música 2")]})).unwrap()["n"], 3);
        web(&a, "cancela_importa", json!({})).unwrap();
        assert_eq!(espera(&a)["n"], 3);
    }
    #[test]
    fn cifra_salva_aberta_e_fechada() {
        let (_c, a, _m) = app("cifra");
        let id = cria(&a, "Teste");
        let salva = |x: Value| {
            let mut v = json!({"id": id, "texto": "[Refrão]\nG\nSanto\nSenhor", "tom": "F#", "capo": 2, "marcas": [{"ini": 200, "linha": 3}, {"ini": 100, "linha": 2}, {"ini": 300, "linha": 99}]});
            x.as_object().unwrap().iter().for_each(|(k, y)| v[k] = y.clone());
            web(&a, "cifra_salva", v)
        };
        // fechada
        let r = salva(json!({"versao": 0})).unwrap();
        assert_eq!(r["cifra"]["marcas"], json!([{"ini": 100, "linha": 2}, {"ini": 200, "linha": 3}]));
        assert_eq!(r["cifra"]["apertada"], json!(false)); // marca sem ninguém ter apertado é palpite antigo
        assert_eq!((&r["cifra"]["tom"], &r["cifra"]["versao"], r["cifraLinhas"].as_array().unwrap().len()), (&json!("Gb"), &json!(1), 3));
        assert_eq!(web(&a, "cifra", json!({"id": id})).unwrap(), r);
        assert_eq!(web(&a, "estado", json!({})).unwrap()["cifraV"], Value::Null);
        // aberta e com partes mexidas sem salvar
        let v = web(&a, "abre", json!({"id": id})).unwrap();
        assert_eq!((v["cifra"].clone(), v["cifraLinhas"].clone()), (r["cifra"].clone(), r["cifraLinhas"].clone()));
        let m = json!({"id": id, "bpm": 120.0, "tempos": 4, "den": 4, "inicio": 0.0, "partes": [{"nome": "Refrão", "ini": 0}], "ordem": []});
        assert_eq!(web(&a, "muda", json!({"m": m, "salvar": false})).unwrap()["cifra"], r["cifra"]);
        assert_eq!(salva(json!({"versao": 0})).unwrap_err(), "Outra pessoa mudou a cifra");
        let rev = a.mudancas.lock().unwrap().0;
        assert_eq!(salva(json!({"versao": 1, "capo": 3})).unwrap()["cifra"]["versao"], 2);
        assert_eq!(a.mudancas.lock().unwrap().0, rev, "salvar a cifra não recarrega as telas");
        assert_eq!(web(&a, "estado", json!({})).unwrap()["cifraV"], 2);
        let f = a.bib.ficha(&id).unwrap();
        assert_eq!((f.cifra.capo, f.partes.len()), (3, 0));
        assert_eq!(a.previa.lock().unwrap().as_ref().map(|p| (p.cifra.capo, p.partes.len())), Some((3, 1)));
        // salvar as partes não apaga a cifra
        web(&a, "muda", json!({"m": m, "salvar": true})).unwrap();
        assert_eq!(a.bib.ficha(&id).unwrap().cifra.capo, 3);
        // marcada com a música em outra velocidade
        assert_eq!(salva(json!({"veloc": 0.5})).unwrap()["cifra"]["marcas"][0]["ini"], 50);
        for x in [json!({"capo": 12}), json!({"tom": "xis"}), json!({"texto": "a".repeat(cifra::MAIOR + 1)}), json!({"marcas": [{"ini": 1, "linha": -1}]})] {
            assert!(salva(x).is_err());
        }
        assert_eq!(salva(json!({"apertada": true})).unwrap()["cifra"]["apertada"], json!(true));
        assert_eq!(salva(json!({"dividida": true, "trechos": []})).unwrap()["cifra"]["dividida"], json!(false));
        assert_eq!(salva(json!({"apertada": true, "marcas": []})).unwrap()["cifra"]["apertada"], json!(false));
        let e = web(&a, "cifra_encaixa", json!({"id": id, "texto": "[Refrão]\nG\nSanto"})).unwrap();
        assert_eq!((&e["como"], &e["marcas"], &e["sobrou"], &e["tom"]), (&json!("partes"), &json!([{"ini": 0, "linha": 2}]), &json!(0), &json!("G")));
    }
    #[test]
    fn varias_cifras_na_mesma_musica() {
        let (_c, a, _m) = app("varias");
        let id = cria(&a, "Teste");
        let pede = |c: &str, x: Value| {
            let mut v = json!({"id": id});
            x.as_object().unwrap().iter().for_each(|(k, y)| v[k] = y.clone());
            web(&a, c, v)
        };
        let marca = |ini: i64| json!([{"ini": ini, "linha": 1}]);
        pede("cifra_salva", json!({"texto": "G\nSanto", "tom": "G", "marcas": marca(48000), "apertada": true, "versao": 0})).unwrap();
        // ficha com uma cifra só continua como nas versões antigas
        let antiga: Value = serde_json::from_slice(&std::fs::read(a.bib.raiz.join("musicas").join(&id).join("musica.json")).unwrap()).unwrap();
        assert!(antiga.get("cifrasOutras").is_none() && antiga.get("cifraNome").is_none(), "{antiga}");
        abre(&a, &id).unwrap();
        let v0 = web(&a, "estado", json!({})).unwrap()["cifraV"].clone();
        assert_eq!(v0, 1);
        let r = pede("cifra_outra", json!({"acao": "cria", "nome": "  Guitarra "})).unwrap();
        let q = r["qual"].clone();
        assert_eq!((&q, &r["cifras"][1]["nome"], &r["cifra"]["texto"]), (&json!(1), &json!("Guitarra"), &json!("")));
        assert_ne!(web(&a, "estado", json!({})).unwrap()["cifraV"], v0);
        for n in ["guitarra", "", "  "] {
            assert!(pede("cifra_outra", json!({"acao": "cria", "nome": n})).is_err(), "{n:?}");
        }
        // cada uma com o texto, o tom, o capotraste e a marcação dela
        let v = r["cifra"]["versao"].clone();
        let r = pede("cifra_salva", json!({"qual": q, "texto": "E\nSanto", "tom": "E", "capo": 3, "marcas": marca(96000), "apertada": true, "versao": v})).unwrap();
        assert_eq!((&r["cifras"][0]["cifra"]["tom"], &r["cifras"][1]["cifra"]["tom"], &r["cifras"][1]["cifra"]["capo"]), (&json!("G"), &json!("E"), &json!(3)));
        assert_eq!(pede("cifra", json!({"qual": q})).unwrap(), r);
        assert_eq!(web(&a, "estado", json!({})).unwrap()["cifraV"], r["cifraV"]);
        assert_eq!(pede("cifra_salva", json!({"qual": q, "texto": "x", "versao": v})).unwrap_err(), "Outra pessoa mudou a cifra");
        // não mexer nos acordes: liga só nesta, e salvar outra coisa não desliga
        let r = pede("cifra_salva", json!({"qual": q, "texto": "E\nSanto", "tom": "E", "capo": 3, "marcas": marca(96000), "apertada": true, "fixa": true})).unwrap();
        assert_eq!((&r["cifras"][0]["cifra"]["fixa"], &r["cifras"][1]["cifra"]["fixa"]), (&json!(false), &json!(true)));
        let r = pede("cifra_salva", json!({"qual": q, "texto": "E\nSanto", "tom": "E", "capo": 3, "marcas": marca(96000), "apertada": true})).unwrap();
        assert_eq!(r["cifra"]["fixa"], true);
        // texto de foto guarda a de antes, só nela
        let r = pede("cifra_salva", json!({"qual": q, "texto": "A\nSanto", "guarda": true, "marcas": marca(96000), "apertada": true})).unwrap();
        assert_eq!((&r["cifras"][0]["cifraDesfaz"], &r["cifras"][1]["cifraDesfaz"]), (&json!(false), &json!(true)));
        let r = pede("cifra_desfaz", json!({"qual": q})).unwrap();
        assert_eq!((&r["cifra"]["texto"], &r["cifras"][0]["cifra"]["texto"]), (&json!("E\nSanto"), &json!("G\nSanto")));
        // a velocidade leva as marcas de todas, e mudar o nome da parte também
        let mut f = a.bib.ficha(&id).unwrap();
        (f.bpm, f.duracao) = (100.0, 480000);
        f.acelera(125.0).unwrap();
        assert_eq!((f.cifra.marcas[0].ini, f.outras[0].cifra.marcas[0].ini, f.outras[0].antes.as_ref().unwrap().marcas[0].ini), (38400, 76800, 76800));
        // a tela não recebe o que é guardado para desfazer
        let vista = a.vista(&f);
        assert!(vista.get("cifrasOutras").is_none() && vista["cifras"].as_array().unwrap().len() == 2);
        // vai e volta pelo arquivo de configuração, sem perder a que só existe aqui
        let mut item = config::tira(&f);
        item.confere().unwrap();
        let quais = serde_json::from_value(json!({"cifra": true})).unwrap();
        let mut g = f.clone();
        g.outras[0].nome = "Teclado".into();
        config::poe(&item, &mut g, quais);
        assert_eq!(g.outras.iter().map(|o| (o.nome.as_str(), o.cifra.tom.as_str(), o.cifra.marcas[0].ini)).collect::<Vec<_>>(), [("Teclado", "E", 76800), ("Guitarra", "E", 76800)]);
        assert!(g.outras[0].qual != g.outras[1].qual);
        config::poe(&item, &mut g, quais);
        assert_eq!(g.outras.len(), 2, "importar duas vezes não repete");
        config::volta(f.clone(), &mut g, quais).unwrap();
        assert_eq!((g.outras.len(), g.cifra.texto.as_str()), (1, "G\nSanto"));
        // nome, apagar e a seguinte virando a primeira
        pede("cifra_outra", json!({"acao": "nome", "qual": 0, "nome": "Violão"})).unwrap();
        assert!(pede("cifra_outra", json!({"acao": "nome", "qual": q, "nome": "violao"})).is_err());
        assert!(pede("cifra_outra", json!({"acao": "tira", "qual": 0, "versao": 0})).is_err(), "apagar com versão velha");
        let r = pede("cifra_outra", json!({"acao": "tira", "qual": 0})).unwrap();
        assert_eq!((r["cifras"].as_array().unwrap().len(), &r["cifras"][0]["nome"], &r["cifra"]["texto"], &r["qual"]), (1, &json!("Guitarra"), &json!("E\nSanto"), &json!(0)));
        assert!(pede("cifra_outra", json!({"acao": "tira", "qual": 0})).is_err(), "a última não sai");
        assert_eq!(pede("cifra_salva", json!({"qual": 7, "texto": "x"})).unwrap_err(), "Essa cifra foi apagada em outra tela");
        for i in 2..=cifra::QUANTAS {
            pede("cifra_outra", json!({"acao": "cria", "nome": format!("N{i}")})).unwrap();
        }
        assert!(pede("cifra_outra", json!({"acao": "cria", "nome": "Demais"})).is_err());
        assert_eq!(a.bib.ficha(&id).unwrap().outras.len(), cifra::QUANTAS - 1);
    }
    #[test]
    fn cifra_salva_durante_a_troca_de_velocidade() {
        let (_c, a, _m) = app("durante");
        for aberta in [true, false] {
            let id = cria(&a, "Teste");
            if aberta {
                abre(&a, &id).unwrap();
            }
            let no_meio = |f: &mut Ficha| {
                web(&a, "cifra_salva", json!({"id": id, "texto": "Santo", "marcas": [{"ini": 100000, "linha": 0}]}))?;
                web(&a, "renomeia", json!({"id": id, "nome": "Outro nome", "tom": "D"}))?;
                f.acelera(150.0)
            };
            if aberta { refaz(&a, &id, false, no_meio).map(|_| ()) } else { mexe(&a, &id, no_meio).map(|_| ()) }.unwrap();
            let f = a.bib.ficha(&id).unwrap();
            assert_eq!((f.veloc, f.cifra.texto.as_str(), f.cifra.marcas[0].ini), (1.25, "Santo", 80000));
            assert_eq!((f.nome.as_str(), f.tom.as_str()), ("Outro nome", "D"));
        }
    }
    #[test]
    fn sem_pasta_documentos_ainda_abre() {
        let (c, _) = explorador::teste::casa("documentos");
        assert_eq!(sem_documentos(&c.0), c.0.join("Documentos"));
        std::fs::create_dir_all(c.0.join("Documents/Multitrack")).unwrap();
        assert_eq!(sem_documentos(&c.0), c.0.join("Documents"));
    }
    #[test]
    fn medidores_so_do_que_falta() {
        let n = Niveis { ini: Instant::now(), fila: Default::default() };
        std::thread::sleep(Duration::from_millis(5));
        n.anota(&Painel::default());
        let agora = n.agora();
        assert_eq!([0, agora + 300, agora + 60_000].map(|x| n.desde(x, 0).len()), [1, 0, 1]);
    }
    #[test]
    fn encaixe_sem_lugar_ainda_diz_tom_e_capo() {
        let (_c, a, _m) = app("semlugar");
        let id = cria(&a, "Sem partes");
        let e = web(&a, "cifra_encaixa", json!({"id": id, "texto": "Tom: D\nCapo: 3\nD\nSanto"})).unwrap();
        assert_eq!((&e["como"], &e["marcas"], &e["tom"], &e["capo"]), (&json!("nada"), &json!([]), &json!("D"), &json!(3)));
        web(&a, "abre", json!({"id": id})).unwrap();
        assert_eq!(web(&a, "estado", json!({})).unwrap()["cifraV"], 0);
        assert!(web(&a, "inicio", json!({})).unwrap()["musica"]["cifraLinhas"].is_array());
    }
    #[test]
    fn partes_nao_se_perdem_enquanto_o_som_e_preparado() {
        let (_c, a, _m) = app("refazendo");
        let id = cria(&a, "Teste");
        let m = |bpm: f64| json!({"id": id, "bpm": bpm, "tempos": 4, "den": 4, "inicio": 0.0, "partes": [{"nome": "Refrão", "ini": 0}], "ordem": []});
        let no_meio = |f: &mut Ficha| {
            assert_eq!(web(&a, "muda", json!({"m": m(120.0), "salvar": true})).unwrap_err(), "Espere terminar de preparar o som e salve de novo");
            web(&a, "muda", json!({"m": m(120.0), "salvar": false}))?; // só ouvir pode
            f.acelera(150.0)
        };
        abre(&a, &id).unwrap();
        refaz(&a, &id, false, no_meio).unwrap();
        web(&a, "muda", json!({"m": m(150.0), "salvar": true})).unwrap();
        assert_eq!(a.bib.ficha(&id).unwrap().partes.len(), 1);
        // deu errado: libera do mesmo jeito
        assert!(refaz(&a, &id, false, |_| Err("x".into())).is_err());
        web(&a, "muda", json!({"m": m(150.0), "salvar": true})).unwrap();
        // fechada quando começou e aberta no meio: não grava por cima
        let id = cria(&a, "Outra");
        let r = mexe(&a, &id, |f| {
            f.tom = "D".into();
            abre(&a, &id).map(|_| ())
        });
        assert!(r.unwrap_err().contains("aberta enquanto isso"));
        assert_eq!(a.bib.ficha(&id).unwrap().tom, "G");
    }
    #[test]
    fn importacao_espera_a_musica_parar() {
        let (c, a, _m) = app("espera");
        std::fs::remove_file(c.0.join("lugar/Música 2/01 Baixo.wav")).unwrap();
        for n in ["Música 2", "Música 10"] {
            som(&c.0.join("lugar").join(n).join("Baixo.wav"));
        }
        for cancela in [true, false] {
            web(&a, "importa", json!({"caminhos": [c.0.join("lugar").to_string_lossy()]})).unwrap();
            a.painel.tocando.store(true, Relaxed);
            for k in 0.. {
                if *a.progresso.lock().unwrap() == "Esperando a música parar" {
                    break;
                }
                assert!(k < 600, "não esperou");
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(300));
            assert!(a.importando.load(Relaxed));
            if cancela {
                web(&a, "cancela_importa", json!({})).unwrap();
                let r = espera(&a);
                assert!(r["ok"] == false && r["erro"] == "Importação cancelada" && r["nomes"].as_array().unwrap().len() < 2, "{r}");
            }
            a.painel.tocando.store(false, Relaxed);
            let r = espera(&a);
            assert!(cancela || (r["ok"] == true && r["nomes"].as_array().unwrap().len() == 2), "{r}");
        }
    }
    #[test]
    fn ficha_antiga_abre_sem_cifra() {
        let (_c, a, _m) = app("antiga");
        let id = cria(&a, "Velha");
        let arq = a.bib.raiz.join("musicas").join(&id).join("musica.json");
        let mut v: Value = serde_json::from_slice(&std::fs::read(&arq).unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("cifra").unwrap();
        std::fs::write(&arq, v.to_string()).unwrap();
        let v = web(&a, "abre", json!({"id": id})).unwrap();
        assert_eq!((&v["cifra"]["texto"], &v["cifra"]["versao"], &v["cifraLinhas"]), (&json!(""), &json!(0), &json!([])));
    }
    #[test]
    fn explorador_pela_rede() {
        let (c, a, _m) = app("pastas");
        let p = c.0.join("lugar").join("Música 2").to_string_lossy().to_string();
        assert_eq!(web(&a, "pastas", json!({})).unwrap()["itens"][0]["tipo"], "lugar");
        assert_eq!(pc(&a, "pasta_padrao", json!({"caminho": p})).unwrap()["padrao"], true);
        assert_eq!(web(&a, "pastas", json!({"caminho": ""})).unwrap()["caminho"], p.as_str());
        assert!(pc(&a, "pasta_padrao", json!({"caminho": c.0.join("fora").to_string_lossy()})).is_err());
        assert_eq!(pc(&a, "pasta_padrao", json!({"caminho": ""})).unwrap()["caminho"], "");
        assert_eq!(web(&a, "pastas", json!({})).unwrap()["caminho"], "");
    }

    /// Um GitHub de mentira: um repositório na memória, com a mesma conversa do de verdade.
    fn github() -> (String, Arc<Mutex<std::collections::BTreeMap<String, Vec<u8>>>>, Arc<AtomicBool>) {
        use base64::Engine;
        use std::io::{BufRead, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let onde = format!("http://{}", l.local_addr().unwrap());
        let (tem, publico) = (Arc::new(Mutex::new(std::collections::BTreeMap::<String, Vec<u8>>::new())), Arc::new(AtomicBool::new(false)));
        let (t, pu) = (tem.clone(), publico.clone());
        let sha = |b: &[u8]| { use sha2::Digest; sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect::<String>() };
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap();
            let mut le = std::io::BufReader::new(s.try_clone().unwrap());
            loop {
                let mut cab = vec![];
                loop {
                    let mut l = String::new();
                    if le.read_line(&mut l).unwrap_or(0) == 0 || l.trim().is_empty() { break; }
                    cab.push(l.trim().to_string());
                }
                let Some(p) = cab.first().cloned() else { break };
                let acha = |n: &str| cab.iter().find_map(|l| l.to_lowercase().starts_with(n).then(|| l[n.len()..].trim().to_string())).unwrap_or_default();
                let mut corpo = vec![0; acha("content-length:").parse().unwrap_or(0)];
                le.read_exact(&mut corpo).unwrap();
                let (met, cam) = (p.split(' ').next().unwrap(), p.split(' ').nth(1).unwrap());
                let mut t = t.lock().unwrap();
                let (cod, r): (u16, Vec<u8>) = if acha("authorization:") != "Bearer chave_boa" {
                    (401, b"{}".to_vec())
                } else if cam == "/repos/a/b" {
                    (200, json!({"private": !pu.load(Relaxed)}).to_string().into())
                } else if let Some(c) = cam.strip_prefix("/repos/a/b/contents/") {
                    let ha = t.get(c).map(|b| sha(b));
                    if met == "DELETE" {
                        let v: Value = serde_json::from_slice(&corpo).unwrap();
                        if ha.is_some() && ha.as_deref() == v["sha"].as_str() {
                            t.remove(c);
                            (200, b"{}".to_vec())
                        } else {
                            (409, b"{}".to_vec())
                        }
                    } else if met == "GET" {
                        ha.map_or((404, b"{}".to_vec()), |h| (200, json!({"sha": h}).to_string().into()))
                    } else {
                        let v: Value = serde_json::from_slice(&corpo).unwrap();
                        if ha.as_deref() != v["sha"].as_str() {
                            (if v["sha"].is_null() { 422 } else { 409 }, b"{}".to_vec())
                        } else {
                            let b = base64::engine::general_purpose::STANDARD.decode(v["content"].as_str().unwrap()).unwrap();
                            let h = sha(&b);
                            t.insert(c.into(), b);
                            (201, json!({"content": {"sha": h}}).to_string().into())
                        }
                    }
                } else if cam == "/repos/a/b/git/trees/HEAD:musicas" {
                    let v: Vec<Value> = t.iter().filter_map(|(k, b)| Some(json!({"path": k.strip_prefix("musicas/")?, "sha": sha(b)}))).collect();
                    (200, json!({"tree": v}).to_string().into())
                } else if let Some(h) = cam.strip_prefix("/repos/a/b/git/blobs/") {
                    t.values().find(|b| sha(b) == h).map_or((404, vec![]), |b| (200, b.clone()))
                } else {
                    (404, b"{}".to_vec())
                };
                s.write_all(format!("HTTP/1.1 {cod} X\r\nContent-Length: {}\r\n\r\n", r.len()).as_bytes()).and_then(|_| s.write_all(&r)).unwrap();
            }
        });
        (onde, tem, publico)
    }
    #[test]
    fn biblioteca_sobe_sozinha_e_so_aceita_a_mesma_gravacao() {
        let (onde, tem, publico) = github();
        std::env::set_var("MULTITRACK_NUVEM", &onde);
        // a mesma gravação nos dois computadores, com nomes diferentes, e outra só na igreja
        let faz = |lugar: &str, nome: &str, hz: i32, seg: usize| {
            let (c, a, m) = app(lugar);
            let p = c.0.join("lugar").join(nome);
            std::fs::create_dir_all(&p).unwrap();
            for (n, k) in [("Baixo", 1), ("Voz", 2)] {
                let d: Vec<f32> = (0..48000 * seg).map(|i| if (i / 24000) as i32 % (hz + k) == 0 { 0.5 } else { 0.02 }).collect();
                crate::fonte::teste::wav(&p.join(format!("{n}.wav")), 48000, 1, 16, &d);
            }
            let id = pc(&a, "importa", json!({"caminhos": [p]})).unwrap()[0]["id"].as_str().unwrap().to_string();
            (c, a, m, id)
        };
        let (_c, casa, _m, da_casa) = faz("nuvem-casa", "Emaús", 3, 20);
        let (_d, igreja, _n, da_igreja) = faz("nuvem-igreja", "Emaus ao vivo", 3, 20);
        let (_e, outro, _o, errada) = faz("nuvem-outro", "Emaús", 5, 13);
        let marca = |a: &App, id: &str, nome: &str| {
            let mut f = a.bib.ficha(id).unwrap();
            f.bpm = 120.0;
            f.partes = vec![Parte { nome: nome.into(), ini: 0 }];
            a.bib.salva(&f).unwrap();
        };
        marca(&casa, &da_casa, "Refrão");
        let ja = Duration::ZERO;
        assert_eq!(nuvem::sobe(&casa, ja).unwrap(), 0, "desligada não envia");
        let liga = |a: &Arc<App>, nome: &str, chave: &str| web(a, "nuvem_liga", json!({"ligado": true, "repo": "https://github.com/a/b", "nome": nome, "token": chave}));
        assert!(liga(&casa, "Casa", "chave_velha").unwrap_err().contains("não aceitou a chave"));
        assert!(liga(&casa, "Casa", "x\"\nurl=").is_err() && liga(&casa, "", "chave_boa").is_err());
        publico.store(true, Relaxed);
        assert!(liga(&casa, "Casa", "chave_boa").unwrap_err().contains("público"));
        publico.store(false, Relaxed);
        assert!(!liga(&casa, "Casa", "chave_boa").unwrap().to_string().contains("chave_boa"), "a chave voltou para a tela");
        for (a, n) in [(&igreja, "Igreja"), (&outro, "Outro")] {
            liga(a, n, "chave_boa").unwrap();
        }
        // só depois de assentar, e uma vez só
        assert_eq!(nuvem::sobe(&casa, Duration::from_secs(60)).unwrap(), 0);
        assert_eq!((nuvem::sobe(&casa, ja).unwrap(), nuvem::sobe(&casa, ja).unwrap()), (1, 0));
        // volume não é configuração
        let mut f = casa.bib.ficha(&da_casa).unwrap();
        f.faixas[0].mudo = true;
        casa.bib.salva(&f).unwrap();
        assert_eq!(nuvem::sobe(&casa, ja).unwrap(), 0);
        let v = web(&igreja, "nuvem_lista", json!({})).unwrap();
        let x = &v["itens"][0];
        assert!(x["computador"] == "Casa" && x["meu"] == false && x["aqui"][0]["id"] == da_igreja.as_str() && x["aqui"][0]["igual"] == false, "{v}");
        let quais = json!({"partes": true, "guias": true, "cifra": true});
        let usa = |a: &Arc<App>, id: &str, sha: &Value| web(a, "nuvem_usa", json!({"id": id, "sha": sha, "quais": quais}));
        usa(&igreja, &da_igreja, &x["sha"]).unwrap();
        assert_eq!(igreja.bib.ficha(&da_igreja).unwrap().partes[0].nome, "Refrão");
        assert!(web(&igreja, "nuvem_lista", json!({})).unwrap()["itens"].as_array().unwrap().iter().all(|x| x["aqui"][0]["igual"] == true));
        // outra gravação, mesmo com o nome igual: erro, e nada muda
        let v = web(&outro, "nuvem_lista", json!({})).unwrap();
        assert!(v["itens"][0]["aqui"].as_array().unwrap().is_empty());
        let e = usa(&outro, &errada, &v["itens"][0]["sha"]).unwrap_err();
        assert!(e.contains("impressão digital"), "{e}");
        assert!(outro.bib.ficha(&errada).unwrap().partes.is_empty());
        assert!(usa(&outro, &errada, &json!("../../ajustes")).is_err());
        // os dois mudam a mesma música: cada um no seu arquivo, nenhum se perde
        marca(&casa, &da_casa, "Ponte");
        marca(&igreja, &da_igreja, "Final");
        assert_eq!((nuvem::sobe(&casa, ja).unwrap(), nuvem::sobe(&igreja, ja).unwrap()), (1, 1));
        let t = tem.lock().unwrap().iter().filter(|x| x.0.starts_with("musicas/")).map(|x| String::from_utf8_lossy(x.1).to_string()).collect::<Vec<_>>();
        assert!(t.len() == 2 && t.iter().any(|x| x.contains("Ponte")) && t.iter().any(|x| x.contains("Final")), "{}", t.len());
        // perdeu a anotação do que já enviou: acerta sozinho, sem criar outro arquivo
        std::fs::remove_file(casa.arq("nuvem_foi.json")).unwrap();
        marca(&casa, &da_casa, "Solo");
        assert_eq!(nuvem::sobe(&casa, ja).unwrap(), 1);
        assert_eq!(tem.lock().unwrap().iter().filter(|x| x.0.starts_with("musicas/")).count(), 2);
        // apagou tudo em casa: sai só o arquivo de casa, e só quando houver internet
        let conta = web(&casa, "apaga_tudo_ve", json!({"id": da_casa})).unwrap()["conta"].clone();
        std::env::set_var("MULTITRACK_NUVEM", "http://127.0.0.1:1");
        web(&casa, "apaga_tudo", json!({"id": da_casa, "palavra": "DELETAR", "conta": conta})).unwrap();
        assert!(nuvem::sobe(&casa, ja).is_err());
        std::env::set_var("MULTITRACK_NUVEM", &onde);
        assert_eq!(nuvem::sobe(&casa, ja).unwrap(), 0);
        let t: Vec<String> = tem.lock().unwrap().iter().filter(|x| x.0.starts_with("musicas/")).map(|x| String::from_utf8_lossy(x.1).to_string()).collect();
        assert!(t.len() == 1 && t[0].contains("Final"), "{t:?}");
        assert_eq!((casa.le("nuvem_apaga.json"), casa.le("nuvem_foi.json")), (json!([]), json!({})));
        marca(&casa, &{
            let p = _c.0.join("lugar/Emaús");
            std::fs::create_dir_all(&p).unwrap();
            som(&p.join("Baixo.wav"));
            pc(&casa, "importa", json!({"caminhos": [p]})).unwrap()[0]["id"].as_str().unwrap().to_string()
        }, "Volta");
        assert_eq!(nuvem::sobe(&casa, ja).unwrap(), 1);
        // sem internet: mostra o que já tinha
        std::env::set_var("MULTITRACK_NUVEM", "http://127.0.0.1:1");
        marca(&igreja, &da_igreja, "Intro");
        assert!(nuvem::sobe(&igreja, ja).is_err());
        let v = web(&igreja, "nuvem_lista", json!({})).unwrap();
        assert!(v["erro"] == "Sem internet agora" && v["itens"].as_array().unwrap().len() == 2, "{v}");
    }

    #[test]
    fn drum_pad_guarda_presets_e_sons() {
        let (c, a, mut m) = app("drumpad");
        let lugar = c.0.join("lugar");
        let mut anda = |s: f64| {
            let (mut t, mut o) = (0f32, vec![0f32; 960]);
            for _ in 0..(s * 100.0) as usize {
                m.preenche(&mut o, 2);
                t = o.iter().fold(t, |a, v| a.max(v.abs()));
            }
            t
        };
        a.painel.mudo.store(false, Relaxed);
        // a bateria de fábrica já toca, até para quem não abriu a tela
        web(&a, "dp_bate", json!({"n": 6, "dedo": true})).unwrap();
        assert!(anda(0.1) > 0.05);
        let v = web(&a, "dp", json!({})).unwrap();
        assert_eq!((v["presets"][0]["grupos"][0]["pads"].as_array().unwrap().len(), &v["presets"][0]["grupos"][0]["pads"][6]["nome"]), (9, &json!("Bumbo")));
        let quantos = |a: &App| std::fs::read_dir(a.arq("drumpad")).unwrap().count();
        assert_eq!(quantos(&a), 9);
        // 10 grupos é o máximo; tela atrasada não passa por cima
        let mut n = v.clone();
        n["presets"][0]["grupos"] = json!((0..12).map(|i| json!({"nome": format!("G{i}")})).collect::<Vec<_>>());
        let v2 = web(&a, "dp_salva", json!({"v": n})).unwrap();
        assert_eq!(v2["presets"][0]["grupos"].as_array().unwrap().len(), 10);
        assert!(web(&a, "dp_salva", json!({"v": v})).unwrap_err().contains("Outra tela"));
        // vários áudios enchem os pads seguintes, e o do pendrive pode sumir depois
        som(&lugar.join("Loop_1.wav"));
        crate::fonte::teste::wav(&lugar.join("Efeito.wav"), 44100, 2, 16, &vec![0.4; 44100]);
        let v = web(&a, "dp_som", json!({"preset": 0, "grupo": 9, "pad": 7, "caminhos": [lugar.join("Loop_1.wav"), lugar.join("Efeito.wav"), lugar.join("Loop_1.wav")]})).unwrap();
        let p = &v["presets"][0]["grupos"][9]["pads"];
        assert!(p[7]["nome"] == "Loop 1" && p[8]["nome"] == "Efeito" && p[0]["som"] == "", "{p}");
        std::fs::remove_file(lugar.join("Efeito.wav")).unwrap();
        anda(1.0);
        web(&a, "dp_bate", json!({"n": 89, "dedo": true})).unwrap();
        assert!(anda(0.1) > 0.2);
        web(&a, "dp_cala", json!({})).unwrap();
        anda(0.1);
        // volume zero vale na hora, sem recarregar
        web(&a, "dp_vol", json!({"vol": 0.0, "fim": true})).unwrap();
        anda(0.2);
        web(&a, "dp_bate", json!({"n": 89, "dedo": true})).unwrap();
        assert!(anda(0.1) < 0.001);
        // áudio longo, mudo, estragado ou de fora do explorador não entra
        crate::fonte::teste::wav(&lugar.join("Longo.wav"), 48000, 1, 16, &vec![0.1; 48000 * 62]);
        crate::fonte::teste::wav(&lugar.join("Mudo.wav"), 48000, 1, 16, &vec![0.0; 48000]);
        std::fs::write(lugar.join("Ruim.mp3"), b"nada disso").unwrap();
        for n in ["Longo.wav", "Mudo.wav", "Ruim.mp3", "Sumiu.wav"] {
            assert!(web(&a, "dp_som", json!({"preset": 0, "grupo": 0, "pad": 0, "caminhos": [lugar.join(n)]})).is_err(), "{n}");
        }
        // mandado pelo tablet
        let b = std::fs::read(lugar.join("Loop_1.wav")).unwrap();
        let v = (da_rede(&a).envia)("dp_envia", &mut &b[..], "Do tablet.wav", "0-3-2").unwrap();
        assert_eq!(v["presets"][0]["grupos"][3]["pads"][2]["nome"], "Do tablet");
        assert!((da_rede(&a).envia)("dp_envia", &mut &b[..], "x.exe", "0-3-2").is_err() && (da_rede(&a).envia)("dp_envia", &mut &b[..], "x.wav", "0-99-2").is_err());
        assert!(!std::fs::read_dir(&a.bib.raiz).unwrap().flatten().any(|x| x.file_name().to_string_lossy().starts_with("chegando")));
        // reabrir: está tudo lá e os sons sem dono saíram
        let (b, _m2, _) = App::novo(a.bib.raiz.clone()).unwrap();
        let b = Arc::new(b);
        let w = web(&b, "dp", json!({})).unwrap();
        assert_eq!((w["versao"].as_u64(), &w["presets"]), (v["versao"].as_u64(), &v["presets"]));
        assert_eq!(quantos(&b), 2);
        // arquivo estragado não é trocado por um vazio
        std::fs::write(b.arq("drumpad.json"), b"{estragado").unwrap();
        let (d, _m3, _) = App::novo(b.bib.raiz.clone()).unwrap();
        assert!(web(&Arc::new(d), "dp", json!({})).is_err());
        assert_eq!(std::fs::read(b.arq("drumpad.json")).unwrap(), b"{estragado");
    }
}
