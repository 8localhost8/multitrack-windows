//! Motor de som. Tudo aqui roda dentro do callback de áudio: sem alocar, sem travar, sem ler
//! disco de propósito (as faixas são mapeadas na memória e aquecidas por outra thread).
//! O relógio é contado em amostras, então salto, guia e click caem exatamente no lugar.

use crate::drumpad::{Amostra, Kit};
use crate::fonte::Som;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

pub const SR: f64 = 48000.0;
pub const MAX_CANAIS: usize = 67; // 64 faixas + guia + pad + click
pub const GUIA: usize = 64;
pub const PAD: usize = 65;
pub const CLICK: usize = 66;
const EMENDA: i64 = 288; // 6 ms
const BLOCO: usize = 128;
/// acima disso o limitador abaixa o som em vez de deixar estourar
const TETO: f32 = 0.89;

pub struct Faixa {
    pub som: Arc<Som>,
    pub quadros: i64,
    pub fones: bool,
    /// voz guia que já veio gravada na multitrack
    pub guia: bool,
    /// onde o começo do arquivo cai na música, e o trecho dele que toca
    pub desl: i64,
    pub de: i64,
    pub ate: i64,
}

/// 5 ms de subida e descida nos cortes, para não estalar
const BORDA: i64 = 240;

impl Faixa {
    #[cfg(test)]
    fn ler(&self, q: i64) -> (f32, f32) {
        let mut o = [[0f32; 2]; BLOCO];
        self.ler_bloco(q, 1, &mut o);
        (o[0][0], o[0][1])
    }

