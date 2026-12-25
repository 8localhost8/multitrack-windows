#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analise;
mod biblioteca;
mod cifra;
mod escuta;
mod explorador;
mod fala;
mod holy;
mod motor;
mod projeto;
mod rede;
mod som;
mod tom;
mod vozes;

use biblioteca::{acha_tempo, grava, Biblioteca, Corte, Ficha, Guia, Letra, Parte, R};
use motor::{gera_pad, Cmd, Faixa, Motor, Painel, CLICK, GUIA, PAD};
use serde_json::{json, Value};
use std::path::PathBuf;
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
    /// quem mexe em repertorios.json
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
    solos: Mutex<Vec<String>>,
    pad: AtomicI64,
    niveis: Arc<Niveis>,
    rede: Arc<rede::Rede>,
    holy: Arc<holy::Holy>,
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
    /// (ms, geral, guia, pad, click e depois as faixas)
    fila: Mutex<VecDeque<(u64, [f32; 4 + GUIA])>>,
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
        g.push_back((self.agora(), q));
        if g.len() > 60 {
            g.pop_front();
        }
    }
    /// Quadros depois de `ate`, em milésimos, com `n` faixas.
    fn desde(&self, ate: u64, n: usize) -> Vec<Vec<u64>> {
        // muito à frente: a tela é de antes de o programa reabrir. Pouco à frente: ela não quer medidores agora
        let ate = if ate > self.agora() + 5000 { 0 } else { ate };
        let g = self.fila.lock().unwrap();
        g.iter().filter(|x| x.0 > ate).map(|x| std::iter::once(x.0).chain(x.1[..4 + n.min(GUIA)].iter().map(|v| (v * 1000.0) as u64)).collect()).collect()
    }
}

