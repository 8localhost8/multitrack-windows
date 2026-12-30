//! Drum pad: presets com até 10 grupos de 9 pads (6 grandes e 3 finos em cima). Cada pad toca um áudio guardado no programa.

use crate::biblioteca::{decodifica_ate, e_audio, grava, quantiza, R};
use crate::motor::Cmd;
use crate::App;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub const GRUPOS: usize = 10;
pub const PADS: usize = 9;
pub const TODOS: usize = GRUPOS * PADS;
/// segundos de um pad
const MAIOR: usize = 60;
/// memória dos sons de um preset: o notebook da igreja tem 2 GB
const MEMORIA: usize = 200 << 20;
/// arquivo mandado pelo tablet ou celular
pub const ENVIO: u64 = 40 << 20;
const PRESETS: usize = 50;

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Pad {
    pub nome: String,
    /// arquivo na pasta `drumpad`; vazio = pad sem som
    pub som: String,
    pub cor: u8,
    /// 0 a 1; 0,8 = volume original
    pub vol: f32,
    /// -1 esquerda, 1 direita
    pub lado: f32,
    /// 0 = toca uma vez, 1 = repete até tocar de novo, 2 = só enquanto segura
    pub modo: u8,
    /// ao tocar, cala os outros pads do grupo
    pub corta: bool,
    /// sai junto do click, só nos fones
    pub fones: bool,
}
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Grupo {
    pub nome: String,
    pub pads: Vec<Pad>,
}
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Preset {
    pub nome: String,
    pub grupos: Vec<Grupo>,
}
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Tudo {
    /// sobe a cada mudança: duas telas não passam uma por cima da outra
    pub versao: u64,
    pub usa: usize,
    pub vol: f32,
    pub presets: Vec<Preset>,
}

fn curto(s: &str, n: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(n).collect()
}
fn vazio(k: usize) -> Pad {
    Pad { cor: k as u8, vol: 0.8, ..Default::default() }
}
pub fn grupo(nome: String) -> Grupo {
    Grupo { nome, pads: (0..PADS).map(vazio).collect() }
}

impl Tudo {
    /// Nada fora do normal entra: veio da rede ou de um arquivo.
    pub fn arruma(&mut self) {
        self.presets.truncate(PRESETS);
        if self.presets.is_empty() {
            self.presets.push(Preset { nome: "Meu preset".into(), grupos: vec![] });
        }
        self.usa = self.usa.min(self.presets.len() - 1);
        self.vol = if self.vol.is_finite() { self.vol.clamp(0.0, 1.0) } else { 0.8 };
        for (i, p) in self.presets.iter_mut().enumerate() {
            p.nome = curto(&p.nome, 30);
            if p.nome.is_empty() {
                p.nome = format!("Preset {}", i + 1);
            }
            p.grupos.truncate(GRUPOS);
            if p.grupos.is_empty() {
                p.grupos.push(grupo("Grupo 1".into()));
            }
            for (i, g) in p.grupos.iter_mut().enumerate() {
                g.nome = curto(&g.nome, 16);
                if g.nome.is_empty() {
                    g.nome = format!("Grupo {}", i + 1);
                }
                g.pads.truncate(PADS);
                for x in g.pads.iter_mut() {
                    x.nome = curto(&x.nome, 24);
                    x.vol = if x.vol.is_finite() { x.vol.clamp(0.0, 1.0) } else { 0.8 };
                    x.lado = if x.lado.is_finite() { x.lado.clamp(-1.0, 1.0) } else { 0.0 };
                    x.modo = x.modo.min(2);
                    x.cor = x.cor.min(11);
                    if !nome_certo(&x.som) {
                        x.som.clear();
                    }
                }
                while g.pads.len() < PADS {
                    g.pads.push(vazio(g.pads.len()));
                }
            }
        }
    }
    fn usados(&self) -> std::collections::HashSet<&str> {
        self.presets.iter().flat_map(|p| &p.grupos).flat_map(|g| &g.pads).map(|p| p.som.as_str()).collect()
    }
}