    /// `n` quadros seguidos a partir de `q`, com silêncio fora do trecho que toca.
    #[inline]
    fn ler_bloco(&self, q: i64, n: usize, o: &mut [[f32; 2]; BLOCO]) {
        let q = q - self.desl;
        let (a, z) = (q.max(self.de), (q + n as i64).min(self.ate));
        if a >= z {
            return o[..n].fill([0.0; 2]);
        }
        let (i, k) = ((a - q) as usize, (z - q) as usize);
        o[..i].fill([0.0; 2]);
        o[k..n].fill([0.0; 2]);
        self.som.le(a, &mut o[i..k]);
        if self.de > 0 && a < self.de + BORDA {
            for (x, q) in o[i..k].iter_mut().zip(a..).take_while(|x| x.1 < self.de + BORDA) {
                *x = x.map(|v| v * (q - self.de) as f32 / BORDA as f32);
            }
        }
        if self.ate < self.quadros && z > self.ate - BORDA {
            for (x, q) in o[i..k].iter_mut().zip(a..).filter(|x| x.1 > self.ate - BORDA) {
                *x = x.map(|v| v * (self.ate - q) as f32 / BORDA as f32);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub ini: i64,
    pub fim: i64,
    pub voz: Option<usize>,
}

pub struct Musica {
    pub faixas: Arc<Vec<Faixa>>,
    pub itens: Vec<Item>,
    /// tamanho da batida em amostras; 0 = sem andamento conhecido
    pub batida: f64,
    pub tempos: i64,
    /// amostra do primeiro tempo 1
    pub inicio: f64,
    /// (amostra em que a coisa entra, voz que avisa um compasso antes), em ordem
    pub guias: Vec<(i64, usize)>,
    /// as mesmas vozes do motor, encurtadas para caber no andamento desta música
    pub vozes: Arc<Vec<Vec<f32>>>,
    /// a multitrack já traz a guia dela: a voz do app só entra quando a música salta
    pub tem_guia: bool,
    /// a pessoa escolheu a guia do app nesta música: ela fala o nome de todas as partes
    pub guia_app: bool,
    /// de quantos em quantos tempos o click do app bate: 0,5 é o dobro, 2 é a metade
    pub passo: f64,
}

/// Os passos que a pessoa pode escolher; 0 = o click de sempre.
pub const PASSOS: [f64; 6] = [0.0, 0.5, 1.0, 2.0, 3.0, 4.0];
/// O passo do click que cabe no compasso: sem caber certinho, o click trocaria de lugar a cada compasso.
pub fn passo_certo(passo: f64, tempos: i64) -> f64 {
    if passo == 0.5 || ([2.0, 3.0, 4.0].contains(&passo) && tempos % passo as i64 == 0) { passo } else { 1.0 }
}

impl Musica {
    /// Contagem de entrada: (quantos números por compasso, tempos da música em cada número).
    fn conta(&self) -> (i64, i64) {
        let p = self.passo.max(1.0) as i64;
        // click mais lento que ainda dá três batidas por compasso: conta junto com ele
        if p > 1 && self.tempos / p >= 3 {
            return ((self.tempos / p).min(6), p);
        }
        let n = self.tempos.clamp(1, 6);
        (if n > p { n - n % p } else { n }, 1)
    }
    fn guia_em(&self, q: i64) -> Option<usize> {
        self.guias.iter().find(|g| (g.0 - q).abs() < 1000).map(|g| g.1)
    }
    /// Quantas amostras antes da entrada cada fala começa: (nome da parte, guia).
    /// Conta de trás para a frente, para tudo terminar antes dos números ou da entrada.
    fn antes(&self, nome: Option<usize>, guia: Option<usize>, numeros: bool) -> (i64, i64) {
        let comp = (self.batida * self.tempos as f64) as i64;
        let dur = |v: usize| self.vozes[v].len() as i64 + 1500;
        match (nome, guia) {
            (Some(a), Some(b)) => {
                let g = (comp / 2).max(dur(b));
                (comp.max(g + dur(a)), g)
            }
            (a, b) => {
                let resto = if numeros { (self.batida * 2.0) as i64 } else { 0 };
                let x = a.or(b).map_or(0, |v| comp.max(resto + dur(v)));
                (x, x)
            }
        }
    }
    pub fn inicio_de(&self, k: usize) -> i64 {
        self.itens[..k.min(self.itens.len())].iter().map(|i| i.fim - i.ini).sum()
    }
    pub fn duracao(&self) -> i64 {
        self.inicio_de(self.itens.len())
    }
    fn acha(&self, p: i64) -> (usize, i64) {
        let mut s = 0;
        for (k, i) in self.itens.iter().enumerate() {
            let d = i.fim - i.ini;
            if p < s + d {
                return (k, i.ini + p - s);
            }
            s += d;
        }
        (0, self.itens.first().map_or(0, |i| i.ini))
    }
    /// próxima linha da grade (em amostras do arquivo) a partir de `q`; `n` batidas por linha
    fn grade(&self, q: i64, n: f64) -> i64 {
        let passo = self.batida * n;
        let k = ((q as f64 - self.inicio) / passo - 1e-6).ceil();
        (self.inicio + k * passo).round() as i64
    }
}

pub enum Cmd {
    /// música nova; `manter` preserva a posição (mudou só volume, partes ou andamento)
    Carrega(Arc<Musica>, bool),
    /// solta a música aberta: nada fica carregado
    Solta,
    Toca,
    Pausa,
    Para,
    /// vai para a parte: `true` = quando a atual acabar, `false` = no próximo compasso
    Pula(usize, bool),
    Vai(i64),
    Fade,
    Aviso(usize),
    Pad(Option<Arc<Vec<f32>>>),
    /// outro jogo de vozes guia
    Vozes(Arc<Vec<Vec<f32>>>),
    /// os sons do drum pad
    Kit(Arc<Kit>),
    /// dedo no pad (`true`) ou fora dele
    Bate(usize, bool),
    /// cala o drum pad
    Cala,
}

/// O que sai do callback para ser descartado fora dele.
pub enum Lixo {
    Musica(#[allow(dead_code)] Arc<Musica>),
    Pad(#[allow(dead_code)] Arc<Vec<f32>>),
    Vozes(#[allow(dead_code)] Arc<Vec<Vec<f32>>>),
    Kit(#[allow(dead_code)] Arc<Kit>),
    Som(#[allow(dead_code)] Arc<Amostra>),
}

/// Um som do drum pad tocando.
struct Batida {
    pad: usize,
    som: Arc<Amostra>,
    pos: usize,
    /// 1 = cheio; ao calar, desce até 0 sem estalo
    env: f32,
    some: bool,
}
const BATIDAS: usize = 32;
/// 5 ms para calar
const SOME: f32 = 1.0 / 240.0;

pub struct Painel {
    pub vol: [AtomicU32; MAX_CANAIS],
    /// ganho por cima do volume (1 = 0 dB)
    pub ganho: [AtomicU32; MAX_CANAIS],
    pub calado: [AtomicBool; MAX_CANAIS],
    /// -1 esquerda, 0 meio, 1 direita
    pub lado: [AtomicU32; MAX_CANAIS],
    pub pico: [AtomicU32; MAX_CANAIS],
    pub mestre: AtomicU32,
    pub pico_mestre: AtomicU32,
    /// esquerda e direita do que sai para a igreja
    pub pico_lados: [AtomicU32; 2],
    /// volume do drum pad inteiro, já na curva
    pub vol_pads: AtomicU32,
    /// pads que estão repetindo, um bit para cada
    pub batendo: [AtomicU32; 3],
    pub repetir: AtomicBool,
    /// compassos de contagem antes de começar: 0, 1 ou 2
    pub contar: AtomicU32,
    /// guias marcadas nos compassos
    pub guias: AtomicBool,
    /// "três, quatro" depois da guia
    pub conta_guia: AtomicBool,
    /// batidas de fade ao saltar de uma parte para outra; 0 = corte seco
    pub fade_parte: AtomicU32,
    pub fade_s: AtomicU32,
    /// click do próprio app tocando junto com a música
    pub click: AtomicBool,
    /// click durante a contagem
    pub click_conta: AtomicBool,
    pub click_som: AtomicU32,
    /// 1 = só os tempos, 2 = com o "e" no meio
    pub click_sub: AtomicU32,
    pub click_forte: AtomicBool,
    /// quando o app fala o nome das partes: 0 = só nos saltos, 1 = em todas, 2 = nunca
    pub fala: AtomicU32,
    /// 0 = tudo junto, 1 = fones na esquerda e banda na direita, 2 = fones em 3/4 e banda em 1/2
    pub saida: AtomicU32,
    pub mudo: AtomicBool,
    // estado publicado
    pub tocando: AtomicBool,
    pub sumindo: AtomicBool,
    pub pos: AtomicI64,
    pub atual: AtomicI64,
    pub fila: AtomicI64,
    pub leitura: AtomicI64,
    /// amostras que faltam para a música começar (contagem)
    pub contando: AtomicI64,
    pub blocos: AtomicU64,
    pub pior_us: AtomicU64,
}

impl Default for Painel {
    fn default() -> Self {
        let um = 1f32.to_bits();
        Painel {
            vol: std::array::from_fn(|_| AtomicU32::new(um)),
            ganho: std::array::from_fn(|_| AtomicU32::new(um)),
            calado: std::array::from_fn(|_| AtomicBool::new(false)),
            lado: std::array::from_fn(|_| AtomicU32::new(0)),
            pico: std::array::from_fn(|_| AtomicU32::new(0)),
            mestre: AtomicU32::new(um),
            pico_mestre: AtomicU32::new(0),
            pico_lados: std::array::from_fn(|_| AtomicU32::new(0)),
            vol_pads: AtomicU32::new(um),
            batendo: std::array::from_fn(|_| AtomicU32::new(0)),
            repetir: AtomicBool::new(false),
            contar: AtomicU32::new(0),
            guias: AtomicBool::new(true),
            conta_guia: AtomicBool::new(true),
            fade_parte: AtomicU32::new(1),
            fade_s: AtomicU32::new(4),
            click: AtomicBool::new(false),
            click_conta: AtomicBool::new(false),
            click_som: AtomicU32::new(0),
            click_sub: AtomicU32::new(1),
            click_forte: AtomicBool::new(true),
            fala: AtomicU32::new(0),
            saida: AtomicU32::new(0),
            mudo: AtomicBool::new(false),
            tocando: AtomicBool::new(false),
            sumindo: AtomicBool::new(false),
            pos: AtomicI64::new(0),
            atual: AtomicI64::new(0),
            fila: AtomicI64::new(-1),
            leitura: AtomicI64::new(0),
            contando: AtomicI64::new(0),
            blocos: AtomicU64::new(0),
            pior_us: AtomicU64::new(0),
        }
    }
}

#[derive(Clone, Copy)]
struct Fala {
    voz: usize,
    t: i64,
    /// amostra em que deve calar (cancelada), ou MAX
    corta: i64,
    /// aviso solto pela tela: não é cancelado por salto
    solta: bool,
}

#[derive(Clone, Copy)]
struct Troca {
    /// instante exato do tempo forte da parte nova
    t: i64,
    /// None = fim da música
    k: Option<usize>,
    contigua: bool,
    /// quando a passagem começa a soar: depois disso não dá para desistir
    de: i64,
}

/// Leitura tocando: no instante `t0` está na amostra `q0` do arquivo.
#[derive(Clone, Copy)]
struct Cabeca {
    t0: i64,
    q0: i64,
    entra: i64, // duração da entrada suave
    sai: i64,   // instante em que começa a sair, ou MAX
    some: i64,  // duração da saída
    corta: i64, // parada seca (stop), mesmo no meio de um fade, ou MAX
}

impl Cabeca {
    fn q(&self, t: i64) -> i64 {
        self.q0 + t - self.t0
    }
    fn acaba(&self) -> i64 {
        self.sai.saturating_add(self.some).min(self.corta.saturating_add(EMENDA))
    }
    /// `seco`: click e guia não fazem fade, trocam no fim dele para continuar claros nos fones.
    fn ganho(&self, t: i64, seco: bool) -> f32 {
        if t < self.t0 || t >= self.acaba() {
            return 0.0;
        }
        let (entra, some) = if seco { (self.entra.min(EMENDA), self.some.min(EMENDA)) } else { (self.entra, self.some) };
        let (t0, sai) = (self.t0 + self.entra - entra, self.sai.saturating_add(self.some - some));
        let mut g = 1.0;
        if t - t0 < entra {
            g = (t - t0).max(0) as f32 / entra as f32;
        }
        if t > sai {
            g *= 1.0 - (t - sai) as f32 / some as f32;
        }
        if t > self.corta {
            g *= 1.0 - (t - self.corta) as f32 / EMENDA as f32;
        }
        g
    }
    /// O `ganho` de `n` amostras seguidas. `None` = nada soa neste bloco.
    fn ganhos(&self, t: i64, n: usize, seco: bool) -> Option<[f32; BLOCO]> {
        let z = t + n as i64;
        if z <= self.t0 || t >= self.acaba() {
            return None;
        }
        let mut g = [1.0; BLOCO];
        // no meio da parte, longe da entrada e da saída, é sempre 1
        if t < self.t0 + self.entra || z > self.sai.min(self.corta) {
            for (i, x) in g[..n].iter_mut().enumerate() {
                *x = self.ganho(t + i as i64, seco);
            }
        }
        Some(g)
    }
}

pub struct Motor {
    pub painel: Arc<Painel>,
    pub vozes: Arc<Vec<Vec<f32>>>,
    pub numeros: [usize; 6],
    cmds: rtrb::Consumer<Cmd>,
    lixo: rtrb::Producer<Lixo>,
    m: Option<Arc<Musica>>,
    t: i64,
    tocando: bool,
    pos0: i64,
    k: usize,
    seg_t: i64,
    seg_q: i64,
    cabecas: [Option<Cabeca>; 4],
    troca: Option<Troca>,
    fila: Option<usize>,
    /// a parte da fila espera a atual acabar
    no_fim: bool,
    corrigiu: bool,
    falas: [Option<Fala>; 24],
    /// entrada (no arquivo) da última guia já anunciada nesta passagem
    guia_ate: i64,
    /// de quando até quando a guia da faixa fica quieta para o app avisar o salto
    abafa: (i64, i64),
    /// contagem em andamento: (instante do tempo 1, batidas)
    contagem: Option<(i64, i64)>,
    clicks: Vec<[Vec<f32>; 3]>,
    ganhos: [f32; MAX_CANAIS],
    lados: [f32; MAX_CANAIS],
    ganho_mestre: f32,
    /// limitador de cada saída: quanto o som está sendo segurado
    segura: [f32; 4],
    fade: f32,
    fade_passo: f32,
    pad: [Option<(Arc<Vec<f32>>, usize, f32, bool)>; 3],
    kit: Option<Arc<Kit>>,
    batidas: [Option<Batida>; BATIDAS],
    ganho_pads: f32,
    /// registro para os testes: (voz, instante)
    #[cfg(test)]
    pub diario: Vec<(usize, i64)>,
}

fn f(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Relaxed))
}

/// O ponto mais alto, de quatro em quatro quadros para o processador fazer junto.
#[inline]
fn pico(d: &[[f32; 2]]) -> f32 {
    let mut m = [0f32; 8];
    let mut q = d.chunks_exact(4);
    for x in &mut q {
        for (m, v) in m.iter_mut().zip(x.as_flattened()) {
            let v = v.abs();
            *m = if v > *m { v } else { *m };
        }
    }
    m.iter().chain(q.remainder().as_flattened()).fold(0f32, |a, v| a.max(v.abs()))
}

/// Leva o som para um lado. No extremo, os dois lados da gravação saem juntos ali.
#[inline]
fn vai_para(a: f32, b: f32, l: f32) -> (f32, f32) {
    if l > 0.0 {
        (a * (1.0 - l), b * (1.0 - l * 0.5) + a * l * 0.5)
    } else {
        (a * (1.0 + l * 0.5) - b * l * 0.5, b * (1.0 + l))
    }
}

impl Motor {
    pub fn novo(
        painel: Arc<Painel>,
        vozes: Arc<Vec<Vec<f32>>>,
        numeros: [usize; 6],
        cmds: rtrb::Consumer<Cmd>,
        lixo: rtrb::Producer<Lixo>,
    ) -> Self {
        Motor {
            painel,
            vozes,
            numeros,
            cmds,
            lixo,
            m: None,
            t: 0,
            tocando: false,
            pos0: 0,
            k: 0,
            seg_t: 0,
            seg_q: 0,
            cabecas: [None; 4],
            troca: None,
            fila: None,
            no_fim: false,
            corrigiu: false,
            falas: [None; 24],
            guia_ate: i64::MIN,
            abafa: (i64::MAX, 0),
            contagem: None,
            clicks: gera_clicks(),
            ganhos: [0.0; MAX_CANAIS],
            lados: [0.0; MAX_CANAIS],
            ganho_mestre: 0.0,
            segura: [1.0; 4],
            fade: 1.0,
            fade_passo: 0.0,
            pad: [None, None, None],
            kit: None,
            batidas: std::array::from_fn(|_| None),
            ganho_pads: 1.0,
            #[cfg(test)]
            diario: Vec::new(),
        }
    }

    fn solta_cabeca(&mut self, c: Cabeca) {
        let i = self.cabecas.iter().position(|x| x.is_none()).unwrap_or(0);
        self.cabecas[i] = Some(c);
    }

    fn fala(&mut self, voz: usize, t: i64, solta: bool) {
        #[cfg(test)]
        self.diario.push((voz, t));
        let i = self.falas.iter().position(|x| x.is_none()).unwrap_or(0);
        self.falas[i] = Some(Fala { voz, t: (t - 720).max(self.t), corta: i64::MAX, solta });
    }

    fn cala(&mut self) {
        let t = self.t;
        self.abafa = if self.abafa.0 < t { (self.abafa.0, self.abafa.1.min(t)) } else { (i64::MAX, 0) };
        for f in self.falas.iter_mut() {
            if let Some(x) = f {
                if !x.solta {
                    if x.t > t {
                        *f = None;
                    } else {
                        x.corta = x.corta.min(t);
                    }
                }
            }
        }
    }

    fn posicao(&self) -> i64 {
        let Some(m) = &self.m else { return 0 };
        if !self.tocando {
            return self.pos0;
        }
        let Some(i) = m.itens.get(self.k) else { return 0 };
        m.inicio_de(self.k) + (self.seg_q + (self.t - self.seg_t).max(0) - i.ini).max(0)
    }

    fn toca(&mut self) {
        let Some(m) = self.m.clone() else { return };
        if self.tocando || m.itens.is_empty() {
            return;
        }
        let (k, q) = m.acha(self.pos0);
        let mut t = self.t + 480;
        let comps = self.painel.contar.load(Relaxed).min(2) as i64;
        self.contagem = None;
        if comps > 0 && self.pos0 == 0 && m.batida > 0.0 {
            // a contagem encosta no primeiro tempo 1, mesmo se a música tem silêncio antes
            let (n, cada) = m.conta();
            let (total, batida) = (n * comps, m.batida * cada as f64);
            let antes = (m.inicio.round() as i64 - q).max(0);
            let alvo = t + ((total as f64 * batida) as i64).max(antes);
            t = alvo - antes;
            self.contagem = Some((alvo, total * cada));
            // guia marcada logo no começo fala no lugar do "um, dois"
            let guia = if self.painel.guias.load(Relaxed) && n > 2 { m.guia_em(m.inicio.round() as i64) } else { None };
            for i in 0..total {
                let quando = alvo - ((total - i) as f64 * batida).round() as i64;
                let (volta, tempo) = (i / n, i % n);
                let ultima = volta == comps - 1;
                if ultima && guia.is_some() && tempo < n - 2 {
                    continue;
                }
                // em 4/4, o primeiro dos dois compassos é "um ... dois"
                let voz = if !ultima && n == 4 {
                    if tempo % 2 == 1 {
                        continue;
                    }
                    tempo / 2
                } else {
                    tempo
                };
                // a guia da faixa já conta
                if !m.tem_guia {
                    self.fala(self.numeros[voz as usize], quando, false);
                }
            }
            if let Some(v) = guia {
                self.fala(v, alvo - m.antes(None, guia, true).1, false);
            }
        }
        self.k = k;
        self.seg_t = t;
        self.seg_q = q;
        self.guia_ate = i64::MIN;
        self.cabecas = [None; 4];
        let entra = if q > 0 { EMENDA } else { 0 };
        self.solta_cabeca(Cabeca { t0: t, q0: q, entra, sai: i64::MAX, some: EMENDA, corta: i64::MAX });
        self.troca = None;
        self.fila = None;
        self.tocando = true;
    }

    fn para(&mut self) {
        let t = self.t;
        for c in self.cabecas.iter_mut() {
            match c {
                Some(x) if x.t0 > t => *c = None,
                Some(x) => x.corta = x.corta.min(t),
                None => {}
            }
        }
        self.cala();
        self.contagem = None;
        self.tocando = false;
        self.troca = None;
        self.fila = None;
    }

    fn pula(&mut self, k: usize, no_fim: bool) {
        let Some(m) = self.m.clone() else { return };
        if k >= m.itens.len() {
            return;
        }
        if !self.tocando {
            self.pos0 = m.inicio_de(k);
            return;
        }
        if !no_fim && self.fila == Some(k) && !self.no_fim {
            return;
        }
        // tocar de novo na parte que está esperando desiste dela
        self.fila = if no_fim && self.fila == Some(k) { None } else { Some(k) };
        self.no_fim = no_fim;
        if let Some(p) = self.troca {
            if ((p.t - self.t) as f64) < (m.batida * 0.6).max(EMENDA as f64 * 2.0) || self.t + EMENDA >= p.de {
                return; // tarde demais: vale para o próximo compasso
            }
            self.desfaz();
            self.corrigiu = true;
        }
    }

    /// Desiste da troca combinada e segue na parte atual.
    fn desfaz(&mut self) {
        let t = self.t;
        for c in self.cabecas.iter_mut() {
            match c {
                Some(x) if x.t0 > t => *c = None,
                Some(x) if x.sai > t => x.sai = i64::MAX,
                _ => {}
            }
        }
        self.cala();
        self.troca = None;
    }

    /// O app fala o nome da parte? `pedido` = alguém tocou nela; `contigua` = é a que viria de qualquer jeito.
    fn diz_nome(&self, m: &Musica, pedido: bool, contigua: bool) -> bool {
        if m.guia_app {
            return true;
        }
        let salto = !contigua || (pedido && !m.tem_guia);
        match self.painel.fala.load(Relaxed) {
            0 => salto,
            1 => salto || !m.tem_guia,
            _ => false,
        }
    }

    fn vozes_de(&self, m: &Musica, k: usize, diz: bool) -> (Option<usize>, Option<usize>) {
        if m.batida <= 0.0 {
            return (None, None);
        }
        let i = &m.itens[k];
        let nome = if diz { i.voz } else { None };
        let guia = if self.painel.guias.load(Relaxed) { m.guia_em(i.ini) } else { None };
        (nome, guia)
    }

    fn numera(&self, m: &Musica) -> bool {
        self.painel.conta_guia.load(Relaxed) && m.tempos > 2
    }

    /// Fala o que entra no instante `t`. `minimo` é o mais cedo que pode começar.
    fn anuncia(&mut self, m: &Musica, mut nome: Option<usize>, guia: Option<usize>, t: i64, minimo: i64) -> Option<i64> {
        if nome.is_none() && guia.is_none() {
            return None;
        }
        let dur = |v: usize| m.vozes[v].len() as i64;
        let mut numeros = self.numera(m);
        let atrasado = minimo > t - (m.batida * m.tempos as f64) as i64 + 1000;
        let agora = if atrasado { minimo.max(self.t) } else { self.t };
        let cedo = |x: i64| x.max(agora);
        if nome.is_some() && guia.is_some() {
            // sem tempo para as duas, fica a guia, que é a mais específica
            let (a, b) = m.antes(nome, guia, false);
            if cedo(t - a) + dur(nome.unwrap()) > cedo(t - b) + 480 {
                nome = None;
            } else {
                numeros = false;
            }
        }
        let (a, b) = m.antes(nome, guia, numeros);
        let (ta, tb) = (cedo(t - a), cedo(t - b));
        let comeca = if nome.is_some() { ta } else { tb };
        if (t - comeca) as f64 <= m.batida * 0.8 {
            return None;
        }
        // nada do aviso anterior passa por cima deste
        for f in self.falas.iter_mut() {
            if let Some(x) = f {
                if !x.solta {
                    if x.t + 720 >= comeca {
                        *f = None;
                    } else {
                        x.corta = x.corta.min(comeca - 720 - 960);
                    }
                }
            }
        }
        let mut fim = comeca;
        if let Some(v) = nome {
            self.fala(v, ta, false);
            fim = ta + dur(v);
        }
        if let Some(v) = guia {
            self.fala(v, tb, false);
            fim = tb + dur(v);
        }
        if numeros {
            let n = m.tempos.clamp(1, 6);
            for i in n - 2..n {
                let quando = t - ((n - i) as f64 * m.batida).round() as i64;
                if quando >= fim {
                    self.fala(self.numeros[i as usize], quando, false);
                }
            }
        }
        Some(comeca)
    }

    /// Combina a troca de parte para o instante `t`, com a guia começando em `aviso`.
    fn marca(&mut self, m: &Musica, k: Option<usize>, t: i64, aviso: i64, pedido: bool) {
        let agora_q = self.seg_q + t - self.seg_t;
        let contigua = matches!(k, Some(k) if (m.itens[k].ini - agora_q).abs() <= 2);
        let mut de = t;
        if !contigua {
            // as duas partes se cruzam nas últimas batidas: o tempo 1 da nova já chega inteiro
            let batidas = self.painel.fade_parte.load(Relaxed).min(4) as f64;
            let passagem = if k.is_some() { ((if m.batida > 0.0 { m.batida } else { SR * 0.5 }) * batidas) as i64 } else { 0 };
            let some = passagem.max(EMENDA).min(t - self.t).max(1);
            de = t - some;
            for c in self.cabecas.iter_mut().flatten().filter(|c| c.sai > de) {
                (c.sai, c.some) = (de, some);
            }
            if let Some(k) = k {
                let antes = some.min(m.itens[k].ini).max(0);
                self.solta_cabeca(Cabeca { t0: t - antes, q0: m.itens[k].ini - antes, entra: antes, sai: i64::MAX, some: EMENDA, corta: i64::MAX });
            }
        }
        if let Some(k) = k {
            let (nome, guia) = self.vozes_de(m, k, self.diz_nome(m, pedido, contigua));
            let comeca = self.anuncia(m, nome, guia, t, aviso);
            // no salto, a guia da faixa ainda fala da parte antiga: fica quieta até a troca
            if let (Some(c), false) = (comeca, contigua) {
                self.abafa = (c, t);
            }
        }
        self.troca = Some(Troca { t, k, contigua, de });
    }

    fn planeja(&mut self) {
        if !self.tocando {
            return;
        }
        let Some(m) = self.m.clone() else { return };
        if let Some(p) = self.troca {
            if self.t >= p.t {
                self.troca = None;
                match p.k {
                    None => {
                        self.tocando = false;
                        self.pos0 = 0;
                    }
                    Some(k) => {
                        self.k = k;
                        self.seg_q = if p.contigua { self.seg_q + p.t - self.seg_t } else { m.itens[k].ini };
                        self.seg_t = p.t;
                        self.guia_ate = i64::MIN;
                        if self.fila == Some(k) {
                            self.fila = None;
                        }
                    }
                }
            }
            if self.troca.is_some() || !self.tocando {
                return;
            }
        }
        let q = self.seg_q + self.t - self.seg_t;
        let (seg_t, seg_q) = (self.seg_t, self.seg_q);
        let para_t = |q2: i64| seg_t + q2 - seg_q;
        let fim = m.itens[self.k].fim;
        let com_grade = m.batida > 0.0;
        let comp = if com_grade { (m.batida * m.tempos as f64).round() as i64 } else { (SR * 1.0) as i64 };
        // aviso quando já passou da hora ideal: começa na próxima batida
        let ja = |q: i64| if com_grade { m.grade(q + 1000, 1.0) } else { q };
        let folga = 2400;

        let fim_da_parte = self.no_fim;
        // guia marcada no meio da parte
        if com_grade && self.painel.guias.load(Relaxed) && (self.fila.is_none() || fim_da_parte) {
            let ini = m.itens[self.k].ini;
            let perto = q.max(self.guia_ate) + (comp as f64 * 0.7) as i64;
            let g = m.guias.iter().find(|g| g.0 > perto.max(self.guia_ate + 1000) && g.0 >= ini + 1000 && g.0 < fim - 1000).copied();
            if let Some((alvo, v)) = g {
                let (_, antes) = m.antes(None, Some(v), self.numera(&m));
                if alvo - antes - q < folga {
                    self.guia_ate = alvo;
                    self.anuncia(&m, None, Some(v), para_t(alvo), self.t);
                }
            }
        }
        // fala comprida começa um pouco antes do compasso
        let adianta = |s: &Self, k: usize, alvo: i64, pedido: bool| {
            let (a, b) = s.vozes_de(&m, k, s.diz_nome(&m, pedido, (m.itens[k].ini - alvo).abs() <= 2));
            (m.antes(a, b, s.numera(&m)).0 - comp).max(0)
        };

        if let Some(k) = self.fila {
            // já: a próxima linha de compasso que ainda dá tempo de passar; a voz avisa no que sobrar
            let (mut aviso, mut alvo) = if com_grade { (ja(q), m.grade(q + (m.batida * 1.2) as i64, m.tempos as f64)) } else { (q, q + comp) };
            if alvo >= fim - 480 || fim_da_parte {
                alvo = fim;
                aviso = fim - comp;
                if aviso < q + 1000 {
                    aviso = ja(q);
                }
            }
            if !fim_da_parte || aviso - q < folga + adianta(self, k, alvo, true) {
                self.corrigiu = false;
                self.marca(&m, Some(k), para_t(alvo), para_t(aviso.min(alvo)), true);
            }
            return;
        }
        let n = if self.painel.repetir.load(Relaxed) { self.k } else { self.k + 1 };
        let n = if n < m.itens.len() { Some(n) } else { None };
        if fim - comp - q < folga + n.map_or(0, |k| adianta(self, k, fim, false)) {
            let mut aviso = fim - comp;
            if aviso < q + 1000 && self.corrigiu {
                aviso = ja(q);
            }
            self.corrigiu = false;
            self.marca(&m, n, para_t(fim), para_t(aviso.min(fim)), false);
        }
    }

    fn comandos(&mut self) {
        while let Ok(c) = self.cmds.pop() {
            match c {
                Cmd::Carrega(m, manter) => {
                    let pos = self.posicao();
                    self.guia_ate = i64::MIN;
                    if !manter {
                        self.para();
                        self.pos0 = 0;
                        self.cabecas = [None; 4];
                    } else if !self.tocando {
                        self.pos0 = pos.min(m.duracao() - 1).max(0);
                    } else {
                        // partes mudaram com a música tocando: continua no mesmo ponto do arquivo
                        let (mut q, mut t0) = (self.seg_q + self.t - self.seg_t, self.t);
                        match self.troca {
                            // já está passando para a outra parte: termina a passagem e segue nela
                            Some(Troca { t, k: Some(k), contigua: false, de }) if self.t + EMENDA >= de => {
                                if let Some(i) = self.m.as_ref().and_then(|v| v.itens.get(k)) {
                                    (q, t0) = (i.ini, t);
                                    self.troca = None;
                                }
                            }
                            Some(p) if p.t - self.t > EMENDA * 2 => self.desfaz(),
                            _ => {}
                        }
                        if self.troca.is_none() {
                            if let Some(k) = m.itens.iter().position(|i| q >= i.ini && q < i.fim) {
                                self.k = k;
                                self.seg_q = q;
                                self.seg_t = t0;
                            } else {
                                self.para();
                                self.pos0 = 0;
                            }
                        } else {
                            self.para();
                            self.pos0 = pos.min(m.duracao() - 1).max(0);
                        }
                        self.fila = None;
                    }
                    if let Some(v) = self.m.replace(m) {
                        let _ = self.lixo.push(Lixo::Musica(v));
                    }
                }
                Cmd::Solta => {
                    self.para();
                    self.pos0 = 0;
                    self.cabecas = [None; 4];
                    self.fila = None;
                    if let Some(v) = self.m.take() {
                        let _ = self.lixo.push(Lixo::Musica(v));
                    }
                }
                Cmd::Toca => {
                    if self.fade_passo < 0.0 || self.fade < 1.0 {
                        self.fade = 1.0;
                        self.fade_passo = 0.0;
                    }
                    self.toca()
                }
                Cmd::Pausa => {
                    let p = self.posicao();
                    self.para();
                    self.pos0 = p;
                }
                Cmd::Para => {
                    self.para();
                    self.pos0 = 0;
                }
                Cmd::Pula(k, no_fim) => self.pula(k, no_fim),
                Cmd::Vai(p) => {
                    let tocava = self.tocando;
                    self.para();
                    self.pos0 = p.clamp(0, self.m.as_ref().map_or(0, |m| (m.duracao() - 1).max(0)));
                    if tocava {
                        self.toca();
                    }
                }
                Cmd::Fade => {
                    if self.fade_passo < 0.0 {
                        self.fade_passo = 1.0 / (1.0 * SR as f32); // desistiu: volta em 1 s
                    } else if self.tocando {
                        self.fade_passo = -1.0 / (self.painel.fade_s.load(Relaxed).clamp(1, 20) as f32 * SR as f32);
                    } else {
                        self.fade = 0.0;
                        self.fade_passo = 1.0 / (3.0 * SR as f32);
                        self.toca();
                    }
                }
                Cmd::Aviso(v) => {
                    if v < self.vozes.len() {
                        self.fala(v, self.t, true)
                    }
                }
                Cmd::Vozes(v) => {
                    self.falas = [None; 24]; // as posições mudam de dono
                    let _ = self.lixo.push(Lixo::Vozes(std::mem::replace(&mut self.vozes, v)));
                }
                Cmd::Kit(k) => {
                    // o que continua no mesmo pad segue tocando; o resto não teria mais como parar
                    for b in self.batidas.iter_mut().flatten() {
                        b.some |= !k.sons.get(b.pad).and_then(|s| s.as_ref()).is_some_and(|s| Arc::ptr_eq(s, &b.som));
                    }
                    if let Some(k) = self.kit.replace(k) {
                        let _ = self.lixo.push(Lixo::Kit(k));
                    }
                }
                Cmd::Bate(n, dedo) => self.bate(n, dedo),
                Cmd::Cala => self.cala_pads(|_| true),
                Cmd::Pad(p) => {
                    for x in self.pad.iter_mut().flatten() {
                        x.3 = false;
                    }
                    if let Some(p) = p {
                        let i = self.pad.iter().position(|x| x.is_none()).unwrap_or(0);
                        if let Some(v) = self.pad[i].replace((p, 0, 0.0, true)) {
                            let _ = self.lixo.push(Lixo::Pad(v.0));
                        }
                    }
                }
            }
        }
    }

    fn cala_pads(&mut self, quais: impl Fn(usize) -> bool) {
        for b in self.batidas.iter_mut().flatten().filter(|b| quais(b.pad)) {
            b.some = true;
        }
    }
    fn bate(&mut self, n: usize, dedo: bool) {
        let Some(k) = self.kit.as_ref() else { return };
        let Some(som) = k.sons.get(n).and_then(|s| s.clone()) else { return };
        let liga = k.jeitos[n].liga.load(Relaxed);
        let modo = liga & 255;
        if !dedo {
            if modo == 2 {
                self.cala_pads(|p| p == n);
            }
            return;
        }
        let tocava = self.batidas.iter().flatten().any(|b| b.pad == n && !b.some);
        let grupo = n / crate::drumpad::PADS;
        let corta = liga >> 8 & 255 != 0;
        // o mesmo pad recomeça do início
        self.cala_pads(|p| p == n || corta && p / crate::drumpad::PADS == grupo);
        if modo == 1 && tocava {
            return;
        }
        // sem lugar, sai a que tocou há mais tempo
        let i = self.batidas.iter().position(|b| b.is_none()).unwrap_or_else(|| (0..BATIDAS).max_by_key(|i| self.batidas[*i].as_ref().map_or(0, |b| b.pos)).unwrap_or(0));
        if let Some(b) = self.batidas[i].replace(Batida { pad: n, som, pos: 0, env: 1.0, some: false }) {
            let _ = self.lixo.push(Lixo::Som(b.som));
        }
    }
    /// Soma o drum pad. Não passa pelo fade da música.
    fn toca_pads(&mut self, n: usize, banda: &mut [[f32; 2]; BLOCO], fones: &mut [[f32; 2]; BLOCO]) {
        let g1 = self.ganho_pads + (f(&self.painel.vol_pads) - self.ganho_pads) * 0.25;
        let g0 = std::mem::replace(&mut self.ganho_pads, g1);
        let separado = self.painel.saida.load(Relaxed) == 1;
        let mut bits = [0u32; 3];
        if let Some(k) = self.kit.as_ref() {
            for x in self.batidas.iter_mut() {
                let Some(b) = x else { continue };
                let j = &k.jeitos[b.pad];
                let (vol, liga) = (f(&j.vol), j.liga.load(Relaxed));
                let lado = if separado { 0.0 } else { f(&j.lado) };
                let (total, repete) = (b.som.quadros(), liga & 255 == 1);
                let bus = if liga >> 16 & 255 != 0 { &mut *fones } else { &mut *banda };
                let mut acabou = false;
                for (i, o) in bus[..n].iter_mut().enumerate() {
                    if b.pos >= total {
                        if !repete {
                            acabou = true;
                            break;
                        }
                        b.pos = 0;
                    }
                    if b.some {
                        b.env -= SOME;
                        if b.env <= 0.0 {
                            acabou = true;
                            break;
                        }
                    }
                    let c = b.som.canais;
                    let (e, d) = (b.som.d[b.pos * c] as f32, b.som.d[b.pos * c + c - 1] as f32);
                    let g = vol * b.env * (g0 + (g1 - g0) * i as f32 / n as f32) / 32767.0;
                    let (e, d) = vai_para(e * g, d * g, lado);
                    *o = [o[0] + e, o[1] + d];
                    b.pos += 1;
                }
                if acabou {
                    if let Some(b) = x.take() {
                        // só vai para o lixo se for o último dono: o kit já foi trocado
                        if Arc::strong_count(&b.som) == 1 {
                            let _ = self.lixo.push(Lixo::Som(b.som));
                        }
                    }
                } else if repete && !b.some {
                    bits[b.pad / 32] |= 1 << (b.pad % 32);
                }
            }
        }
        for (a, v) in self.painel.batendo.iter().zip(bits) {
            a.store(v, Relaxed);
        }
    }

    /// Preenche `saida` (entrelaçada, `ch` canais).
    pub fn preenche(&mut self, saida: &mut [f32], ch: usize) {
        let ini = std::time::Instant::now();
        saida.fill(0.0);
        self.comandos();
        for bloco in saida.chunks_mut(BLOCO * ch) {
            self.planeja();
            self.bloco(bloco, ch);
        }
        let p = &self.painel;
        p.tocando.store(self.tocando, Relaxed);
        p.pos.store(self.posicao(), Relaxed);
        p.sumindo.store(self.fade_passo < 0.0, Relaxed);
        p.leitura.store(self.seg_q + (self.t - self.seg_t).max(0), Relaxed);
        p.contando.store((self.seg_t - self.t).max(0), Relaxed);
        p.fila.store(self.fila.map_or(-1, |k| k as i64), Relaxed);
        let at = if self.tocando { self.k } else { self.m.as_ref().map_or(0, |m| m.acha(self.pos0).0) };
        p.atual.store(at as i64, Relaxed);
        p.blocos.fetch_add(1, Relaxed);
        p.pior_us.fetch_max(ini.elapsed().as_micros() as u64, Relaxed);
    }

    fn bloco(&mut self, out: &mut [f32], ch: usize) {
        let n = out.len() / ch;
        let p = self.painel.clone();
        let mut banda = [[0f32; 2]; BLOCO];
        let mut fones = [[0f32; 2]; BLOCO];
        // ganho de cada canal anda em linha reta dentro do bloco, sem estalo
        let alvo = |c: usize| {
            let v = if p.calado[c].load(Relaxed) { 0.0 } else { f(&p.vol[c]) };
            v * v * 1.5625 * f(&p.ganho[c]) // 80% do bloco = volume original
        };
        let mut picos = [0f32; MAX_CANAIS];
        // com click e banda separados por lado, o ajuste de cada faixa não vale
        let separado = p.saida.load(Relaxed) == 1;
        for (l, a) in self.lados.iter_mut().zip(&p.lado) {
            *l += (if separado { 0.0 } else { f(a) } - *l) * 0.25;
        }
        let lados = self.lados;

        if let Some(m) = self.m.clone() {
            // a entrada e a saída de cada leitura são as mesmas para todas as faixas: conta uma vez só
            let leituras = self.cabecas.map(|c| c.and_then(|c| Some((c.q(self.t), c.ganhos(self.t, n, false)?, c.ganhos(self.t, n, true)?))));
            let mut som = [[0f32; 2]; BLOCO];
            for (c, fx) in m.faixas.iter().enumerate().take(GUIA) {
                let (g0, g1) = (self.ganhos[c], self.ganhos[c] + (alvo(c) - self.ganhos[c]) * 0.25);
                self.ganhos[c] = g1;
                if g0 < 1e-5 && g1 < 1e-5 {
                    continue;
                }
                let abafa = if fx.guia { self.abafa } else { (i64::MAX, 0) };
                let bus = if fx.fones { &mut fones } else { &mut banda };
                for (q, cheio, seco) in leituras.iter().flatten() {
                    let mut g = if fx.fones || fx.guia { *seco } else { *cheio };
                    for (i, g) in g[..n].iter_mut().enumerate() {
                        *g *= g0 + (g1 - g0) * i as f32 / n as f32;
                    }
                    if self.t + n as i64 > abafa.0 {
                        for (i, g) in g[..n].iter_mut().enumerate() {
                            let t = self.t + i as i64;
                            if t > abafa.0 {
                                *g *= if t < abafa.1 { (1.0 - (t - abafa.0) as f32 / 960.0).max(0.0) } else { ((t - abafa.1) as f32 / 480.0).min(1.0) };
                            }
                        }
                    }
                    fx.ler_bloco(*q, n, &mut som);
                    for (x, g) in som[..n].iter_mut().zip(&g) {
                        *x = [x[0] * g, x[1] * g];
                    }
                    picos[c] = picos[c].max(pico(&som[..n]));
                    // no meio, `vai_para` não muda nada
                    if lados[c] == 0.0 {
                        for (b, x) in bus[..n].iter_mut().zip(&som) {
                            *b = [b[0] + x[0], b[1] + x[1]];
                        }
                    } else {
                        for (b, x) in bus[..n].iter_mut().zip(&som) {
                            let (x, y) = vai_para(x[0], x[1], lados[c]);
                            *b = [b[0] + x, b[1] + y];
                        }
                    }
                }
            }
        }
        // click do app: segue a leitura, então salta junto com a música
        let (g0, g1) = (self.ganhos[CLICK], self.ganhos[CLICK] + (alvo(CLICK) - self.ganhos[CLICK]) * 0.25);
        self.ganhos[CLICK] = g1;
        if let Some(m) = self.m.as_ref().filter(|m| m.batida > 0.0) {
            let sub = p.click_sub.load(Relaxed).clamp(1, 4) as i64;
            let sons = &self.clicks[(p.click_som.load(Relaxed) as usize).min(self.clicks.len() - 1)];
            let forte = p.click_forte.load(Relaxed);
            let por_compasso = ((m.tempos as f64 / m.passo).round() as i64).max(1);
            let toque = |q: f64, inicio: f64| {
                let passo = m.batida * m.passo / sub as f64;
                let k = ((q - inicio) / passo + 1e-6).floor();
                let i = (q - (inicio + k * passo).round()).max(0.0) as usize;
                let k = (k as i64).rem_euclid(por_compasso * sub);
                let tipo = if k == 0 && forte { 0 } else if k % sub == 0 { 1 } else { 2 };
                sons[tipo].get(i).copied().unwrap_or(0.0)
            };
            let (junto, conta) = (p.click.load(Relaxed), p.click_conta.load(Relaxed));
            for i in 0..n {
                let t = self.t + i as i64;
                let mut x = 0.0;
                match self.contagem {
                    Some((alvo, total)) if t < alvo => {
                        let ini = alvo as f64 - total as f64 * m.batida;
                        if conta && t as f64 >= ini.round() {
                            x = toque(t as f64, ini);
                        }
                    }
                    _ if junto => {
                        for c in self.cabecas.iter().flatten() {
                            let e = c.ganho(t, true);
                            if e > 0.0 {
                                x += e * toque(c.q(t) as f64, m.inicio);
                            }
                        }
                    }
                    _ => {}
                }
                let s = x * (g0 + (g1 - g0) * i as f32 / n as f32);
                let (x, y) = vai_para(s, s, lados[CLICK]);
                fones[i][0] += x;
                fones[i][1] += y;
                picos[CLICK] = picos[CLICK].max(s.abs());
            }
        }
        // guia falada
        let (g0, g1) = (self.ganhos[GUIA], self.ganhos[GUIA] + (alvo(GUIA) - self.ganhos[GUIA]) * 0.25);
        self.ganhos[GUIA] = g1;
        let musica = self.m.clone();
        for fl in self.falas.iter_mut() {
            let Some(x) = fl else { continue };
            let v = match &musica {
                Some(m) if !x.solta => &m.vozes[x.voz],
                _ => &self.vozes[x.voz],
            };
            for i in 0..n {
                let t = self.t + i as i64;
                if t < x.t {
                    continue;
                }
                let Some(s) = v.get((t - x.t) as usize) else { break };
                let corte = if t > x.corta { 1.0 - (t - x.corta) as f32 / 960.0 } else { 1.0 };
                if corte <= 0.0 {
                    break;
                }
                let s = s * corte * (g0 + (g1 - g0) * i as f32 / n as f32);
                let (x, y) = vai_para(s, s, lados[GUIA]);
                fones[i][0] += x;
                fones[i][1] += y;
                picos[GUIA] = picos[GUIA].max(s.abs());
            }
            let t = self.t + n as i64;
            if t - x.t >= v.len() as i64 || t > x.corta.saturating_add(960) {
                *fl = None;
            }
        }
        // fade geral vale para a música e a guia; o pad continua, para cobrir a transição
        for i in 0..n {
            if self.fade_passo != 0.0 {
                self.fade += self.fade_passo;
                if self.fade >= 1.0 {
                    self.fade = 1.0;
                    self.fade_passo = 0.0;
                } else if self.fade <= 0.0 {
                    self.fade = 0.0;
                }
            }
            for b in [&mut banda[i], &mut fones[i]] {
                b[0] *= self.fade;
                b[1] *= self.fade;
            }
        }
        // pad
        let (g0, g1) = (self.ganhos[PAD], self.ganhos[PAD] + (alvo(PAD) - self.ganhos[PAD]) * 0.25);
        self.ganhos[PAD] = g1;
        for s in self.pad.iter_mut() {
            let Some((buf, pos, env, vivo)) = s else { continue };
            for (i, b) in banda.iter_mut().enumerate().take(n) {
                *env = if *vivo { (*env + 1.0 / 96000.0).min(1.0) } else { (*env - 1.0 / 144000.0).max(0.0) };
                let g = *env * *env * (g0 + (g1 - g0) * i as f32 / n as f32);
                let (x, y) = (buf[*pos] * g, buf[*pos + 1] * g);
                *pos = (*pos + 2) % buf.len();
                b[0] += x;
                b[1] += y;
                picos[PAD] = picos[PAD].max(x.abs());
            }
            if !*vivo && *env <= 0.0 {
                if let Some(v) = s.take() {
                    let _ = self.lixo.push(Lixo::Pad(v.0));
                }
            }
        }
        self.toca_pads(n, &mut banda, &mut fones);
        // saída
        let gm = f(&p.mestre);
        // 80% = volume original, como nas faixas; acima disso o limitador segura os picos
        let gm1 = self.ganho_mestre + (gm * gm * 1.5625 - self.ganho_mestre) * 0.25;
        let gm0 = std::mem::replace(&mut self.ganho_mestre, gm1);
        let modo = p.saida.load(Relaxed);
        let mudo = p.mudo.load(Relaxed);
        let mut pm = 0f32;
        let mut sons = [[0f32; 4]; BLOCO];
        let mut topo = [0f32; 4];
        for (i, s) in sons.iter_mut().enumerate().take(n) {
            let g = gm0 + (gm1 - gm0) * i as f32 / n as f32;
            let (b, h) = (banda[i], fones[i]);
            match modo {
                1 if ch >= 2 => {
                    s[0] = (h[0] + h[1]) * 0.5;
                    s[1] = (b[0] + b[1]) * 0.5;
                }
                2 if ch >= 4 => *s = [b[0], b[1], h[0], h[1]],
                _ => {
                    s[0] = b[0] + h[0];
                    s[1] = b[1] + h[1];
                }
            }
            for (x, t) in s.iter_mut().zip(&mut topo) {
                *x *= g;
                *t = t.max(x.abs());
            }
        }
        // o que sai junto é segurado junto; o click separado não abaixa a banda
        if !(modo == 1 && ch >= 2) {
            for (a, b) in [(0, 1), (2, 3)] {
                topo[a] = topo[a].max(topo[b]);
                topo[b] = topo[a];
            }
        }
        let mut lados = [0f32; 2];
        let antes = self.segura;
        for (g, t) in self.segura.iter_mut().zip(topo) {
            let alvo = if t > TETO { TETO / t } else { 1.0 };
            *g = if alvo < *g { alvo } else { *g + (alvo - *g) * 0.02 };
        }
        for (i, q) in out.chunks_exact_mut(ch).enumerate() {
            let mut s = sons[i];
            for (c, x) in s.iter_mut().enumerate() {
                *x = suave(*x * (antes[c] + (self.segura[c] - antes[c]) * (i as f32 / 16.0).min(1.0)));
                pm = pm.max(x.abs());
                if c < 2 {
                    lados[c] = lados[c].max(x.abs());
                }
            }
            if !mudo {
                if ch == 1 {
                    q[0] = (s[0] + s[1]) * 0.5;
                } else {
                    let k = ch.min(4);
                    q[..k].copy_from_slice(&s[..k]);
                }
            }
        }
        for (c, v) in picos.iter().enumerate() {
            if *v > 0.0 {
                p.pico[c].fetch_max(v.to_bits(), Relaxed); // bits de f32 positivo crescem junto com o valor
            }
        }
        p.pico_mestre.fetch_max(pm.to_bits(), Relaxed);
        for (a, v) in p.pico_lados.iter().zip(lados) {
            a.fetch_max(v.to_bits(), Relaxed);
        }
        self.t += n as i64;
        for c in self.cabecas.iter_mut() {
            if matches!(c, Some(x) if self.t >= x.acaba()) {
                *c = None;
            }
        }
        if self.fade_passo < 0.0 && self.fade <= 0.0 {
            let pos = self.posicao();
            self.para();
            self.cabecas = [None; 4];
            self.pos0 = pos;
            self.fade = 1.0;
            self.fade_passo = 0.0;
        }
    }
}

/// Sons do click: para cada timbre, [tempo 1, outros tempos, meio do tempo].
fn gera_clicks() -> Vec<[Vec<f32>; 3]> {
    // (frequências, queda em ms, força)
    let som = |fr: &[(f64, f64)], queda: f64, forca: f64| -> Vec<f32> {
        (0..2400)
            .map(|i| {
                let t = i as f64 / SR;
                let s: f64 = fr.iter().map(|(f, a)| a * (std::f64::consts::TAU * f * t).sin()).sum();
                (s * forca * (-t * 1000.0 / queda).exp() * (i as f64 / 24.0).min(1.0) * ((2400 - i) as f64 / 240.0).min(1.0)) as f32
            })
            .collect()
    };
    let tres = |a: &[(f64, f64)], b: &[(f64, f64)], q: f64| [som(a, q, 0.75), som(b, q, 0.6), som(b, q * 0.7, 0.25)];
    vec![
        tres(&[(1600.0, 1.0)], &[(1067.0, 1.0)], 12.0),
        tres(&[(1250.0, 0.7), (2730.0, 0.4)], &[(930.0, 0.7), (2040.0, 0.4)], 6.0),
        tres(&[(3200.0, 0.8), (6400.0, 0.2)], &[(2400.0, 0.8), (4800.0, 0.2)], 5.0),
        tres(&[(845.0, 0.6), (1268.0, 0.5)], &[(562.0, 0.6), (845.0, 0.5)], 20.0),
    ]
}

/// Segura o que passaria do limite sem distorcer o som normal.
#[inline]
fn suave(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.85 {
        x
    } else {
        x.signum() * (0.85 + 0.15 * ((a - 0.85) / 0.15).tanh())
    }
}

/// Pad sintetizado em volta perfeita de 10 s (todas as frequências são múltiplas de 0,1 Hz).
pub fn gera_pad(nota: u32) -> Vec<f32> {
    let n = (SR * 10.0) as usize;
    let mut o = vec![0f32; n * 2];
    for (semi, forca) in [(0, 1.0), (7, 0.6), (12, 0.7), (19, 0.35), (24, 0.3)] {
        let base = 65.406 * 2f64.powf((nota as f64 + semi as f64) / 12.0);
        for h in 1..=5u32 {
            for lado in 0..2 {
                for d in [-0.2, 0.1] {
                    let desvio = if lado == 0 { d } else { -d };
                    let fr = ((base * h as f64 + desvio) * 10.0).round() / 10.0;
                    let a = 0.045 * forca / (h as f64).powf(1.6);
                    let w = std::f64::consts::TAU * fr / SR;
                    let fase = (h * 7 + semi as u32 * 3 + lado as u32) as f64;
                    // oscilador recursivo: rápido e estável em 10 s
                    let (mut s, mut c) = fase.sin_cos();
                    let (ws, wc) = w.sin_cos();
                    for q in 0..n {
                        o[q * 2 + lado] += (s * a) as f32;
                        let s2 = s * wc + c * ws;
                        c = c * wc - s * ws;
                        s = s2;
                    }
                }
            }
        }
    }
    o
}

#[cfg(test)]
#[path = "motor_teste.rs"]
mod teste;
