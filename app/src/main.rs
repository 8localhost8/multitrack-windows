#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analise;
mod biblioteca;
mod escuta;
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
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex};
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
    importando: Mutex<()>,
    /// o que toca agora, com a edição ainda não salva
    previa: Mutex<Option<Ficha>>,
    /// últimas mudanças e quem fez, para as outras telas se atualizarem
    mudancas: Mutex<(u64, VecDeque<(u64, String)>)>,
    editor: Mutex<Option<(String, Instant)>>,
    progresso: Mutex<String>,
    solos: Mutex<Vec<String>>,
    pad: AtomicI64,
    niveis: Arc<Niveis>,
    rede: Arc<rede::Rede>,
    holy: Arc<holy::Holy>,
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
        let ate = if ate > self.agora() { 0 } else { ate }; // a tela é de antes de o programa reabrir
        let g = self.fila.lock().unwrap();
        g.iter().filter(|x| x.0 > ate).map(|x| std::iter::once(x.0).chain(x.1[..4 + n.min(GUIA)].iter().map(|v| (v * 1000.0) as u64)).collect()).collect()
    }
}

impl App {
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

fn resumo(f: &Ficha) -> Value {
    json!({"id": f.id, "nome": f.nome, "tom": f.tom, "tom_incerto": f.tom_incerto, "semis": f.semis, "veloc": f.veloc, "capa": f.capa.is_some(), "bpm": f.bpm, "den": f.den, "varia": f.varia, "tempos": f.tempos, "duracao": f.duracao, "partes": f.partes.len(), "faixas": f.faixas.len()})
}

fn estado(a: &App, desde: u64, ate: u64, eu: &str) -> Value {
    if let Some(x) = a.editor.lock().unwrap().as_mut().filter(|x| x.0 == eu) {
        x.1 = Instant::now();
    }
    let p = &a.painel;
    let aberta = a.aberta.lock().unwrap().as_ref().map(|x| (x.0.id.clone(), x.0.faixas.len()));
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
        "rev": rev, "outros": outros, "id": aberta.map(|x| x.0), "ocupada": a.ocupada(eu), "progresso": *a.progresso.lock().unwrap(),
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
fn pastas(caminhos: Vec<String>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    for c in caminhos {
        let c = PathBuf::from(c);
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
    let mut g = a.aberta.lock().unwrap();
    let (f, faixas) = g.as_mut().filter(|x| x.0.id == m.id).ok_or(TROCOU)?;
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
    Ok(a.vista(&n))
}
const TROCOU: &str = "A música aberta mudou em outra tela";

/// Troca as faixas da música aberta (nome, saída, tom) e grava.
fn refaz(app: &AppHandle, id: &str, manter: bool, mexe: impl FnOnce(&mut Ficha) -> R<()>) -> R<Value> {
    let a = app.state::<App>();
    let _um = a.importando.try_lock().map_err(|_| "Espere terminar o que já está em andamento")?;
    let mut n = a.aberta.lock().unwrap().as_ref().filter(|x| x.0.id == id).ok_or(TROCOU)?.0.clone();
    mexe(&mut n)?;
    let r = a.bib.prepara_tom(&n, &|m| *a.progresso.lock().unwrap() = m);
    a.progresso.lock().unwrap().clear();
    r?;
    let mut g = a.aberta.lock().unwrap();
    let (f, faixas) = g.as_mut().filter(|x| x.0.id == id).ok_or(TROCOU)?;
    // volumes mexidos enquanto as faixas eram preparadas
    for x in n.faixas.iter_mut() {
        if let Some(y) = f.faixas.iter().find(|y| y.arq == x.arq) {
            (x.vol, x.ganho, x.mudo, x.lado) = (y.vol, y.ganho, y.mudo, y.lado);
        }
    }
    let novas = a.bib.abre(&n)?;
    a.bib.salva(&n)?;
    *faixas = novas;
    a.carrega(&n, faixas.clone(), manter)?;
    *f = n;
    Ok(a.vista(f))
}

/// Muda dados de uma música, aberta ou não, sem tocar nas faixas.
fn mexe(app: &AppHandle, id: &str, muda: impl FnOnce(&mut Ficha) -> R<()>) -> R<Value> {
    let a = app.state::<App>();
    let aberta = a.aberta.lock().unwrap().as_ref().filter(|x| x.0.id == id).map(|x| x.0.clone());
    if aberta.is_some() {
        if a.painel.tocando.load(Relaxed) {
            return Err("Pare a música antes de mudar isso".into());
        }
        refaz(app, id, true, muda)?;
    } else {
        let _um = a.importando.try_lock().map_err(|_| "Espere terminar o que já está em andamento")?;
        let mut f = a.bib.ficha(id)?;
        muda(&mut f)?;
        a.bib.salva(&f)?;
    }
    a.bib.ficha(id).map(|f| resumo(&f))
}

fn parada(a: &App) -> R<()> {
    if a.painel.tocando.load(Relaxed) { Err("Pare a música antes de mexer nas faixas".into()) } else { Ok(()) }
}

fn abre(app: &AppHandle, id: &str) -> R<Value> {
    let a = app.state::<App>();
    if a.painel.tocando.load(Relaxed) {
        return Err("Pare a música antes de trocar".into());
    }
    let f = a.bib.ficha(id)?;
    let r = a.bib.prepara_tom(&f, &|m| *a.progresso.lock().unwrap() = m);
    a.progresso.lock().unwrap().clear();
    r?;
    let faixas = a.bib.abre(&f)?;
    let mut g = a.aberta.lock().unwrap();
    a.carrega(&f, faixas.clone(), false)?;
    let v = a.vista(&f);
    *g = Some((f, faixas));
    a.solos.lock().unwrap().clear();
    Ok(v)
}

/// Tira a música do programa e de todos os repertórios.
fn apaga(a: &App, id: &str) -> R<()> {
    let _um = a.importando.try_lock().map_err(|_| "Espere terminar o que já está em andamento")?;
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
    let mut rep = a.le("repertorios.json");
    let mut mudou = false;
    for l in rep["listas"].as_array_mut().into_iter().flatten() {
        if let Some(ids) = l["ids"].as_array_mut() {
            let n = ids.len();
            ids.retain(|x| x != id);
            mudou |= ids.len() != n;
        }
    }
    if mudou { grava(&a.arq("repertorios.json"), &serde_json::to_vec(&rep).unwrap()) } else { Ok(()) }
}

fn importa(a: &App, caminhos: Vec<String>) -> R<Value> {
    if let Some(z) = caminhos.iter().find(|c| ["zip", "rar", "7z"].iter().any(|x| c.to_lowercase().ends_with(&format!(".{x}")))) {
        let n = PathBuf::from(z).file_name().unwrap_or_default().to_string_lossy().to_string();
        return Err(format!("Extraia o {n} antes e solte aqui a pasta que sair dele"));
    }
    let _um = a.importando.lock().unwrap_or_else(|e| e.into_inner());
    let mut v = vec![];
    let r = pastas(caminhos).iter().try_for_each(|c| {
        v.extend(a.bib.importa(c, &|m| *a.progresso.lock().unwrap() = m)?.iter().map(resumo));
        Ok(())
    });
    a.progresso.lock().unwrap().clear();
    r.map(|_| json!(v))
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
    let pin = a.rede.pin.lock().unwrap().clone();
    let qr = e.first().map(|u| a.rede.qr(&format!("{u}#{pin}"))).unwrap_or_default();
    json!({"ligada": a.rede.on(), "pin": pin, "enderecos": e, "qr": qr})
}

fn liga_rede(app: &AppHandle) -> R<()> {
    let h = app.clone();
    app.state::<App>().rede.liga(Arc::new(move |c, v, eu| if eu.is_empty() || eu == LOCAL { Err("tela sem nome".into()) } else { executa(&h, c, v, eu) }))
}

fn holy_info(a: &App) -> Value {
    let c = a.holy.cfg.lock().unwrap();
    json!({"ligado": c.ligado, "endereco": c.endereco, "temToken": !c.token.is_empty(), "permissoes": holy::PERMISSOES})
}

/// Todos os comandos, venham da janela do programa ou do navegador de outro aparelho.
fn executa(app: &AppHandle, cmd: &str, v: Value, eu: &str) -> R<Value> {
    fn le<T: serde::de::DeserializeOwned>(v: &Value, k: &str) -> R<T> {
        serde_json::from_value(v[k].clone()).map_err(|_| format!("faltou ou veio errado: {k}"))
    }
    let a = &*app.state::<App>();
    let local = eu == LOCAL;
    if !local && matches!(cmd, "importa" | "completa" | "capas" | "poe_capa" | "fala" | "soma" | "apaga" | "fecha" | "rede" | "holy" | "pacote") {
        return Err("Isso só dá para fazer no computador".into());
    }
    // comandos que as outras telas precisam ver
    let mostra = matches!(cmd, "salva_repertorios" | "salva_ajustes" | "importa" | "completa" | "poe_capa" | "cria" | "soma" | "apaga" | "tira_faixa" | "abre" | "muda" | "faixa" | "tom" | "veloc" | "voz" | "pacote" | "renomeia" | "salva_volumes" | "solos" | "click");
    let r = match cmd {
        "estado" => Ok(estado(a, v["desde"].as_u64().unwrap_or(0), v["ate"].as_u64().unwrap_or(0), eu)),
        "inicio" => {
            let rev = a.mudancas.lock().unwrap().0;
            let todas = a.bib.todas();
            let musica = a.aberta.lock().unwrap().as_ref().map(|(f, _)| {
                let mut n = a.previa.lock().unwrap().clone().filter(|p| p.id == f.id).unwrap_or_else(|| f.clone());
                for x in n.faixas.iter_mut() {
                    if let Some(y) = f.faixas.iter().find(|y| y.arq == x.arq) {
                        *x = biblioteca::FaixaInfo { corte: x.corte, ..y.clone() };
                    }
                }
                a.vista(&n)
            });
            let mut rep = a.le("repertorios.json");
            if !rep["listas"].is_array() {
                // até a 0.3 existia uma lista só
                let ids = a.le("culto.json");
                rep = json!({"atual": 0, "listas": [{"nome": "Culto", "ids": if ids.is_array() { ids } else { json!([]) }}]});
            }
            Ok(json!({"rev": rev, "versao": env!("CARGO_PKG_VERSION"), "biblioteca": todas.iter().map(resumo).collect::<Vec<_>>(), "repertorios": rep, "ajustes": a.le("ajustes.json"), "pacotes": pacotes(a), "musica": musica, "solos": *a.solos.lock().unwrap(), "holy": holy_info(a), "fraco": fraco()}))
        }
        "salva_repertorios" => grava(&a.arq("repertorios.json"), &serde_json::to_vec(&v["v"]).unwrap()).map(|_| Value::Null),
        "salva_ajustes" => {
            aplica(a, &v["v"]);
            grava(&a.arq("ajustes.json"), &serde_json::to_vec(&v["v"]).unwrap()).map(|_| Value::Null)
        }
        "importa" => importa(a, le(&v, "caminhos")?),
        // música vazia: só o andamento e o tamanho; as faixas entram depois
        "cria" => {
            let (nome, tom): (String, String) = (le(&v, "nome")?, le(&v, "tom")?);
            Ok(resumo(&a.bib.cria(&nome, &tom, le(&v, "bpm")?, le(&v, "tempos")?, le(&v, "den")?, le(&v, "compassos")?)?))
        }
        "soma" => {
            a.livre(eu)?;
            parada(a)?;
            let c: Vec<String> = le(&v, "caminhos")?;
            let c: Vec<PathBuf> = c.into_iter().map(PathBuf::from).collect();
            refaz(app, &le::<String>(&v, "id")?, true, |f| a.bib.soma(f, &c, &|m| *a.progresso.lock().unwrap() = m))
        }
        "tira_faixa" => {
            a.livre(eu)?;
            parada(a)?;
            let arq: String = le(&v, "arq")?;
            refaz(app, &le::<String>(&v, "id")?, true, |f| a.bib.tira(f, &arq))
        }
        "apaga" => {
            a.livre(eu)?;
            apaga(a, &le::<String>(&v, "id")?).map(|_| Value::Null)
        }
        "abre" => {
            a.livre(eu)?;
            abre(app, &le::<String>(&v, "id")?)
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
            refaz(app, &le::<String>(&v, "id")?, true, |f| {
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
            refaz(app, &le::<String>(&v, "id")?, true, |f| {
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
            refaz(app, &le::<String>(&v, "id")?, false, |f| f.acelera(b))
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
            let _um = a.importando.try_lock().map_err(|_| "Espere terminar o que já está em andamento")?;
            let r = fala::instala(&|m| *a.progresso.lock().unwrap() = m);
            a.progresso.lock().unwrap().clear();
            r.map(|_| Value::Null)
        }
        // acha o que falta na música: tom, partes e capa
        "completa" => {
            a.livre(eu)?;
            let (mut fez, mut guia) = (vec![], false);
            let r = mexe(app, &le::<String>(&v, "id")?, |f| {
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
            mexe(app, &le::<String>(&v, "id")?, |f| a.bib.poe_capa(f, &b))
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
            if v["novoPin"] == true || a.rede.pin.lock().unwrap().is_empty() {
                *a.rede.pin.lock().unwrap() = rede::novo_pin();
            }
            match v["ligar"].as_bool() {
                Some(true) => liga_rede(app)?,
                Some(false) => a.rede.desliga(),
                None => {}
            }
            let pin = a.rede.pin.lock().unwrap().clone();
            grava(&a.arq("rede.json"), &serde_json::to_vec(&json!({"ligada": a.rede.on(), "pin": pin})).unwrap())?;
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
            app.exit(0);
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
    executa(&app, &c, v, LOCAL)
}

/// Os que leem disco, rede ou fazem conta: fora da thread da janela.
#[tauri::command]
async fn api_lenta(app: AppHandle, c: String, v: Value) -> R<Value> {
    tauri::async_runtime::spawn_blocking(move || executa(&app, &c, v, LOCAL)).await.map_err(|e| e.to_string())?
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
                None => app.path().document_dir()?.join("Multitrack"),
            };
            let bib = Biblioteca::nova(raiz)?;
            fala::mora_em(&bib.raiz);
            let minhas = vozes::carrega();
            let usa = std::fs::read(bib.raiz.join("voz.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["usa"].as_str().map(str::to_string)).filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':']) && !n.starts_with('.'));
            let jogo = Arc::new(vozes::com_pacote(&minhas, usa.map(|n| bib.raiz.join("guias").join(n)).as_deref()));
            let painel = Arc::new(Painel::default());
            painel.mudo.store(std::env::var_os("MULTITRACK_MUDO").is_some(), Relaxed);
            let (tx, rx) = rtrb::RingBuffer::new(256);
            let (lt, lx) = rtrb::RingBuffer::new(256);
            let ctl = Arc::new(som::Controle::default());
            let niveis = Arc::new(Niveis { ini: Instant::now(), fila: Default::default() });
            let motor = Motor::novo(painel.clone(), jogo.sons.clone(), vozes::numeros(&jogo.nomes), rx, lt);
            let a = App { bib, painel: painel.clone(), tx: Mutex::new(tx), ctl: ctl.clone(), minhas, vozes: Mutex::new(jogo), justas: Mutex::new(None), aberta: Mutex::new(None), pads: Mutex::new(Default::default()), importando: Mutex::new(()), previa: Mutex::new(None), mudancas: Default::default(), editor: Mutex::new(None), progresso: Default::default(), solos: Default::default(), pad: AtomicI64::new(-1), niveis: niveis.clone(), rede: Default::default(), holy: Default::default() };
            if let Ok(c) = serde_json::from_value(a.le("holyrics.json")) {
                *a.holy.cfg.lock().unwrap() = c;
            }
            holy::segue(a.holy.clone(), painel.clone());
            let rede = a.le("rede.json");
            *a.rede.pin.lock().unwrap() = rede["pin"].as_str().unwrap_or("").to_string();
            aplica(&a, &a.le("ajustes.json"));
            app.manage(a);
            if rede["ligada"] == true && rede["pin"].as_str().is_some_and(|p| p.len() == 6) {
                let _ = liga_rede(app.handle());
            }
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
                let a = j.state::<App>();
                let motivo = if a.painel.tocando.load(Relaxed) { "tocando" } else if a.importando.try_lock().is_err() { "importando" } else { "" };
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