/// Só os nomes que o próprio programa dá.
fn nome_certo(n: &str) -> bool {
    n.len() == 24 && n.ends_with(".som") && n[..20].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Um som pronto na memória: 48 kHz, 1 ou 2 canais.
pub struct Amostra {
    pub canais: usize,
    pub d: Vec<i16>,
}
impl Amostra {
    pub fn quadros(&self) -> usize {
        self.d.len() / self.canais
    }
}

/// O que muda sem recarregar os sons.
#[derive(Default)]
pub struct Jeito {
    pub vol: AtomicU32,
    pub lado: AtomicU32,
    /// modo, corta e fones, um em cada byte
    pub liga: AtomicU32,
}
impl Jeito {
    pub fn poe(&self, p: &Pad) {
        self.vol.store((p.vol * p.vol * 1.5625).to_bits(), Relaxed);
        self.lado.store(p.lado.to_bits(), Relaxed);
        self.liga.store(p.modo as u32 | (p.corta as u32) << 8 | (p.fones as u32) << 16, Relaxed);
    }
}
/// Os sons do preset em uso.
pub struct Kit {
    pub sons: Vec<Option<Arc<Amostra>>>,
    pub jeitos: Vec<Jeito>,
}

pub fn carrega(raiz: &Path, p: &Preset, antes: &HashMap<String, Arc<Amostra>>) -> (Kit, HashMap<String, Arc<Amostra>>) {
    let mut ja = HashMap::new();
    let mut sons = vec![None; TODOS];
    let jeitos: Vec<Jeito> = (0..TODOS).map(|_| Jeito::default()).collect();
    for (g, gr) in p.grupos.iter().enumerate().take(GRUPOS) {
        for (k, x) in gr.pads.iter().enumerate().take(PADS) {
            let n = g * PADS + k;
            jeitos[n].poe(x);
            if x.som.is_empty() {
                continue;
            }
            if !ja.contains_key(&x.som) {
                let Some(a) = antes.get(&x.som).cloned().or_else(|| le(&raiz.join("drumpad").join(&x.som)).map(Arc::new)) else { continue };
                ja.insert(x.som.clone(), a);
            }
            sons[n] = ja.get(&x.som).cloned();
        }
    }
    (Kit { sons, jeitos }, ja)
}

/// Primeiro byte: canais. Depois, as amostras de 16 bits.
fn le(p: &Path) -> Option<Amostra> {
    let b = std::fs::read(p).ok()?;
    let canais = *b.first()? as usize;
    let d: Vec<i16> = b[1..].chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]])).collect();
    ((1..=2).contains(&canais) && d.len() >= canais).then_some(Amostra { canais, d })
}

fn guarda(raiz: &Path, canais: usize, d: &[f32]) -> R<String> {
    let mut b = vec![canais as u8];
    b.extend(d.iter().flat_map(|v| quantiza(*v)));
    let h: String = Sha256::digest(&b).iter().take(10).map(|x| format!("{x:02x}")).collect();
    let (dir, n) = (raiz.join("drumpad"), format!("{h}.som"));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !dir.join(&n).is_file() {
        grava(&dir.join(&n), &b)?;
    }
    Ok(n)
}

/// Lê o áudio e guarda uma cópia no programa: o pad não depende do pendrive nem do HD.
pub fn traz(raiz: &Path, arq: &Path) -> R<String> {
    if !e_audio(arq) {
        return Err("Esse arquivo não é um áudio que eu conheço".into());
    }
    let (canais, mut d) = decodifica_ate(arq, MAIOR + 1).map_err(|_| "Não consegui ler esse áudio. Use WAV, MP3, M4A, FLAC ou OGG")?;
    if d.len() / canais > MAIOR * 48000 {
        return Err(format!("Esse áudio é longo demais para um pad. O limite é {MAIOR} segundos."));
    }
    // silêncio no começo vira atraso no toque
    let ini = d.chunks(canais).position(|q| q.iter().any(|v| v.abs() > 0.004)).ok_or("Esse áudio está em silêncio")?;
    d.drain(..ini.saturating_sub(24) * canais);
    guarda(raiz, canais, &d)
}

pub fn nome_de(arq: &str) -> String {
    let n = Path::new(arq).file_stem().map(|x| x.to_string_lossy().replace('_', " ")).unwrap_or_default();
    curto(&n, 24)
}