impl App {
    fn novo(raiz: PathBuf) -> R<(App, Motor, rtrb::Consumer<motor::Lixo>)> {
        let bib = Biblioteca::nova(raiz)?;
        let minhas = vozes::carrega();
        let usa = std::fs::read(bib.raiz.join("voz.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["usa"].as_str().map(str::to_string)).filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':']) && !n.starts_with('.'));
        let jogo = Arc::new(vozes::com_pacote(&minhas, usa.map(|n| bib.raiz.join("guias").join(n)).as_deref()));
        let painel = Arc::new(Painel::default());
        painel.mudo.store(std::env::var_os("MULTITRACK_MUDO").is_some(), Relaxed);
        let (tx, rx) = rtrb::RingBuffer::new(256);
        let (lt, lx) = rtrb::RingBuffer::new(256);
        let niveis = Arc::new(Niveis { ini: Instant::now(), fila: Default::default() });
        let motor = Motor::novo(painel.clone(), jogo.sons.clone(), vozes::numeros(&jogo.nomes), rx, lt);
        let a = App { bib, painel, tx: Mutex::new(tx), ctl: Default::default(), minhas, vozes: Mutex::new(jogo), justas: Mutex::new(None), aberta: Mutex::new(None), pads: Default::default(), importando: Default::default(), refazendo: Default::default(), cancela: Default::default(), importou: Default::default(), reps: Default::default(), disco: Default::default(), leituras: Default::default(), lugares: Default::default(), janela: OnceLock::new(), previa: Mutex::new(None), mudancas: Default::default(), editor: Mutex::new(None), progresso: Default::default(), solos: Default::default(), pad: AtomicI64::new(-1), niveis, rede: Default::default(), holy: Default::default() };
        Ok((a, motor, lx))
    }
    fn vez(&self) -> R<Vez> {
        if self.importando.swap(true, Relaxed) {
            return Err("Espere terminar o que já está em andamento".into());
        }
        Ok(Vez(self.importando.clone(), self.progresso.clone()))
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
        v["cifraLinhas"] = json!(cifra::le(&f.cifra.texto).linhas);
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
    json!({"id": f.id, "nome": f.nome, "tom": f.tom, "tom_incerto": f.tom_incerto, "semis": f.semis, "veloc": f.veloc, "capa": f.capa.is_some(), "bpm": f.bpm, "den": f.den, "varia": f.varia, "tempos": f.tempos, "duracao": f.duracao, "partes": f.partes.len(), "faixas": f.faixas.len()})
}

fn estado(a: &App, desde: u64, ate: u64, eu: &str) -> Value {
    if let Some(x) = a.editor.lock().unwrap().as_mut().filter(|x| x.0 == eu) {
        x.1 = Instant::now();
    }
    let p = &a.painel;
    let aberta = a.aberta.lock().unwrap().as_ref().map(|x| (x.0.id.clone(), x.0.faixas.len(), x.0.cifra.versao));
    let n = aberta.as_ref().map_or(0, |x| x.1);
    let (rev, outros) = {
        let g = a.mudancas.lock().unwrap();
        // se perdeu o fio da história, também atualiza
        let perdeu = g.1.front().is_some_and(|x| x.0 > desde + 1);
        (g.0, perdeu || g.1.iter().any(|x| x.0 > desde && x.1 != eu))
    };
    json!({
        "ms": a.niveis.agora(), "niveis": a.niveis.desde(ate, n), "contando": p.contando.load(Relaxed), "pos": p.pos.load(Relaxed), "tocando": p.tocando.load(Relaxed), "atual": p.atual.load(Relaxed), "fila": p.fila.load(Relaxed),
        "sumindo": p.sumindo.load(Relaxed), 
        "aparelho": *a.ctl.aberto.lock().unwrap(), "canais": a.ctl.canais.load(Relaxed),
        "erro": *a.ctl.erro.lock().unwrap(), "blocos": p.blocos.load(Relaxed), "piorUs": p.pior_us.load(Relaxed),
        "rev": rev, "outros": outros, "cifraV": aberta.as_ref().map(|x| x.2), "importou": *a.importou.lock().unwrap(), "id": aberta.map(|x| x.0), "ocupada": a.ocupada(eu), "progresso": *a.progresso.lock().unwrap(),
        "repetir": p.repetir.load(Relaxed), "tomPad": a.pad.load(Relaxed), "holy": *a.holy.erro.lock().unwrap(), "rede": a.rede.on()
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
        let c = if c.is_file() { c.parent().map(|x| x.to_path_buf()).unwrap_or(c) } else { c };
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
    n.guias.sort_by_key(|g| g.ini);
    n.letra.marcas.sort_by_key(|g| g.ini);
    n.partes.sort_by_key(|p| p.ini);
    n.corta(&m.cortes.into_iter().map(|c| (c.arq, c.corte)).collect::<Vec<_>>());
    if n.faixas.iter().zip(&f.faixas).any(|(x, y)| x.corte != y.corte) {
        a.bib.desenha(&mut n)?;
    }
    a.carrega(&n, faixas.clone(), true)?;
    if salvar {
        a.bib.salva(&n)?;
        *f = n.clone();
    }
    drop(g);
    Ok(a.vista(&n))
}
const TROCOU: &str = "A música aberta mudou em outra tela";

/// `n` nasceu de `antes` e demorou para ficar pronta. Traz o que salvaram em `agora` nesse meio tempo.
fn leva_o_novo(antes: &Ficha, agora: &Ficha, n: &mut Ficha) {
    if agora.cifra != antes.cifra {
        n.cifra = agora.cifra.clone();
        n.cifra.marcas.iter_mut().for_each(|m| m.ini = (m.ini as f64 * agora.veloc / n.veloc).round() as i64);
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
    let (antes, sinal) = {
        let g = a.aberta.lock().unwrap();
        let f = g.as_ref().filter(|x| x.0.id == id).ok_or(TROCOU)?.0.clone();
        a.refazendo.store(true, Relaxed);
        (f, Refazendo(&a.refazendo))
    };
    let mut n = antes.clone();
    mexe(&mut n)?;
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
    a.bib.salva(&n)?;
    *faixas = novas;
    a.carrega(&n, faixas.clone(), manter)?;
    *f = n.clone();
    drop(sinal); // antes de soltar `aberta`: quem esperava já pode salvar
    drop(g);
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
    if a.painel.tocando.load(Relaxed) {
        return Err("Pare a música antes de trocar".into());
    }
    let mut f = a.bib.ficha(id)?;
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
    a.carrega(&f, faixas.clone(), false)?;
    *g = Some((f.clone(), faixas));
    drop((g, d));
    a.solos.lock().unwrap().clear();
    Ok(a.vista(&f))
}

/// Tira a música do programa e de todos os repertórios.
fn apaga(a: &App, id: &str) -> R<()> {
    let _um = a.vez()?;
    {
        let mut g = a.aberta.lock().unwrap();
        if g.as_ref().is_some_and(|x| x.0.id == id) {
            if a.painel.tocando.load(Relaxed) {
                return Err("Pare a música antes de apagar".into());
            }
            a.manda(Cmd::Solta)?;
            *g = None;
            *a.ctl.musica.lock().unwrap() = None;
            *a.previa.lock().unwrap() = None;
            *a.holy.letra.lock().unwrap() = Default::default();
            a.solos.lock().unwrap().clear();
        }
    }
    a.bib.apaga(id)?;
    let _r = a.reps.lock().unwrap();
    let mut rep = a.le("repertorios.json");
    let mut mudou = false;
    for l in rep["listas"].as_array_mut().into_iter().flatten() {
        if let Some(ids) = l["ids"].as_array_mut() {
            let n = ids.len();
            ids.retain(|x| x != id);
            mudou |= ids.len() != n;
        }
    }
    if mudou { a.grava_repertorios(rep).map(|_| ()) } else { Ok(()) }
}

fn sem_zip(caminhos: &[String]) -> R<()> {
    let Some(z) = caminhos.iter().find(|c| ["zip", "rar", "7z"].iter().any(|x| c.to_lowercase().ends_with(&format!(".{x}")))) else { return Ok(()) };
    let n = PathBuf::from(z).file_name().unwrap_or_default().to_string_lossy().to_string();
    Err(format!("Extraia o {n} no computador e escolha a pasta que sair dele"))
}

fn importa(a: &App, caminhos: Vec<String>) -> R<Value> {
    sem_zip(&caminhos)?;
    let caminhos = a.nomes_certos(caminhos)?;
    let _um = a.vez()?;
    let mut v = vec![];
    let r = pastas(caminhos).iter().try_for_each(|c| {
        v.extend(a.bib.importa(c, &|m| *a.progresso.lock().unwrap() = m)?.iter().map(resumo));
        Ok(())
    });
    if r.is_err() && !v.is_empty() {
        a.avisa_telas(""); // as que entraram antes do erro precisam aparecer
    }
    r.map(|_| json!(v))
}

/// Pedida por outro aparelho: responde logo e trabalha em outra thread, mesmo que a tela dele apague.
fn importa_da_rede(a: &Arc<App>, caminhos: Vec<String>, lista: Option<String>) -> R<Value> {
    sem_zip(&caminhos)?;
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
        let (mut nomes, mut erros) = (vec![], vec![]);
        for (p, arqs) in v {
            // o som vem primeiro: não disputa o processador com a música que toca
            while a.painel.tocando.load(Relaxed) && !a.cancela.load(Relaxed) {
                *a.progresso.lock().unwrap() = "Esperando a música parar".into();
                std::thread::sleep(Duration::from_millis(200));
            }
            if a.cancela.load(Relaxed) {
                erros.push("Importação cancelada".to_string());
                break;
            }
            let pasta = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            // um áudio estragado não pode derrubar a importação calada
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| a.bib.importa_uma(&p, arqs, &|m| *a.progresso.lock().unwrap() = m)));
            match r.unwrap_or(Err("não consegui ler os áudios".into())) {
                Ok(f) => {
                    if let Some(Err(m)) = lista.as_ref().map(|l| poe_no_repertorio(&a, l, &f.id)) {
                        erros.push(format!("{}: {m}", f.nome));
                    }
                    nomes.push(f.nome);
                    a.avisa_telas("");
                }
                Err(m) => erros.push(format!("{pasta}: {m}")),
            }
        }
        *a.importou.lock().unwrap() = Some(json!({"n": n, "ok": erros.is_empty(), "erro": erros.join(". "), "nomes": nomes}));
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
    a.grava_repertorios(v).map(|n| json!({"versao": n}))
}

#[derive(serde::Deserialize)]
struct CifraNova {
    id: String,
    texto: String,
    #[serde(default)]
    tom: String,
    #[serde(default)]
    capo: i64,
    #[serde(default)]
    marcas: Vec<cifra::Marca>,
    /// velocidade da música quando a tela marcou
    veloc: Option<f64>,
    /// versão que a tela tinha
    versao: Option<u64>,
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
    let poe = |f: &mut Ficha| -> R<()> {
        if c.versao.is_some_and(|v| v != f.cifra.versao) {
            return Err("Outra pessoa mudou a cifra".into());
        }
        let r = c.veloc.filter(|v| (0.1..=10.0).contains(v)).map_or(1.0, |v| v / f.veloc);
        let mut m = marcas.clone();
        m.iter_mut().for_each(|x| x.ini = ((x.ini as f64 * r).round() as i64).clamp(0, f.duracao));
        m.dedup_by_key(|x| x.ini);
        f.cifra = cifra::Cifra { texto: texto.clone(), tom: tom.clone(), capo: c.capo as u8, marcas: m, versao: f.cifra.versao + 1 };
        Ok(())
    };
    // grava com `aberta` solta: o disco pode demorar e as telas continuam. Quem grava a ficha espera em `disco`.
    let _d = a.disco.lock().unwrap();
    let aberta = a.aberta.lock().unwrap().as_ref().filter(|x| x.0.id == c.id).map(|x| x.0.clone());
    let mut n = aberta.map_or_else(|| a.bib.ficha(&c.id), Ok)?;
    poe(&mut n)?;
    a.bib.salva(&n)?;
    let mut g = a.aberta.lock().unwrap();
    if let Some((f, _)) = g.as_mut().filter(|x| x.0.id == c.id) {
        f.cifra = n.cifra.clone();
        if let Some(p) = a.previa.lock().unwrap().as_mut().filter(|p| p.id == c.id) {
            p.cifra = n.cifra.clone();
        }
    }
    drop(g);
    let nova = n.cifra;
    Ok(json!({"cifra": nova, "cifraLinhas": linhas}))
}

fn faz(a: &App, o: &str, v: Option<i64>) -> R<()> {
    let n = v.unwrap_or(0).max(0);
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
    json!({"ligada": a.rede.on(), "enderecos": e, "qr": qr})
}

fn liga_rede(a: &Arc<App>) -> R<()> {
    let b = a.clone();
    a.rede.liga(Arc::new(move |c, v, eu| if eu.is_empty() || eu == LOCAL { Err("tela sem nome".into()) } else { executa(&b, c, v, eu) }))
}

/// O que outro aparelho pode pedir. O resto só no computador.
const DA_REDE: [&str; 34] = [
    "estado", "inicio", "salva_repertorios", "salva_ajustes", "importa", "cancela_importa", "pastas", "cria", "tira_faixa", "abre", "edita", "muda", "renomeia", "faixa", "tom", "veloc", "ouve_guia", "capa", "voz", "canal", "solos", "click", "ondas", "acha_andamento", "salva_volumes", "faz", "avisa",
    "aparelhos", "titulo", "holy_procura", "holy_letra", "cifra", "cifra_salva", "cifra_encaixa",
];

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
    if !local && !DA_REDE.contains(&cmd) {
        return Err("Isso só dá para fazer no computador".into());
    }
    // comandos que as outras telas precisam ver
    let mostra = matches!(cmd, "salva_repertorios" | "salva_ajustes" | "completa" | "poe_capa" | "cria" | "soma" | "apaga" | "tira_faixa" | "abre" | "muda" | "faixa" | "tom" | "veloc" | "voz" | "pacote" | "renomeia" | "salva_volumes" | "solos" | "click") || (cmd == "importa" && local);
    let r = match cmd {
        "estado" => Ok(estado(a, v["desde"].as_u64().unwrap_or(0), v["ate"].as_u64().unwrap_or(0), eu)),
        "inicio" => {
            let rev = a.mudancas.lock().unwrap().0;
            let todas = a.bib.todas();
            let musica = a.vista_aberta();
            Ok(json!({"rev": rev, "versao": env!("CARGO_PKG_VERSION"), "biblioteca": todas.iter().map(resumo).collect::<Vec<_>>(), "repertorios": a.repertorios(), "ajustes": a.le("ajustes.json"), "pacotes": pacotes(a), "musica": musica, "solos": *a.solos.lock().unwrap(), "holy": holy_info(a), "fraco": fraco()}))
        }
        "salva_repertorios" => salva_repertorios(a, v["v"].clone(), v["base"].as_u64(), local),
        "salva_ajustes" => {
            let mut n = v["v"].clone();
            if !n.is_object() {
                return Err("Ajustes inválidos".into());
            }
            if !local {
                // por onde o som sai é escolha do computador
                let antes = a.le("ajustes.json");
                for k in ["aparelho", "saida"] {
                    match antes.get(k) {
                        Some(x) => n[k] = x.clone(),
                        None => drop(n.as_object_mut().map(|o| o.remove(k))),
                    }
                }
            }
            aplica(a, &n);
            grava(&a.arq("ajustes.json"), &serde_json::to_vec(&n).unwrap()).map(|_| Value::Null)
        }
        "importa" if local => importa(a, le(&v, "caminhos")?),
        "importa" => importa_da_rede(a, le(&v, "caminhos")?, v["lista"].as_str().map(str::to_string)),
        // para entre uma música e outra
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
            explorador::pastas(&a.leituras, &a.lugares(), &c, &padrao).map(|p| json!(p))
        }
        "cifra" => {
            let c = a.ficha_de(&le::<String>(&v, "id")?)?.cifra;
            Ok(json!({"cifraLinhas": cifra::le(&c.texto).linhas, "cifra": c}))
        }
        "cifra_salva" => salva_cifra(a, serde_json::from_value(v).map_err(|e| format!("Cifra inválida: {e}"))?),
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
            Ok(resumo(&a.bib.cria(&nome, &tom, le(&v, "bpm")?, le(&v, "tempos")?, le(&v, "den")?, le(&v, "compassos")?)?))
        }
        "soma" => {
            a.livre(eu)?;
            parada(a)?;
            let c = a.nomes_certos(le(&v, "caminhos")?)?;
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
        "abre" => {
            a.livre(eu)?;
            abre(a, &le::<String>(&v, "id")?)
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
        "renomeia" => {
            let (id, nome, tom): (String, String, String) = (le(&v, "id")?, le(&v, "nome")?, le(&v, "tom")?);
            let nome: String = nome.trim().chars().take(80).collect();
            if nome.is_empty() {
                return Err("A música precisa de um nome".into());
            }
            let _d = a.disco.lock().unwrap();
            let mut g = a.aberta.lock().unwrap();
            if let Some((f, _)) = g.as_mut().filter(|x| x.0.id == id) {
                f.tom_incerto &= f.tom == tom;
                (f.nome, f.tom) = (nome.clone(), tom.clone());
                if let Some(p) = a.previa.lock().unwrap().as_mut() {
                    (p.nome, p.tom, p.tom_incerto) = (nome, tom, f.tom_incerto);
                }
                a.bib.salva(f)?;
                return { a.avisa_telas(eu); Ok(resumo(f)) };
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
            let nome = guarda_pacote(a, &PathBuf::from(le::<String>(&v, "pasta")?))?;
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
            let c = acha_tempo(&faixas, &f, v["bpm"].as_f64()).ok_or("Não consegui achar o andamento. Use \"Bater o tempo\".")?;
            Ok(json!({"bpm": c.bpm, "inicio": c.inicio}))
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
        "rede" => {
            match v["ligar"].as_bool() {
                Some(true) => liga_rede(a)?,
                Some(false) => a.rede.desliga(),
                None => {}
            }
            grava(&a.arq("rede.json"), &serde_json::to_vec(&json!({"ligada": a.rede.on()})).unwrap())?;
            Ok(rede_info(a))
        }
        "holy" => {
            let mut c = a.holy.cfg.lock().unwrap().clone();
            c.ligado = le(&v, "ligado")?;
            c.endereco = le(&v, "endereco")?;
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
    };
    if mostra && r.is_ok() {
        a.avisa_telas(eu);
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
            fala::mora_em(&a.bib.raiz);
            let (painel, ctl, niveis) = (a.painel.clone(), a.ctl.clone(), a.niveis.clone());
            let _ = a.janela.set(app.handle().clone());
            let p = app.path();
            let fixos = [("Pasta pessoal", p.home_dir()), ("Documentos", p.document_dir()), ("Downloads", p.download_dir()), ("Músicas", p.audio_dir())];
            *a.lugares.lock().unwrap() = explorador::Lugares { fixos: fixos.into_iter().filter_map(|(n, c)| Some(explorador::Lugar { nome: n.into(), caminho: c.ok()? })).collect(), discos: true };
            if let Ok(c) = serde_json::from_value(a.le("holyrics.json")) {
                *a.holy.cfg.lock().unwrap() = c;
            }
            holy::segue(a.holy.clone(), painel.clone());
            aplica(&a, &a.le("ajustes.json"));
            if a.le("rede.json")["ligada"] == true {
                let _ = liga_rede(&a);
            }
            app.manage(a);
            let p = painel.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(20));
                niveis.anota(&p);
            });
            som::vigia(motor, painel, ctl, lx);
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

    #[test]
    fn rede_so_faz_o_permitido() {
        let (_c, a, _m) = app("permitido");
        for c in ["fecha", "rede", "holy", "pacote", "apaga", "fala", "completa", "capas", "poe_capa", "soma", "pasta_padrao", "inventado"] {
            assert_eq!(web(&a, c, json!({})).unwrap_err(), "Isso só dá para fazer no computador", "{c}");
        }
        for c in DA_REDE {
            assert!(!web(&a, c, json!({})).is_err_and(|e| e == "comando desconhecido" || e.contains("no computador")), "{c}");
        }
    }
    #[test]
    fn rede_antiga_com_pin_liga_igual() {
        let (_c, a, _m) = app("redeantiga");
        std::fs::write(a.arq("rede.json"), r#"{"ligada":true,"pin":"123456"}"#).unwrap();
        assert!(a.le("rede.json")["ligada"] == true);
        let r = pc(&a, "rede", json!({"ligar": true})).unwrap();
        assert!(r["ligada"] == true && r.get("pin").is_none() && !r["enderecos"].to_string().contains('#'));
        assert_eq!(a.le("rede.json"), json!({"ligada": true}));
        pc(&a, "rede", json!({"ligar": false})).unwrap();
    }
    #[test]
    fn ajustes_da_rede_nao_trocam_a_saida() {
        let (_c, a, _m) = app("ajustes");
        pc(&a, "salva_ajustes", json!({"v": {"aparelho": "Mesa", "saida": 1, "contar": 1}})).unwrap();
        web(&a, "salva_ajustes", json!({"v": {"aparelho": "Outro", "saida": 0, "contar": 2}})).unwrap();
        assert_eq!(a.le("ajustes.json"), json!({"aparelho": "Mesa", "saida": 1, "contar": 2}));
        assert_eq!(*a.ctl.quer.lock().unwrap(), "Mesa");
        assert!(web(&a, "salva_ajustes", json!({})).is_err());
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
        assert!(web(&a, "importa", json!({"caminhos": [p("lugar/Música 2/pacote.zip")]})).unwrap_err().contains("Extraia"));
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
        // uma segunda, cancelada antes de começar a música
        assert_eq!(web(&a, "importa", json!({"caminhos": [p("lugar/Música 2")]})).unwrap()["n"], 2);
        web(&a, "cancela_importa", json!({})).unwrap();
        assert_eq!(espera(&a)["n"], 2);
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
        let e = web(&a, "cifra_encaixa", json!({"id": id, "texto": "[Refrão]\nG\nSanto"})).unwrap();
        assert_eq!((&e["como"], &e["marcas"], &e["sobrou"], &e["tom"]), (&json!("partes"), &json!([{"ini": 0, "linha": 2}]), &json!(0), &json!("G")));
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
}