/// O preset cabe na memória?
pub fn cabe(raiz: &Path, p: &Preset) -> R<()> {
    let v: std::collections::HashSet<&str> = p.grupos.iter().flat_map(|g| &g.pads).filter(|p| !p.som.is_empty()).map(|p| p.som.as_str()).collect();
    let t: u64 = v.iter().filter_map(|n| std::fs::metadata(raiz.join("drumpad").join(n)).ok()).map(|m| m.len()).sum();
    if t as usize > MEMORIA { Err("Os sons desse preset ficaram grandes demais para a memória. Use áudios mais curtos ou outro preset.".into()) } else { Ok(()) }
}

/// Apaga os sons que nenhum pad usa mais.
pub fn limpa(raiz: &Path, t: &Tudo) {
    let usados = t.usados();
    for x in std::fs::read_dir(raiz.join("drumpad")).into_iter().flatten().flatten() {
        let n = x.file_name().to_string_lossy().to_string();
        if nome_certo(&n) && !usados.contains(n.as_str()) {
            let _ = std::fs::remove_file(x.path());
        }
    }
}

pub fn arquivo(raiz: &Path) -> PathBuf {
    raiz.join("drumpad.json")
}
pub fn abre(raiz: &Path) -> R<Tudo> {
    let mut t: Tudo = match std::fs::read(arquivo(raiz)) {
        // arquivo estragado não vira preset vazio por cima do que a pessoa montou
        Ok(b) => serde_json::from_slice(&b).map_err(|_| "O arquivo do drum pad está estragado (drumpad.json)")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let t = de_fabrica(raiz)?;
            salva(raiz, &t)?;
            t
        }
        Err(e) => return Err(e.to_string()),
    };
    t.arruma();
    Ok(t)
}
pub fn salva(raiz: &Path, t: &Tudo) -> R<()> {
    grava(&arquivo(raiz), &serde_json::to_vec(t).map_err(|e| e.to_string())?)
}

/// Uma bateria simples feita por conta, para o drum pad já abrir tocando.
fn de_fabrica(raiz: &Path) -> R<Tudo> {
    use std::f32::consts::TAU;
    let sr = 48000.0;
    let mut semente = 0x1234_5678u32;
    let mut chiado = move || {
        semente ^= semente << 13;
        semente ^= semente >> 17;
        semente ^= semente << 5;
        semente as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let mut feito = |seg: f32, f: &dyn Fn(f32, f32, f32) -> f32| -> Vec<f32> {
        let (n, mut antes) = ((seg * sr) as usize, 0.0);
        (0..n).map(|i| {
            let (t, r) = (i as f32 / sr, chiado());
            // r: chiado; r - antes: só o agudo dele
            let v = f(t, r, r - antes);
            antes = r;
            v * (1.0 - i as f32 / n as f32).min(0.05) * 20.0
        }).collect()
    };
    // tambor: a nota cai de `a` para `b`
    let tambor = |t: f32, a: f32, b: f32, cai: f32| (TAU * (b * t + (a - b) * (1.0 - (-t * cai).exp()) / cai)).sin();
    let sons: [(&str, u8, Vec<f32>); PADS] = [
        ("Chimbal fechado", 4, feito(0.09, &|t, _, g| g * 0.35 * (-t * 60.0).exp())),
        ("Chimbal aberto", 4, feito(0.6, &|t, _, g| g * 0.3 * (-t * 8.0).exp())),
        ("Prato", 5, feito(2.2, &|t, r, g| (g * 0.35 + r * 0.08) * (-t * 2.2).exp())),
        ("Tom agudo", 2, feito(0.5, &|t, _, _| tambor(t, 260.0, 190.0, 18.0) * 0.7 * (-t * 8.0).exp())),
        ("Tom médio", 2, feito(0.6, &|t, _, _| tambor(t, 200.0, 140.0, 16.0) * 0.75 * (-t * 7.0).exp())),
        ("Surdo", 2, feito(0.8, &|t, _, _| tambor(t, 140.0, 85.0, 14.0) * 0.8 * (-t * 5.5).exp())),
        ("Bumbo", 0, feito(0.45, &|t, r, _| tambor(t, 170.0, 48.0, 35.0) * 0.9 * (-t * 9.0).exp() + r * 0.15 * (-t * 300.0).exp())),
        ("Caixa", 1, feito(0.3, &|t, r, _| tambor(t, 260.0, 185.0, 40.0) * 0.4 * (-t * 22.0).exp() + r * 0.45 * (-t * 17.0).exp())),
        ("Palma", 3, feito(0.3, &|t, r, _| r * 0.6 * if t < 0.03 { (-(t % 0.01) * 250.0).exp() } else { (-(t - 0.03) * 18.0).exp() })),
    ];
    let mut g = grupo("Bateria".into());
    for (p, (nome, cor, d)) in g.pads.iter_mut().zip(&sons) {
        *p = Pad { nome: nome.to_string(), som: guarda(raiz, 1, d)?, cor: *cor, vol: 0.8, ..Default::default() };
    }
    Ok(Tudo { versao: 1, usa: 0, vol: 0.8, presets: vec![Preset { nome: "Bateria simples".into(), grupos: vec![g] }] })
}

// ---------- com o programa

/// O drum pad só ocupa memória depois que alguém abre a tela dele.
#[derive(Default)]
pub struct Mesa {
    tudo: Mutex<Option<Tudo>>,
    sons: Mutex<HashMap<String, Arc<Amostra>>>,
    kit: Mutex<Option<Arc<Kit>>>,
    pub versao: AtomicU64,
}
const NAO_HA: &str = "Esse pad não existe mais";

fn liga(a: &App, t: &Tudo) -> R<()> {
    let p = &t.presets[t.usa];
    a.painel.vol_pads.store((t.vol * t.vol * 1.5625).to_bits(), Relaxed);
    let mut ja = a.dp.sons.lock().unwrap();
    let (k, novos) = carrega(&a.bib.raiz, p, &ja);
    *ja = novos;
    let k = Arc::new(k);
    *a.dp.kit.lock().unwrap() = Some(k.clone());
    a.manda(Cmd::Kit(k))
}
/// Abre na primeira vez que alguém usa.
fn com<T>(a: &App, f: impl FnOnce(&mut Tudo) -> R<T>) -> R<T> {
    let mut g = a.dp.tudo.lock().unwrap();
    if g.is_none() {
        let t = abre(&a.bib.raiz)?;
        limpa(&a.bib.raiz, &t);
        liga(a, &t)?;
        a.dp.versao.store(t.versao, Relaxed);
        *g = Some(t);
    }
    f(g.as_mut().ok_or(NAO_HA)?)
}
/// Grava e põe no som.
fn troca(a: &App, t: &mut Tudo, mut n: Tudo) -> R<()> {
    n.arruma();
    n.versao = t.versao + 1;
    cabe(&a.bib.raiz, &n.presets[n.usa])?;
    salva(&a.bib.raiz, &n)?;
    let sons = |t: &Tudo| t.presets[t.usa].grupos.iter().flat_map(|g| g.pads.iter().map(|p| p.som.clone())).collect::<Vec<_>>();
    let mudou = sons(t) != sons(&n);
    *t = n;
    a.dp.versao.store(t.versao, Relaxed);
    if mudou {
        return liga(a, t);
    }
    a.painel.vol_pads.store((t.vol * t.vol * 1.5625).to_bits(), Relaxed);
    if let Some(k) = a.dp.kit.lock().unwrap().as_ref() {
        for (j, p) in k.jeitos.chunks(PADS).zip(&t.presets[t.usa].grupos).flat_map(|(j, g)| j.iter().zip(&g.pads)) {
            j.poe(p);
        }
    }
    Ok(())
}

pub fn mostra(a: &App) -> R<Value> {
    com(a, |t| Ok(json!(t)))
}
/// A tela manda tudo; `versao` diz de onde ela partiu.
pub fn muda(a: &App, mut n: Tudo) -> R<Value> {
    n.arruma();
    com(a, |t| {
        if n.versao != t.versao {
            return Err("Outra tela mudou o drum pad agora. Já atualizei aqui: tente de novo.".into());
        }
        troca(a, t, n)?;
        Ok(json!(t))
    })
}
/// Volume com o dedo no fader: só vai para o disco no fim.
pub fn volume(a: &App, v: f32, fim: bool) -> R<Value> {
    let v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.8 };
    a.painel.vol_pads.store((v * v * 1.5625).to_bits(), Relaxed);
    if fim {
        com(a, |t| {
            let mut n = t.clone();
            n.vol = v;
            troca(a, t, n)
        })?;
    }
    Ok(json!(a.dp.versao.load(Relaxed)))
}
pub fn bate(a: &App, n: usize, dedo: bool) -> R<()> {
    if a.dp.versao.load(Relaxed) == 0 {
        com(a, |_| Ok(()))?; // o programa reabriu com o tablet já nesta tela
    }
    a.manda(Cmd::Bate(n, dedo))
}
/// Põe áudios a partir de um pad: vários de uma vez enchem os seguintes do mesmo grupo.
pub fn poe(a: &App, preset: usize, g: usize, pad: usize, arqs: &[(PathBuf, String)]) -> R<Value> {
    if pad >= PADS || arqs.is_empty() {
        return Err(NAO_HA.into());
    }
    com(a, |_| Ok(()))?;
    // ler o áudio demora: os toques continuam enquanto isso
    let mut novos = vec![];
    for (p, nome) in arqs.iter().take(PADS - pad) {
        novos.push((traz(&a.bib.raiz, p).map_err(|e| if arqs.len() > 1 { format!("{nome}: {e}") } else { e })?, nome_de(nome)));
    }
    com(a, |t| {
        let mut n = t.clone();
        let l = n.presets.get_mut(preset).and_then(|p| p.grupos.get_mut(g)).ok_or(NAO_HA)?;
        for (x, (som, nome)) in l.pads[pad..].iter_mut().zip(novos) {
            (x.som, x.nome) = (som, nome);
        }
        troca(a, t, n)?;
        Ok(json!(t))
    })
}
/// Áudio que veio do tablet ou do celular. `onde`: preset, grupo e pad.
pub fn recebe(a: &App, de: &mut dyn std::io::Read, nome: &str, onde: &str) -> R<Value> {
    let v: Vec<usize> = onde.split('-').filter_map(|x| x.parse().ok()).collect();
    let [p, g, k] = v[..] else { return Err(NAO_HA.into()) };
    let ext: String = Path::new(nome).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    static VEZ: AtomicU64 = AtomicU64::new(0);
    let arq = a.bib.raiz.join(format!("chegando-{}.{}", VEZ.fetch_add(1, Relaxed), if ext.bytes().all(|b| b.is_ascii_alphanumeric()) && ext.len() < 6 { ext } else { String::new() }));
    if !e_audio(&arq) {
        return Err("Esse arquivo não é um áudio que eu conheço. Use WAV, MP3, M4A, FLAC ou OGG.".into());
    }
    let r = std::fs::File::create(&arq).and_then(|mut f| std::io::copy(de, &mut f)).map_err(|_| "O envio parou no meio. Tente de novo.".to_string()).and_then(|_| poe(a, p, g, k, &[(arq.clone(), nome.into())]));
    let _ = std::fs::remove_file(arq);
    r
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn arruma_o_que_vem_errado() {
        let mut t: Tudo = serde_json::from_value(serde_json::json!({"usa": 9, "vol": 7.0, "presets": [{"nome": " \n", "grupos": (0..14).map(|_| serde_json::json!({"pads": (0..12).map(|_| serde_json::json!({"som": "../../musica.json", "modo": 9, "vol": -3.0, "cor": 200})).collect::<Vec<_>>()})).collect::<Vec<_>>()}]})).unwrap();
        t.arruma();
        assert_eq!((t.usa, t.vol, t.presets[0].grupos.len()), (0, 1.0, GRUPOS));
        assert!(t.presets[0].grupos.iter().all(|g| g.pads.len() == PADS && g.pads.iter().all(|p| p.som.is_empty() && p.modo == 2 && p.vol == 0.0 && p.cor == 11)));
        assert_eq!(t.presets[0].nome, "Preset 1");
        let mut v = Tudo::default();
        v.arruma();
        assert_eq!(v.presets[0].grupos[0].pads.len(), PADS);
    }
}
