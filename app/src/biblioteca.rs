//! Músicas no disco: importar uma pasta de faixas, descobrir o andamento pelo click e salvar.

use crate::cifra::{Cifra, Outra};
use crate::fonte::{longe, Origem, Som};
use crate::motor::{Faixa, Item, Musica, SR};
use rubato::Resampler;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use symphonia::core::{audio::SampleBuffer, codecs::DecoderOptions, errors::Error as SErro, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint};

pub type R<T> = Result<T, String>;
fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

/// Faixa movida ou cortada, em amostras da gravação original. O áudio nunca é alterado.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
pub struct Corte {
    /// onde o começo do arquivo cai na música
    pub desl: i64,
    /// trecho do arquivo que toca
    pub de: i64,
    pub ate: i64,
}
/// menor pedaço de faixa que pode sobrar: 0,1 s
const MINIMO: i64 = 4800;

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct FaixaInfo {
    pub nome: String,
    pub arq: String,
    pub canais: usize,
    pub quadros: i64,
    pub fones: bool,
    pub vol: f32,
    /// ganho por cima do volume, de 0 a 10 dB
    #[serde(default)]
    pub ganho: f32,
    pub mudo: bool,
    /// não acompanha a mudança de tom; sem valor, decide pelo nome (bateria, click, guia)
    #[serde(default)]
    pub fixa: Option<bool>,
    /// -1 = só na esquerda, 0 = meio, 1 = só na direita
    #[serde(default)]
    pub lado: f32,
    /// voz guia que veio na multitrack; sem valor = ficha de antes da 0.6
    #[serde(default)]
    pub guia: Option<bool>,
    /// sem valor = inteira, no lugar em que veio
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corte: Option<Corte>,
    /// o arquivo da pessoa, que é o que toca. Sem valor = de antes da 1.3, com o áudio guardado no programa
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origem: Option<Origem>,
}

impl FaixaInfo {
    /// Onde a faixa acaba na música, na velocidade original.
    fn fim(&self) -> i64 {
        self.corte.map_or(self.quadros, |c| c.desl + c.ate)
    }
    /// (deslocamento, começo, fim) na velocidade pedida, para um arquivo de `quadros`.
    pub fn trecho(&self, veloc: f64, quadros: i64) -> (i64, i64, i64) {
        let g = |q: i64| (q as f64 / veloc).round() as i64;
        self.corte.map_or((0, 0, quadros), |c| {
            let ate = if c.ate >= self.quadros { quadros } else { g(c.ate).clamp(0, quadros) };
            (g(c.desl), g(c.de).clamp(0, ate), ate)
        })
    }
    fn corta(&mut self, c: Corte) {
        let q = self.quadros;
        if q <= MINIMO {
            return;
        }
        let de = c.de.clamp(0, q - MINIMO);
        let ate = c.ate.clamp(de + MINIMO, q);
        // o que toca nunca começa antes do zero nem depois de duas horas
        let desl = c.desl.clamp(-de, 7200 * SR as i64);
        self.corte = ((desl, de, ate) != (0, 0, q)).then_some(Corte { desl, de, ate });
    }
    pub fn fica(&self) -> bool {
        self.fixa.unwrap_or_else(|| self.fones || sem_nota(&self.nome))
    }
    /// arquivo que toca com a música nesse tom e nessa velocidade
    fn arq_em(&self, semis: i32, veloc: f64) -> String {
        let s = if self.fica() { 0 } else { semis };
        let base = self.arq.trim_end_matches(".pcm");
        match (s, veloc == 1.0) {
            (0, true) => self.arq.clone(),
            (_, true) => format!("{base}{TOM}{s:+}.pcm"),
            _ => format!("{base}{TOM}{s:+}v{veloc:.5}.pcm"),
        }
    }
}
const TOM: &str = ".tom";

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Parte {
    pub nome: String,
    pub ini: i64,
}

/// Aviso falado: `ini` é onde a coisa entra; a voz fala um compasso antes.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Guia {
    pub voz: String,
    pub ini: i64,
}

/// Marca que tira a letra da tela em vez de trocar o slide.
pub const SEM_LETRA: usize = 9999;
/// Troca de slide da letra: no ponto `ini` da música entra o slide `slide`.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Marca {
    pub ini: i64,
    pub slide: usize,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Slide {
    pub texto: String,
    #[serde(default)]
    pub parte: String,
}
/// Letra no Holyrics ligada a esta música.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
pub struct Letra {
    pub id: String,
    pub titulo: String,
    pub slides: Vec<Slide>,
    #[serde(default)]
    pub marcas: Vec<Marca>,
}

fn quatro() -> i64 {
    4
}
fn um() -> f64 {
    1.0
}
pub fn e_zero(x: &f64) -> bool {
    *x == 0.0
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Ficha {
    #[serde(default)]
    pub id: String,
    pub nome: String,
    pub tom: String,
    /// tom achado pelo som, mas sem certeza: a tela mostra "?"
    #[serde(default)]
    pub tom_incerto: bool,
    /// 0 = ainda não se sabe
    pub bpm: f64,
    pub tempos: i64,
    /// figura do tempo: 4 = semínima, 8 = colcheia (6/8)
    #[serde(default = "quatro")]
    pub den: i64,
    /// semitons acima (ou abaixo) do tom original
    #[serde(default)]
    pub semis: i32,
    /// 1.1 = 10% mais rápida que a gravação; bpm, partes e guias já estão nessa velocidade
    #[serde(default = "um")]
    pub veloc: f64,
    /// arquivo da capa do álbum, dentro da pasta da música
    #[serde(default)]
    pub capa: Option<String>,
    #[serde(default)]
    pub letra: Letra,
    #[serde(default)]
    pub cifra: Cifra,
    /// a que foi trocada por uma da pasta, para poder voltar
    #[serde(default)]
    pub cifra_antes: Option<Cifra>,
    /// a pasta de cifras tem uma parecida: "pendente", "recusada" ou "feita"
    #[serde(default, rename = "cifraSugere")]
    pub cifra_sugere: Option<String>,
    /// de quem é a primeira cifra; vazio = não disseram
    #[serde(default, rename = "cifraNome", skip_serializing_if = "String::is_empty")]
    pub cifra_nome: String,
    /// as outras cifras da mesma música, uma por instrumento
    #[serde(default, rename = "cifrasOutras", skip_serializing_if = "Vec::is_empty")]
    pub outras: Vec<Outra>,
    /// a voz do app fala todas as partes, num volume só dela, mesmo com guia na multitrack
    #[serde(default, rename = "guiaApp")]
    pub guia_app: bool,
    /// o click do app toca no lugar do que veio na multitrack, batendo a cada tantos tempos; 0 = como sempre
    #[serde(default, rename = "clickPasso", skip_serializing_if = "e_zero")]
    pub click_passo: f64,
    /// o projeto muda de andamento no meio: a grade só vale no trecho principal
    #[serde(default)]
    pub varia: bool,
    /// amostra do primeiro tempo 1
    pub inicio: f64,
    pub duracao: i64,
    pub faixas: Vec<FaixaInfo>,
    pub partes: Vec<Parte>,
    #[serde(default)]
    pub guias: Vec<Guia>,
    /// ordem em que as partes tocam; vazia = ordem original
    #[serde(default)]
    pub ordem: Vec<usize>,
    /// desenho da onda, 20 pontos por segundo
    pub picos: Vec<u8>,
}

impl Ficha {
    /// O click do app no lugar do que veio na multitrack; com 0, volta o dela. Quem sai fica mudo, para não baterem os dois.
    pub fn poe_click(&mut self, passo: f64) {
        let liga = passo > 0.0;
        if liga != (self.click_passo > 0.0) {
            self.faixas.iter_mut().filter(|x| e_click(&x.nome)).for_each(|x| x.mudo = liga);
        }
        self.click_passo = passo;
    }
    /// Partes com começo e fim; se a primeira marca não é no zero, existe um "Início" sem voz.
    pub fn blocos(&self) -> Vec<(String, i64, i64)> {
        let mut p = self.partes.clone();
        p.retain(|x| x.ini < self.duracao);
        p.sort_by_key(|x| x.ini);
        if p.first().map_or(true, |x| x.ini > 0) {
            let nome = if p.is_empty() { "Música inteira" } else { "Início" };
            p.insert(0, Parte { nome: nome.into(), ini: 0 });
        }
        (0..p.len()).map(|i| (p[i].nome.clone(), p[i].ini, p.get(i + 1).map_or(self.duracao, |x| x.ini))).collect()
    }
    pub fn ordem_certa(&self) -> Vec<usize> {
        let n = self.blocos().len();
        if self.ordem.is_empty() || self.ordem.iter().any(|&i| i >= n) {
            (0..n).collect()
        } else {
            self.ordem.clone()
        }
    }
    /// Usa o que o projeto do Ableton já sabe: andamento, compasso e partes.
    pub fn aplica(&mut self, p: &crate::projeto::Projeto) {
        let bpm = p.bpm * p.den as f64 / 4.0;
        if !(20.0..=400.0).contains(&bpm) || !(1..=12).contains(&p.num) {
            return;
        }
        (self.bpm, self.tempos, self.den) = (bpm, p.num, p.den);
        self.inicio = p.inicio * SR;
        self.varia = p.varia;
        let (c, comp) = (self.comeco(), self.batida() * self.tempos as f64);
        for (nome, s) in &p.marcas {
            let q = s * SR;
            // encaixa no compasso só o que já está nele; fim que desacelera fica onde está
            let g = c + ((q - c) / comp).round() * comp;
            let q = if (g - q).abs() < 1440.0 { g } else { q }.round() as i64;
            let q = if q < 4800 { 0 } else { q };
            let Some(nome) = crate::projeto::traduz(nome).filter(|_| q < self.duracao - 4800) else { continue };
            if self.partes.last().is_none_or(|x| q - x.ini > 4800) {
                self.partes.push(Parte { nome, ini: q });
            }
        }
    }
    /// Passa a tocar em `bpm`, levando junto tudo o que está marcado.
    pub fn acelera(&mut self, bpm: f64) -> R<()> {
        if self.bpm <= 0.0 {
            return Err("Primeiro diga o andamento da música".into());
        }
        let v = self.veloc * bpm / self.bpm;
        let v = if (v - 1.0).abs() < 1e-4 { 1.0 } else { (v * 1e5).round() / 1e5 };
        if !(0.6..=1.5).contains(&v) {
            return Err("Dá para ir de 40% mais lento até 50% mais rápido".into());
        }
        let antes = self.veloc;
        let r = antes / v;
        let g = |q: &mut i64| *q = (*q as f64 * r).round() as i64;
        self.partes.iter_mut().for_each(|x| g(&mut x.ini));
        self.guias.iter_mut().for_each(|x| g(&mut x.ini));
        self.letra.marcas.iter_mut().for_each(|x| g(&mut x.ini));
        self.cifras_mut().flat_map(|c| &mut c.marcas).for_each(|x| g(&mut x.ini));
        (self.inicio, self.bpm, self.veloc) = (self.inicio * r, bpm, v);
        // música feita do zero pode ser mais comprida que as faixas
        let q = self.faixas.iter().map(|f| f.fim()).max().unwrap_or(0);
        let d = (self.duracao as f64 * antes).round() as i64;
        self.duracao = crate::tom::tamanho(if d > q + 4800 { d } else { q }, v);
        Ok(())
    }
    /// Todas as cifras, com as guardadas para desfazer.
    pub fn cifras_mut(&mut self) -> impl Iterator<Item = &mut Cifra> {
        std::iter::once(&mut self.cifra).chain(self.cifra_antes.as_mut()).chain(self.outras.iter_mut().flat_map(|o| std::iter::once(&mut o.cifra).chain(o.antes.as_mut())))
    }
    pub fn tem_cifra(&self) -> bool {
        !self.cifra.texto.trim().is_empty() || self.outras.iter().any(|o| !o.cifra.texto.trim().is_empty())
    }
    /// Faz `f` com a cifra `qual` no lugar da primeira: quem mexe em cifra não precisa saber que há várias.
    pub fn na_cifra<T>(&mut self, qual: u32, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        if qual == 0 {
            return f(self);
        }
        let i = self.outras.iter().position(|o| o.qual == qual).ok_or("Essa cifra foi apagada em outra tela")?;
        let troca = |s: &mut Self| {
            let o = &mut s.outras[i];
            std::mem::swap(&mut s.cifra, &mut o.cifra);
            std::mem::swap(&mut s.cifra_antes, &mut o.antes);
        };
        // a sugestão da pasta é só da primeira
        let sugere = self.cifra_sugere.clone();
        troca(self);
        let r = f(self);
        troca(self);
        self.cifra_sugere = sugere;
        r
    }
    /// Muda quando qualquer cifra muda: é como as outras telas sabem que precisam buscar de novo.
    pub fn cifras_versao(&self) -> u64 {
        if self.outras.is_empty() && self.cifra_nome.is_empty() {
            return self.cifra.versao;
        }
        let t = self.outras.iter().fold(format!("{}|{}", self.cifra.versao, self.cifra_nome), |t, o| format!("{t}|{}|{}|{}", o.qual, o.cifra.versao, o.nome));
        // cabe inteiro num número do JavaScript, e nunca se confunde com uma versão sozinha
        (t.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3)) >> 12) | 1 << 51
    }
    /// Move e corta faixas. Se era a faixa mais comprida que dava o tamanho da música, ele acompanha.
    pub fn corta(&mut self, v: &[(String, Corte)]) {
        let fim = |f: &Self| f.faixas.iter().map(|x| x.fim()).max().unwrap_or(0);
        let antes = fim(self);
        for (arq, c) in v {
            if let Some(x) = self.faixas.iter_mut().find(|x| x.arq == *arq) {
                x.corta(*c);
            }
        }
        let depois = fim(self);
        let d = (self.duracao as f64 * self.veloc).round() as i64;
        let novo = if (d - antes).abs() <= 4800 { depois } else { d.max(depois) };
        // nada do que já está marcado fica para fora
        let marcas = self.partes.iter().map(|x| x.ini).chain(self.guias.iter().map(|x| x.ini)).chain(self.letra.marcas.iter().map(|x| x.ini)).chain(std::iter::once(&self.cifra).chain(self.outras.iter().map(|o| &o.cifra)).flat_map(|c| &c.marcas).map(|x| x.ini));
        let ultima = marcas.max().map_or(0, |q| (q as f64 * self.veloc) as i64 + SR as i64);
        self.duracao = crate::tom::tamanho(novo.max(ultima.min(d)), self.veloc);
    }
    /// Desenho da onda na velocidade atual.
    pub fn onda(&self) -> Vec<u8> {
        if self.veloc == 1.0 {
            return self.picos.clone();
        }
        (0..self.duracao as usize / 2400 + 1)
            .map(|i| {
                let a = (i as f64 * self.veloc) as usize;
                let b = (((i + 1) as f64 * self.veloc) as usize).max(a + 1);
                self.picos.iter().take(b).skip(a).copied().max().unwrap_or(0)
            })
            .collect()
    }
    pub fn batida(&self) -> f64 {
        if self.bpm > 0.0 { SR * 60.0 / self.bpm } else { 0.0 }
    }
    /// Primeiro tempo 1 da música, sempre dentro do primeiro compasso.
    pub fn comeco(&self) -> f64 {
        let comp = self.batida() * self.tempos.clamp(1, 12) as f64;
        if comp <= 0.0 {
            return 0.0;
        }
        let r = self.inicio.rem_euclid(comp);
        if comp - r < 480.0 { r - comp } else { r }
    }
    /// `vozes` já ajustadas ao andamento desta música.
    pub fn monta(&self, faixas: Arc<Vec<Faixa>>, nomes: &[String], vozes: Arc<Vec<Vec<f32>>>) -> Musica {
        let b = self.blocos();
        let mut guias: Vec<(i64, usize)> = self.guias.iter().filter_map(|g| Some((g.ini, crate::vozes::acha(nomes, &g.voz)?))).collect();
        guias.sort();
        let posta = |(i, x): (usize, &Faixa)| {
            let (desl, de, ate) = self.faixas.get(i).map_or((0, 0, x.quadros), |f| f.trecho(self.veloc, x.quadros));
            Faixa { som: x.som.clone(), desl, de, ate, ..*x }
        };
        Musica {
            faixas: Arc::new(faixas.iter().enumerate().map(posta).collect()),
            itens: self.ordem_certa().iter().map(|&i| Item { ini: b[i].1, fim: b[i].2, voz: crate::vozes::da_parte(nomes, &b[i].0) }).collect(),
            batida: self.batida(),
            tempos: self.tempos.clamp(1, 12),
            inicio: self.comeco(),
            guias,
            vozes,
            tem_guia: !self.guia_app && self.faixas.iter().any(|x| x.guia == Some(true)),
            guia_app: self.guia_app,
            passo: crate::motor::passo_certo(self.click_passo, self.tempos.clamp(1, 12)),
        }
    }
}

pub const PROVISORIA: &str = ".importando-";
pub const PAREI: &str = "Parei antes de terminar";
/// desenho de cada faixa, guardado para não ler o áudio de novo
const ONDAS: &str = "ondas.json";
/// dentro de `prontas/música`: até que dia o áudio copiado na hora fica
const ATE: &str = "ate";
/// acabou de entrar: a pessoa costuma abrir logo
const NOVA: &str = "nova";
/// o que precisa sobrar livre no disco
const SOBRA: u64 = 500 << 20;

/// música, faixas (arquivo e tamanho) e o volume de cada uma, 20 pontos por segundo
type Ondas = (String, Vec<(String, i64)>, Arc<Vec<Vec<f32>>>);

pub struct Biblioteca {
    /// ajustes e repertórios, sempre no computador
    pub raiz: PathBuf,
    /// onde as músicas moram: aqui ou em outro disco
    pub casa: crate::lugar::Casa,
    /// ondas da última música pedida
    ondas: Mutex<Option<Ondas>>,
    /// músicas que a pessoa mandou tocar direto do HD, sem copiar antes
    pub direto: Mutex<HashSet<String>>,
}

/// Onde um áudio é feito, com o zip que ele precisar. A provisória some no fim.
struct Oficina {
    dir: PathBuf,
    some: bool,
    zip: Mutex<Option<(PathBuf, Arc<crate::compacto::Aberto>)>>,
}
impl Oficina {
    fn nova(dir: PathBuf, some: bool) -> R<Self> {
        std::fs::create_dir_all(&dir).map_err(e)?;
        Ok(Self { dir, some, zip: Mutex::new(None) })
    }
    /// O arquivo de verdade de uma faixa, tirado do zip se for o caso.
    fn arquivo(&self, o: &Origem, segue: &(dyn Fn() -> bool + Sync), aviso: &(dyn Fn(String) + Sync)) -> R<(PathBuf, Option<Arc<crate::compacto::Aberto>>)> {
        let a = o.acha()?;
        let Some(d) = &o.dentro else { return Ok((a, None)) };
        let mut g = self.zip.lock().unwrap();
        if g.as_ref().is_none_or(|x| x.0 != a) {
            *g = None;
            let parar = std::sync::atomic::AtomicBool::new(false);
            let olha = || {
                if !segue() {
                    parar.store(true, Ordering::Relaxed);
                }
                false
            };
            let z = crate::compacto::abre(&self.dir, &a, &crate::compacto::LIMITES, &parar, &olha, aviso);
            *g = Some((a, Arc::new(z.map_err(|m| if m == crate::compacto::CANCELADA { PAREI.into() } else { m })?)));
        }
        let z = g.as_ref().unwrap().1.clone();
        Ok((z.casa().join(d), Some(z)))
    }
}
impl Drop for Oficina {
    fn drop(&mut self) {
        *self.zip.lock().unwrap() = None;
        if self.some {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Uma música antiga e a pasta onde os áudios dela apareceram.
#[derive(Clone, Serialize, Debug)]
pub struct Achada {
    pub id: String,
    pub nome: String,
    pub pasta: PathBuf,
    pub longe: bool,
    pub bytes: u64,
}

impl Biblioteca {
    pub fn nova(raiz: PathBuf) -> R<Self> {
        std::fs::create_dir_all(raiz.join("musicas")).map_err(e)?;
        let casa = crate::lugar::Casa::nova(raiz.clone());
        // importação ou mudança de lugar interrompida na última vez: a pasta provisória é só nossa
        for p in std::iter::once(raiz.clone()).chain(casa.agora()) {
            for x in std::fs::read_dir(p.join("musicas")).into_iter().flatten().flatten() {
                if x.file_name().to_string_lossy().starts_with(PROVISORIA) {
                    let _ = std::fs::remove_dir_all(x.path());
                }
            }
        }
        casa.sobras();
        // trabalho interrompido: só coisa nossa, feita de novo quando precisar
        for x in std::fs::read_dir(raiz.join("prontas")).into_iter().flatten().flatten().filter(|x| x.file_name().to_string_lossy().starts_with('.')) {
            let _ = std::fs::remove_dir_all(x.path());
        }
        Ok(Self { raiz, casa, ondas: Mutex::new(None), direto: Default::default() })
    }
    fn musicas(&self) -> R<PathBuf> {
        Ok(self.casa.agora()?.join("musicas"))
    }
    pub fn pasta(&self, id: &str) -> R<PathBuf> {
        if id.is_empty() || id.contains(['/', '\\', ':']) || id.starts_with('.') {
            return Err("nome de música inválido".into());
        }
        Ok(self.musicas()?.join(id))
    }
    pub fn salva(&self, f: &Ficha) -> R<()> {
        grava(&self.pasta(&f.id)?.join("musica.json"), &serde_json::to_vec(f).map_err(e)?)
    }
    pub fn ficha(&self, id: &str) -> R<Ficha> {
        let b = std::fs::read(self.pasta(id)?.join("musica.json")).map_err(e)?;
        let mut f: Ficha = serde_json::from_slice(&b).map_err(e)?;
        f.id = id.into();
        // antes da 0.6 a guia da faixa vinha muda, porque quem falava era o app
        for x in f.faixas.iter_mut().filter(|x| x.guia.is_none()) {
            let g = x.fones && e_guia(&x.nome);
            x.guia = Some(g);
            if g {
                x.mudo = false;
                if x.nome == "Guia da faixa" {
                    x.nome = "Guia".into();
                }
            }
        }
        Ok(f)
    }
    pub fn todas(&self) -> Vec<Ficha> {
        let Some(d) = self.musicas().ok().and_then(|p| std::fs::read_dir(p).ok()) else { return vec![] };
        let mut v: Vec<_> = d.flatten().filter_map(|x| self.ficha(&x.file_name().to_string_lossy()).ok()).collect();
        v.sort_by_key(|f| f.nome.to_lowercase());
        v
    }
    /// Quando a ficha de cada música mudou.
    pub fn mudadas(&self) -> Vec<(String, std::time::SystemTime)> {
        let Some(d) = self.musicas().ok().and_then(|p| std::fs::read_dir(p).ok()) else { return vec![] };
        d.flatten().filter_map(|x| Some((x.file_name().to_string_lossy().to_string(), std::fs::metadata(x.path().join("musica.json")).ok()?.modified().ok()?))).collect()
    }
    /// Os áudios que o programa deixou prontos para esta música, sempre no computador.
    pub fn prontas(&self, id: &str) -> PathBuf {
        self.raiz.join("prontas").join(id)
    }
    /// O som de uma faixa, se já dá para tocar. `direto`: vale tocar de um HD externo.
    fn pronta(&self, p: &Path, f: &Ficha, x: &FaixaInfo, direto: bool) -> R<Option<Som>> {
        let n = x.arq_em(f.semis, f.veloc);
        let t = self.prontas(&f.id).join(&n);
        if t.is_file() {
            return Som::pcm(&t, x.canais).map(Some);
        }
        let velha = p.join(&n);
        if velha.is_file() && (direto || !longe(&velha)) {
            return Som::pcm(&velha, x.canais).map(Some);
        }
        let Some(o) = x.origem.as_ref().filter(|o| o.dentro.is_none() && n == x.arq) else { return Ok(None) };
        let a = o.acha()?;
        if !direto && longe(&a) {
            return Ok(None);
        }
        Ok(Som::wav(&a, x.canais)?.filter(|s| s.quadros == x.quadros))
    }
    /// As faixas que ainda precisam de um áudio pronto, e quanto ele ocupa.
    pub fn falta<'a>(&self, f: &'a Ficha, direto: bool) -> R<(Vec<&'a FaixaInfo>, u64)> {
        let p = self.pasta(&f.id)?;
        let mut v = vec![];
        for x in &f.faixas {
            if self.pronta(&p, f, x, direto).map_err(|m| format!("{}: {m}", x.nome))?.is_none() {
                v.push(x);
            }
        }
        let b = v.iter().map(|x| crate::tom::tamanho(x.quadros, f.veloc) as u64 * x.canais.max(1) as u64 * 2).sum();
        Ok((v, b))
    }
    pub fn vai_direto(&self, id: &str) -> bool {
        self.direto.lock().unwrap().contains(id)
    }
    pub fn abre(&self, f: &Ficha) -> R<Arc<Vec<Faixa>>> {
        let (p, direto) = (self.pasta(&f.id)?, self.vai_direto(&f.id));
        f.faixas.iter().map(|x| self.pronta(&p, f, x, direto)?.map(|s| em_faixa(s, x)).ok_or(format!("{}: o áudio ainda não está pronto. Abra a música de novo.", x.nome))).collect::<R<Vec<_>>>().map(Arc::new)
    }

    /// Faz o áudio pronto de uma faixa, em 16 bits e 48 kHz, no tom e na velocidade da música.
    fn faz_uma(&self, f: &Ficha, x: &FaixaInfo, of: &Oficina, segue: &(dyn Fn() -> bool + Sync), aviso: &(dyn Fn(String) + Sync)) -> R<()> {
        let n = x.arq_em(f.semis, f.veloc);
        let velha = self.pasta(&f.id)?.join(&x.arq);
        let base = [velha, self.prontas(&f.id).join(&x.arq)].into_iter().find(|b| b.is_file());
        let cru = |para: &Path| -> R<()> {
            let o = x.origem.as_ref().ok_or("Falta um arquivo desta música. Importe a pasta de novo.")?;
            let (a, _z) = of.arquivo(o, segue, aviso)?;
            refaz_pcm(&a, para, x, segue)
        };
        if n == x.arq {
            return match base {
                Some(b) => copia_pcm(&b, &of.dir.join(&n), segue),
                None => cru(&of.dir.join(&n)),
            };
        }
        let (b, meu) = match base {
            Some(b) => (b, false),
            None => (of.dir.join(&x.arq).with_extension("cru"), true),
        };
        if meu {
            cru(&b)?;
        }
        let r = if segue() { crate::tom::converte(&b, &of.dir.join(&n), x.canais.max(1), if x.fica() { 0 } else { f.semis }, f.veloc, e_click(&x.nome)) } else { Err(PAREI.into()) };
        if meu {
            let _ = std::fs::remove_file(b);
        }
        r
    }
    /// Deixa a música pronta para tocar, até `max` faixas por vez, e tira o que não se usa mais.
    /// Só copia o que não dá para tocar direto do original. Devolve quantas faixas ainda faltam.
    pub fn prepara(&self, f: &Ficha, direto: bool, max: usize, segue: &(dyn Fn() -> bool + Sync), aviso: &(dyn Fn(String) + Sync)) -> R<usize> {
        let (mut falta, bytes) = self.falta(f, direto)?;
        let total = falta.len();
        if total > 0 {
            let of = Oficina::nova(self.prontas(&f.id), false)?;
            if crate::compacto::livre(&of.dir).is_some_and(|l| l < bytes + SOBRA) {
                return Err(format!("{CHEIO} Preciso de {} MB para preparar esta música.", (bytes + SOBRA) / 1_000_000));
            }
            // abrir o zip uma vez para cada faixa levaria uma eternidade
            if !falta.iter().any(|x| x.origem.as_ref().is_some_and(|o| o.dentro.is_some())) {
                falta.truncate(max);
            }
            let (prox, feitas) = (AtomicUsize::new(0), AtomicUsize::new(0));
            let erro = Mutex::new(None);
            std::thread::scope(|s| {
                // metade do processador, para o som que estiver tocando não sofrer
                let n = std::thread::available_parallelism().map_or(4, |n| n.get());
                // cada faixa entra inteira na memória: com 2 núcleos vai uma por vez
                for _ in 0..(n / 2).clamp(1, 5).min(falta.len()) {
                    s.spawn(|| loop {
                        if erro.lock().unwrap().is_some() {
                            break;
                        }
                        let Some(x) = falta.get(prox.fetch_add(1, Ordering::Relaxed)) else { break };
                        aviso(format!("Preparando o som: {} de {} faixas", feitas.load(Ordering::Relaxed) + 1, falta.len()));
                        if let Err(m) = self.faz_uma(f, x, &of, segue, aviso) {
                            *erro.lock().unwrap() = Some(if m == PAREI { m } else { format!("{}: {m}", x.nome) });
                        }
                        feitas.fetch_add(1, Ordering::Relaxed);
                    });
                }
            });
            if let Some(m) = erro.into_inner().unwrap() {
                return Err(m);
            }
        }
        let resta = total - falta.len();
        if resta == 0 {
            self.arruma(f);
        }
        Ok(resta)
    }
    /// Deixa pronta de uma vez só.
    pub fn prepara_tom(&self, f: &Ficha, aviso: &(dyn Fn(String) + Sync)) -> R<()> {
        self.prepara(f, self.vai_direto(&f.id), usize::MAX, &|| true, aviso).map(|_| ())
    }
    /// Tira os áudios que esta música não usa mais. O que ainda está tocando sai na próxima vez.
    fn arruma(&self, f: &Ficha) {
        let usa: Vec<String> = f.faixas.iter().map(|x| x.arq_em(f.semis, f.veloc)).collect();
        for x in std::fs::read_dir(self.prontas(&f.id)).into_iter().flatten().flatten() {
            let n = x.file_name().to_string_lossy().to_string();
            if n != ATE && !usa.contains(&n) {
                let _ = std::fs::remove_file(x.path());
            }
        }
        for x in self.pasta(&f.id).ok().and_then(|p| std::fs::read_dir(p).ok()).into_iter().flatten().flatten() {
            let n = x.file_name().to_string_lossy().to_string();
            // sem original conhecido, este é o único áudio que existe
            let guarda = f.faixas.iter().any(|x| x.arq == n && x.origem.is_none());
            if n.ends_with(".pcm") && if n.contains(TOM) { !usa.contains(&n) } else { !guarda } {
                let _ = std::fs::remove_file(x.path());
            }
        }
    }
    /// Escolhida pela pessoa: fica no computador até acabar este dia. Sem dia, deixa de ficar.
    pub fn fica_ate(&self, id: &str, dia: &str) -> R<()> {
        self.pasta(id)?;
        let p = self.prontas(id);
        if dia.is_empty() {
            let _ = std::fs::remove_file(p.join(ATE));
            return Ok(());
        }
        std::fs::create_dir_all(&p).and_then(|_| std::fs::write(p.join(ATE), dia)).map_err(|e| format!("Não consegui guardar a data: {e}"))
    }
    pub fn ate(&self, id: &str) -> Option<String> {
        std::fs::read_to_string(self.prontas(id).join(ATE)).ok().filter(|d| !d.is_empty())
    }
    /// As músicas que a pessoa mandou deixar no computador, e até que dia.
    pub fn marcadas(&self) -> Vec<(String, String)> {
        let d = std::fs::read_dir(self.raiz.join("prontas")).into_iter().flatten().flatten();
        d.map(|x| x.file_name().to_string_lossy().to_string()).filter(|i| !i.starts_with('.') && self.pasta(i).is_ok_and(|p| p.is_dir())).filter_map(|i| Some((self.ate(&i)?, i))).map(|(d, i)| (i, d)).collect()
    }
    /// Tem áudio copiado no computador, e não só a data.
    pub fn tem_copia(&self, id: &str) -> bool {
        std::fs::read_dir(self.prontas(id)).into_iter().flatten().flatten().any(|x| x.file_name().to_string_lossy().ends_with(".pcm"))
    }
    /// Apaga os áudios prontos das músicas que não estão em `ficam` nem foram copiadas para hoje.
    pub fn varre(&self, ficam: &HashSet<String>, hoje: &str) {
        for x in std::fs::read_dir(self.raiz.join("prontas")).into_iter().flatten().flatten() {
            let id = x.file_name().to_string_lossy().to_string();
            let ate = std::fs::read_to_string(x.path().join(ATE)).unwrap_or_default();
            let nova = x.path().join(NOVA).metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t.as_secs() < 600));
            if !nova && !id.starts_with('.') && !ficam.contains(&id) && ate.as_str() < hoje {
                let _ = std::fs::remove_dir_all(x.path());
            }
        }
        // nas músicas de antes da 1.3, o tom mudado morava junto com elas
        for x in self.musicas().ok().and_then(|p| std::fs::read_dir(p).ok()).into_iter().flatten().flatten() {
            if ficam.contains(x.file_name().to_string_lossy().as_ref()) {
                continue;
            }
            for a in std::fs::read_dir(x.path()).into_iter().flatten().flatten() {
                let n = a.file_name().to_string_lossy().to_string();
                if n.ends_with(".pcm") && n.contains(TOM) {
                    let _ = std::fs::remove_file(a.path());
                }
            }
        }
    }
    /// Apaga o áudio guardado das faixas que agora têm original. Espera o som soltar os arquivos. Devolve os bytes que saíram.
    pub fn tira_velhas(&self, f: &Ficha) -> u64 {
        let Ok(p) = self.pasta(&f.id) else { return 0 };
        let mut v: Vec<(PathBuf, u64)> = f.faixas.iter().filter(|x| x.origem.is_some()).filter_map(|x| Some((p.join(&x.arq), p.join(&x.arq).metadata().ok()?.len()))).collect();
        let total: u64 = v.iter().map(|x| x.1).sum();
        for _ in 0..50 {
            v.retain(|x| std::fs::remove_file(&x.0).is_err());
            if v.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        self.arruma(f);
        total - v.iter().map(|x| x.1).sum::<u64>()
    }
    /// Bytes dos áudios prontos, e quantas músicas antigas ainda guardam o áudio no programa (com quantos bytes).
    pub fn pesos(&self) -> (u64, usize, u64) {
        let soma = |p: &Path| std::fs::read_dir(p).into_iter().flatten().flatten().filter(|x| x.path().extension().is_some_and(|e| e == "pcm")).filter_map(|x| x.metadata().ok()).map(|m| m.len()).sum::<u64>();
        let prontas = std::fs::read_dir(self.raiz.join("prontas")).into_iter().flatten().flatten().map(|x| soma(&x.path())).sum();
        let velhas: Vec<u64> = self.todas().iter().filter(|f| antiga(f)).filter_map(|f| Some(soma(&self.pasta(&f.id).ok()?))).collect();
        (prontas, velhas.len(), velhas.iter().sum())
    }
    /// Um som para ler agora, sem deixar nada no disco depois.
    fn som_de(&self, f: &Ficha, x: &FaixaInfo, of: &Oficina) -> R<Som> {
        if let Some(s) = self.pronta(&self.pasta(&f.id)?, f, x, true)? {
            return Ok(s);
        }
        self.faz_uma(f, x, of, &|| true, &|_| {})?;
        Som::pcm(&of.dir.join(x.arq_em(f.semis, f.veloc)), x.canais)
    }
    fn provisoria(&self) -> R<Oficina> {
        static N: AtomicUsize = AtomicUsize::new(0);
        Oficina::nova(self.raiz.join("prontas").join(format!(".ouve-{}", N.fetch_add(1, Ordering::Relaxed))), true)
    }

    /// Partes que a faixa guia fala, e quantas falas ficaram sem entender.
    pub fn ouve_guia(&self, f: &Ficha) -> R<(Vec<Parte>, usize)> {
        let of = self.provisoria()?;
        ouve(&|x| self.som_de(f, x, &of), f)?.ok_or("Esta música não tem faixa guia".into())
    }
    pub fn capa(&self, id: &str) -> R<(String, Vec<u8>)> {
        let n = self.ficha(id)?.capa.filter(|n| !n.contains(['/', '\\', ':'])).ok_or("sem capa")?;
        let b = std::fs::read(self.pasta(id)?.join(&n)).map_err(e)?;
        Ok((if n.ends_with("png") { "image/png" } else if n.ends_with("webp") { "image/webp" } else { "image/jpeg" }.into(), b))
    }

    /// Guarda a imagem como capa da música. Quem chama grava a ficha.
    pub fn poe_capa(&self, f: &mut Ficha, b: &[u8]) -> R<()> {
        grava(&self.pasta(&f.id)?.join("capa.jpg"), b)?;
        f.capa = Some("capa.jpg".into());
        Ok(())
    }
    /// Procura o que falta na música: (tom, partes e capa).
    pub fn completa(&self, f: &mut Ficha) -> R<Vec<&'static str>> {
        let of = self.provisoria()?;
        let mut fez = vec![];
        if f.tom.is_empty() {
            // o tom da ficha é o da gravação
            let cru = Ficha { semis: 0, veloc: 1.0, ..f.clone() };
            if let Some((t, duvida)) = crate::analise::tom(&|x| self.som_de(&cru, x, &of), &cru) {
                (f.tom, f.tom_incerto) = (t, duvida);
                fez.push("tom");
            }
        }
        if f.partes.is_empty() && f.bpm > 0.0 {
            if let Some((v, _)) = ouve(&|x| self.som_de(f, x, &of), f)?.filter(|x| !x.0.is_empty()) {
                f.partes = v;
                fez.push("partes");
            }
        }
        if f.capa.is_none() && self.acha_disco(f).is_ok_and(|x| x) {
            fez.push("capa");
        }
        Ok(fez)
    }
    /// Capa pela internet, só quando não há dúvida de que é desta música.
    pub fn acha_disco(&self, f: &mut Ficha) -> R<bool> {
        let v = crate::analise::procura(&crate::analise::busca(&f.nome))?;
        let Some(d) = crate::analise::certo(&f.nome, f.duracao as f64 * f.veloc / crate::motor::SR, &v) else { return Ok(false) };
        self.poe_capa(f, &crate::analise::imagem(&d.url, 600)?)?;
        Ok(true)
    }

    /// Importa uma pasta. Se o áudio está mais para dentro, cada pasta com áudio é uma música.
    #[cfg(test)]
    pub fn importa(&self, pasta: &Path, aviso: &(dyn Fn(String) + Sync)) -> R<Vec<Ficha>> {
        let mut v = vec![];
        procura(pasta, 3, true, usize::MAX, &mut v);
        if v.is_empty() {
            return Err("Não achei arquivos de áudio nessa pasta".into());
        }
        v.into_iter().map(|(p, a)| self.importa_uma(&p, a, None, aviso)).collect()
    }

    /// `zip`: o arquivo de onde `arqs` saiu, e a pasta provisória em que foi aberto.
    pub fn importa_uma(&self, pasta: &Path, arqs: Vec<PathBuf>, zip: Option<(&Path, &crate::compacto::Aberto)>, aviso: &(dyn Fn(String) + Sync)) -> R<Ficha> {
        if arqs.len() > crate::motor::GUIA {
            return Err(format!("Essa pasta tem {} faixas. O limite é {}.", arqs.len(), crate::motor::GUIA));
        }
        let pistas = crate::projeto::da_pasta(pasta);
        let id = self.id_livre(&pistas.nome)?;
        let origens = arqs.iter().map(|a| match zip {
            None => Origem::nova(a),
            Some((z, d)) => Ok(Origem { dentro: Some(a.strip_prefix(d.casa()).map_err(e)?.into()), ..Origem::nova(z)? }),
        }).collect::<R<Vec<_>>>()?;
        // converte numa pasta provisória e só no fim dá o nome certo: fechar no meio não deixa resto
        let destino = self.musicas()?.join(format!("{PROVISORIA}{id}"));
        std::fs::create_dir_all(&destino).map_err(e)?;
        let r = self.converte(&destino, &id, &pistas, crate::projeto::acha(pasta, &arqs), acha_capa(pasta), &arqs, origens, aviso).and_then(|f| {
            let certo = self.pasta(&id)?;
            if certo.exists() {
                std::fs::remove_dir_all(&certo).map_err(e)?; // conferido por so_resto
            }
            std::fs::rename(&destino, &certo).map_err(e)?;
            let _ = std::fs::remove_dir_all(self.prontas(&id)); // de outra música que tinha este nome
            self.aproveita(&f, &f.faixas, &certo, true)?;
            let mut f = f;
            if f.capa.is_none() && !cfg!(test) {
                aviso(format!("{}: procurando a capa", f.nome));
                // sem internet fica sem capa, e tudo bem
                if self.acha_disco(&mut f).is_ok_and(|x| x) {
                    self.salva(&f)?;
                }
            }
            Ok(f)
        });
        if r.is_err() {
            let _ = std::fs::remove_dir_all(&destino);
        }
        r
    }

    /// O áudio convertido só serviu para ouvir a música. O que dá para tocar do original some;
    /// o que não dá fica pronto, porque a pessoa costuma abrir a música logo depois. Só a última importada fica assim.
    fn aproveita(&self, f: &Ficha, faixas: &[FaixaInfo], de: &Path, nova: bool) -> R<()> {
        let (p, t) = (self.pasta(&f.id)?, self.prontas(&f.id));
        if nova {
            for x in std::fs::read_dir(self.raiz.join("prontas")).into_iter().flatten().flatten().filter(|x| x.path().join(NOVA).is_file()) {
                let _ = std::fs::remove_dir_all(x.path());
            }
        }
        for x in faixas {
            let a = de.join(&x.arq);
            // sem o convertido no caminho, para saber se o original basta
            let lado = a.with_extension("cru");
            std::fs::rename(&a, &lado).map_err(e)?;
            let basta = x.arq_em(f.semis, f.veloc) == x.arq && self.pronta(&p, f, x, false).is_ok_and(|s| s.is_some());
            let guarda = || {
                std::fs::create_dir_all(&t)?;
                std::fs::write(t.join(NOVA), b"")?;
                std::fs::rename(&lado, t.join(&x.arq))
            };
            if basta || guarda().is_err() {
                let _ = std::fs::remove_file(&lado);
            }
        }
        Ok(())
    }

    fn id_livre(&self, nome: &str) -> R<String> {
        let base: String = nome.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
        let base = base.trim().to_string();
        let mut id = base.clone();
        let mut n = 2;
        while self.pasta(&id)?.exists() && !so_resto(&self.pasta(&id)?) {
            id = format!("{base} {n}");
            n += 1;
        }
        Ok(id)
    }

    /// Tira a música da biblioteca. Ela fica guardada para "Desfazer" até apagarem outra; aí vai para a Lixeira.
    /// Os áudios de onde ela veio não são mexidos.
    pub fn apaga(&self, id: &str) -> R<()> {
        let p = self.pasta(id)?;
        if !p.join("musica.json").is_file() {
            return Err("Essa música não está mais no programa".into());
        }
        let fora = self.casa.agora()?.join("apagadas");
        std::fs::create_dir_all(&fora).map_err(e)?;
        for x in std::fs::read_dir(&fora).map_err(e)?.flatten() {
            // volta ao lugar certo, que é o que aparece na Lixeira
            let certo = self.musicas()?.join(x.file_name());
            let vai = if !certo.exists() && std::fs::rename(x.path(), &certo).is_ok() { certo } else { x.path() };
            if lixeira(&vai).is_err() {
                // sem Lixeira ela continua guardada aqui, nunca de volta à biblioteca nem apagada de vez
                let mut n = 1;
                while fora.join(format!("{} ({n})", x.file_name().to_string_lossy())).exists() {
                    n += 1;
                }
                let guarda = if x.file_name() == id { fora.join(format!("{id} ({n})")) } else { fora.join(x.file_name()) };
                if vai != guarda {
                    std::fs::rename(&vai, guarda).map_err(e)?;
                }
            }
        }
        // com um arquivo ainda em uso a pasta não troca de lugar: espera soltar
        for _ in 0..50 {
            if std::fs::rename(&p, fora.join(id)).is_ok() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err("A música ainda está em uso. Feche e abra o programa e tente de novo.".into())
    }
    /// Tira a música da biblioteca sem volta: não passa por "Desfazer" nem pela Lixeira.
    pub fn apaga_de_vez(&self, id: &str) -> R<()> {
        // com este nome, se algo ficar preso agora, a próxima abertura do programa termina
        let (p, fora) = (self.pasta(id)?, self.musicas()?.join(format!("{PROVISORIA}-apagar-{id}")));
        let _ = std::fs::remove_dir_all(&fora);
        for _ in 0..50 {
            if std::fs::rename(&p, &fora).is_ok() {
                let _ = std::fs::remove_dir_all(&fora);
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err("A música ainda está em uso. Feche e abra o programa e tente de novo.".into())
    }
    pub fn volta(&self, id: &str) -> R<Ficha> {
        let (p, de) = (self.pasta(id)?, self.casa.agora()?.join("apagadas").join(id));
        if !de.join("musica.json").is_file() {
            return Err("Essa música não pode mais ser recuperada por aqui. Procure na Lixeira do computador.".into());
        }
        if p.exists() {
            return Err("Já entrou outra música com esse nome".into());
        }
        std::fs::rename(&de, &p).map_err(e)?;
        self.ficha(id)
    }

    /// Música do zero: sem faixa nenhuma, com `compassos` de tamanho.
    pub fn cria(&self, nome: &str, tom: &str, bpm: f64, tempos: i64, den: i64, compassos: i64) -> R<Ficha> {
        let nome: String = nome.trim().chars().take(80).collect();
        if nome.is_empty() {
            return Err("A música precisa de um nome".into());
        }
        if !(20.0..=400.0).contains(&bpm) {
            return Err("O BPM precisa ficar entre 20 e 400".into());
        }
        if !(1..=500).contains(&compassos) {
            return Err("O tamanho precisa ficar entre 1 e 500 compassos".into());
        }
        let tempos = tempos.clamp(1, 12);
        let duracao = (SR * 60.0 / bpm * (tempos * compassos) as f64).round() as i64;
        let f = Ficha {
            id: self.id_livre(&nome)?,
            nome,
            tom: tom.into(),
            tom_incerto: false,
            bpm,
            tempos,
            den: if den == 8 { 8 } else { 4 },
            semis: 0,
            veloc: 1.0,
            capa: None,
            letra: Letra::default(),
            cifra: Cifra::default(),
            cifra_antes: None,
            cifra_sugere: None,
            cifra_nome: String::new(),
            outras: vec![],
            guia_app: false,
            click_passo: 0.0,
            varia: false,
            inicio: 0.0,
            duracao,
            faixas: vec![],
            partes: vec![],
            guias: vec![],
            ordem: vec![],
            picos: vec![0; duracao as usize / 2400 + 1],
        };
        std::fs::create_dir_all(self.pasta(&f.id)?).map_err(e)?;
        self.salva(&f)?;
        Ok(f)
    }

    /// Põe mais áudios numa música que já existe. Quem chama grava a ficha.
    pub fn soma(&self, f: &mut Ficha, caminhos: &[PathBuf], aviso: &(dyn Fn(String) + Sync)) -> R<()> {
        let arqs: Vec<PathBuf> = caminhos.iter().flat_map(|c| if c.is_dir() { audios(c) } else if e_audio(c) { vec![c.clone()] } else { vec![] }).collect();
        if arqs.is_empty() {
            return Err("Não achei arquivos de áudio aí".into());
        }
        if f.faixas.len() + arqs.len() > crate::motor::GUIA {
            return Err(format!("Ficariam {} faixas. O limite é {}.", f.faixas.len() + arqs.len(), crate::motor::GUIA));
        }
        let p = self.pasta(&f.id)?;
        let numero = |n: &str| n.split('.').next().and_then(|x| x.parse::<usize>().ok()).unwrap_or(0);
        let ja = std::fs::read_dir(&p).map_err(e)?.flatten().map(|x| numero(&x.file_name().to_string_lossy())).chain(f.faixas.iter().map(|x| numero(&x.arq))).max().unwrap_or(0);
        let origens = arqs.iter().map(|a| Origem::nova(a)).collect::<R<Vec<_>>>()?;
        let destino = self.musicas()?.join(format!("{PROVISORIA}{}", f.id));
        std::fs::create_dir_all(&destino).map_err(e)?;
        let r = converte_faixas(&destino, ja, &f.nome, &arqs, aviso).and_then(|v| {
            let mut ondas = self.ondas_guardadas(&f.id);
            for ((mut x, onda, c), o) in v.into_iter().zip(origens) {
                x.origem = Some(o);
                self.aproveita(f, std::slice::from_ref(&x), &destino, false)?;
                ondas.insert(x.arq.clone(), em_pontos(&onda));
                // o click da música nova mostra onde cai o tempo 1
                if let Some(c) = c.filter(|c| f.faixas.is_empty() && f.partes.is_empty() && f.guias.is_empty() && (c.bpm / f.bpm - 1.0).abs() < 0.01) {
                    f.inicio = c.inicio;
                }
                f.duracao = f.duracao.max(crate::tom::tamanho(x.quadros, f.veloc));
                f.faixas.push(x);
            }
            grava(&p.join(ONDAS), &serde_json::to_vec(&ondas).map_err(e)?)?;
            *self.ondas.lock().unwrap() = None;
            self.desenha(f)
        });
        let _ = std::fs::remove_dir_all(&destino);
        r
    }

    /// Tira uma faixa da música. O arquivo convertido sai no próximo `prepara_tom`; o original nem é tocado.
    pub fn tira(&self, f: &mut Ficha, arq: &str) -> R<()> {
        let i = f.faixas.iter().position(|x| x.arq == arq).ok_or("Essa faixa não está mais na música")?;
        f.faixas.remove(i);
        self.desenha(f)
    }

    fn ondas_guardadas(&self, id: &str) -> HashMap<String, Vec<u16>> {
        self.pasta(id).ok().and_then(|p| std::fs::read(p.join(ONDAS)).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    /// Desenho de cada faixa, inteira e na velocidade original.
    pub fn ondas(&self, f: &Ficha) -> R<Arc<Vec<Vec<f32>>>> {
        let chave: Vec<_> = f.faixas.iter().map(|x| (x.arq.clone(), x.quadros)).collect();
        let mut g = self.ondas.lock().unwrap();
        if let Some((_, _, v)) = g.as_ref().filter(|o| o.0 == f.id && o.1 == chave) {
            return Ok(v.clone());
        }
        let mut guardadas = self.ondas_guardadas(&f.id);
        let cru = Ficha { semis: 0, veloc: 1.0, ..f.clone() };
        let (mut of, mut v) = (None, vec![]);
        for x in &f.faixas {
            if !guardadas.get(&x.arq).is_some_and(|o| o.len() == (x.quadros as usize).div_ceil(2400)) {
                if of.is_none() {
                    of = Some(self.provisoria()?);
                }
                let s = self.som_de(&cru, x, of.as_ref().unwrap()).map_err(|m| format!("{}: {m}", x.nome))?;
                guardadas.insert(x.arq.clone(), em_pontos(&onda_de(&s)));
            }
            v.push(guardadas[&x.arq].iter().map(|p| *p as f32 / 65535.0).collect());
        }
        if of.is_some() {
            grava(&self.pasta(&f.id)?.join(ONDAS), &serde_json::to_vec(&guardadas).map_err(e)?)?;
        }
        let v = Arc::new(v);
        *g = Some((f.id.clone(), chave, v.clone()));
        Ok(v)
    }

    /// Refaz o desenho da onda a partir das faixas da banda, na velocidade original.
    pub fn desenha(&self, f: &mut Ficha) -> R<()> {
        let ondas = self.ondas(f)?;
        let mut soma = vec![0f32; (f.duracao as f64 * f.veloc) as usize / 2400 + 1];
        for (x, o) in f.faixas.iter().zip(ondas.iter()).filter(|(x, _)| !x.fones) {
            let (desl, de, ate) = x.trecho(1.0, x.quadros);
            for (k, v) in o.iter().enumerate().take(ate as usize / 2400 + 1).skip(de as usize / 2400) {
                if let Some(s) = usize::try_from(k as i64 + (desl as f64 / 2400.0).round() as i64).ok().and_then(|i| soma.get_mut(i)) {
                    *s += v * v;
                }
            }
        }
        let mx = soma.iter().cloned().fold(1e-9f32, f32::max).sqrt();
        f.picos = soma.iter().map(|v| (v.sqrt() / mx * 255.0) as u8).collect();
        Ok(())
    }

    fn converte(&self, destino: &Path, id: &str, pistas: &crate::projeto::DoNome, projeto: Option<crate::projeto::Projeto>, capa: Option<PathBuf>, arqs: &[PathBuf], origens: Vec<Origem>, aviso: &(dyn Fn(String) + Sync)) -> R<Ficha> {
        let nome = &pistas.nome;
        let mut faixas = vec![];
        let mut soma: Vec<f32> = vec![];
        let (mut click, mut ondas) = (None, HashMap::new());
        for ((mut f, picos, c), o) in converte_faixas(destino, 0, nome, arqs, aviso)?.into_iter().zip(origens) {
            f.origem = Some(o);
            ondas.insert(f.arq.clone(), em_pontos(&picos));
            if !f.fones {
                soma.resize(soma.len().max(picos.len()), 0.0);
                for (a, b) in soma.iter_mut().zip(&picos) {
                    *a += b * b;
                }
            }
            click = click.or(c);
            faixas.push(f);
        }
        let duracao = faixas.iter().map(|f| f.quadros).max().unwrap_or(0);
        if duracao < 4800 {
            return Err("As faixas estão vazias".into());
        }
        let dito = pistas.bpm.or_else(|| arqs.iter().find_map(|a| bpm_no_nome(&a.file_stem()?.to_string_lossy())));
        let mx = soma.iter().cloned().fold(1e-9f32, f32::max).sqrt();
        let c = click.unwrap_or(Click { bpm: 0.0, tempos: 4, inicio: 0.0 });
        let mut f = Ficha {
            id: id.into(),
            nome: nome.clone(),
            tom: pistas.tom.clone(),
            tom_incerto: false,
            bpm: c.bpm,
            tempos: c.tempos,
            den: 4,
            semis: 0,
            veloc: 1.0,
            capa: None,
            letra: Letra::default(),
            cifra: Cifra::default(),
            cifra_antes: None,
            cifra_sugere: None,
            cifra_nome: String::new(),
            outras: vec![],
            guia_app: false,
            click_passo: 0.0,
            varia: false,
            inicio: c.inicio,
            duracao,
            faixas,
            partes: vec![],
            guias: vec![],
            ordem: vec![],
            picos: soma.iter().map(|v| (v.sqrt() / mx * 255.0) as u8).collect(),
        };
        if let Some(p) = &projeto {
            f.aplica(p);
        } else if let Some(b) = dito.filter(|b| f.bpm > 0.0 && (f.bpm / b - 2.0).abs() < 0.02) {
            if f.tempos % 3 == 0 {
                // a pasta diz 74 e o click bate 148 em grupos de seis: é 6/8
                (f.den, f.bpm) = (8, b * 2.0);
            } else {
                // o click bate também no meio de cada tempo
                (f.tempos, f.bpm) = (4, b);
            }
        }
        let convertida = |x: &FaixaInfo| Som::pcm(&destino.join(&x.arq), x.canais);
        if f.bpm == 0.0 {
            aviso(format!("{nome}: procurando o andamento"));
            if let Some(c) = f.faixas.iter().map(|x| convertida(x).map(|s| em_faixa(s, x))).collect::<R<Vec<_>>>().ok().and_then(|x| acha_tempo(&x, &f, dito)) {
                (f.bpm, f.tempos, f.inicio) = (c.bpm, c.tempos, c.inicio);
            }
        }
        // sem projeto do Ableton, quem sabe as partes é a faixa guia
        if f.partes.is_empty() {
            if let Some((p, _)) = ouve(&convertida, &f)? {
                f.partes = p;
            }
        }
        if f.tom.is_empty() {
            aviso(format!("{nome}: ouvindo o tom"));
            if let Some((t, duvida)) = crate::analise::tom(&convertida, &f) {
                (f.tom, f.tom_incerto) = (t, duvida);
            }
        }
        if let Some(c) = capa {
            let n = format!("capa.{}", c.extension().unwrap_or_default().to_string_lossy().to_lowercase());
            if std::fs::copy(&c, destino.join(&n)).is_ok() {
                f.capa = Some(n);
            }
        }
        grava(&destino.join(ONDAS), &serde_json::to_vec(&ondas).map_err(e)?)?;
        grava(&destino.join("musica.json"), &serde_json::to_vec(&f).map_err(e)?)?;
        Ok(f)
    }

    /// Acha, dentro de `pasta`, o arquivo de cada faixa desta música. Sem todos eles é erro, e nada muda.
    /// Na música antiga, cada arquivo é ouvido inteiro e comparado com o áudio que o programa guardou.
    pub fn liga(&self, f: &Ficha, pasta: &Path, segue: &(dyn Fn() -> bool + Sync), aviso: &(dyn Fn(String) + Sync)) -> R<Vec<(String, Origem)>> {
        let mut achadas = vec![];
        procura(pasta, 4, false, 200, &mut achadas);
        let mut livres: Vec<PathBuf> = achadas.into_iter().flat_map(|x| x.1).collect();
        let (p, mut v) = (self.pasta(&f.id)?, vec![]);
        for (i, x) in f.faixas.iter().enumerate() {
            aviso(format!("{}: conferindo {} de {} faixas", f.nome, i + 1, f.faixas.len()));
            let velha = p.join(&x.arq);
            let k = match &x.origem {
                Some(o) if o.dentro.is_some() => return Err("Esta música veio de um zip. Importe o zip de novo.".into()),
                Some(o) => livres.iter().position(|a| a.file_name() == o.arq.file_name() && a.metadata().is_ok_and(|m| m.len() == o.bytes)),
                None => {
                    // primeiro o que tem o mesmo nome; a pessoa pode ter mudado o nome da faixa no programa
                    livres.sort_by_key(|a| !mesma_faixa(a, x));
                    let mut k = None;
                    for (j, a) in livres.iter().enumerate() {
                        if !segue() {
                            return Err(PAREI.into());
                        }
                        if mesmo_som(a, &velha, x) {
                            k = Some(j);
                            break;
                        }
                    }
                    k
                }
            };
            let Some(k) = k else { return Err(format!("Nessa pasta não está o áudio da faixa {}. Nada mudou.", x.nome)) };
            v.push((x.arq.clone(), Origem::nova(&livres.remove(k))?));
        }
        Ok(v)
    }
    /// Procura no computador e nos discos ligados as pastas das músicas antigas. Só olha os nomes; quem ouve é `liga`.
    pub fn acha_antigas(&self, onde: &[PathBuf], segue: &(dyn Fn() -> bool + Sync), aviso: &(dyn Fn(String) + Sync)) -> Vec<Achada> {
        let velhas: Vec<Ficha> = self.todas().into_iter().filter(antiga).collect();
        let mut melhor: Vec<Option<(usize, bool, PathBuf)>> = vec![None; velhas.len()];
        let (mut fila, mut vistas, mut n) = (onde.iter().map(|p| (p.clone(), 0usize)).collect::<std::collections::VecDeque<_>>(), HashSet::new(), 0usize);
        let ini = std::time::Instant::now();
        while let Some((d, fundo)) = fila.pop_front() {
            if !segue() || n > 100_000 || ini.elapsed().as_secs() > 120 {
                break;
            }
            // na nuvem, conferir baixaria tudo da internet
            if crate::fonte::na_nuvem(&d) || d.starts_with(&self.raiz) || !vistas.insert(d.clone()) {
                continue;
            }
            n += 1;
            if n % 500 == 0 {
                aviso(format!("Procurando os áudios: {n} pastas olhadas"));
            }
            let mut arqs = vec![];
            for x in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let (Ok(t), nome) = (x.file_type(), x.file_name().to_string_lossy().to_string()) else { continue };
                if t.is_dir() && fundo < 8 && !nome.starts_with(['.', '$']) && !matches!(nome.as_str(), "Windows" | "Program Files" | "Program Files (x86)" | "ProgramData" | "AppData" | "node_modules" | "target" | "System Volume Information") {
                    fila.push_back((x.path(), fundo + 1));
                } else if t.is_file() && e_audio(&x.path()) && !nome.starts_with('.') {
                    arqs.push(x.path());
                }
            }
            for (f, m) in velhas.iter().zip(&mut melhor).filter(|(f, _)| arqs.len() >= f.faixas.len()) {
                let iguais = f.faixas.iter().filter(|x| arqs.iter().any(|a| mesma_faixa(a, x))).count();
                // empate: vale a que está no computador
                let nota = (iguais, !longe(&d));
                if iguais * 10 >= f.faixas.len() * 6 && m.as_ref().is_none_or(|m| nota > (m.0, m.1)) {
                    *m = Some((nota.0, nota.1, d.clone()));
                }
            }
        }
        velhas.iter().zip(melhor).filter_map(|(f, m)| {
            let (_, perto, pasta) = m?;
            let bytes = f.faixas.iter().map(|x| x.quadros as u64 * x.canais.max(1) as u64 * 2).sum();
            Some(Achada { id: f.id.clone(), nome: f.nome.clone(), pasta, longe: !perto, bytes })
        }).collect()
    }
}

const CHEIO: &str = "O disco do computador está quase cheio.";

/// Música de antes da 1.3: o áudio dela mora no programa.
pub fn antiga(f: &Ficha) -> bool {
    f.faixas.iter().any(|x| x.origem.is_none())
}
fn mesma_faixa(a: &Path, x: &FaixaInfo) -> bool {
    let n = nome_de(a);
    n == x.nome || (x.guia == Some(true) && e_guia(&n))
}
fn em_faixa(som: Som, x: &FaixaInfo) -> Faixa {
    let quadros = som.quadros;
    Faixa { som: Arc::new(som), quadros, fones: x.fones, guia: x.guia == Some(true), desl: 0, de: 0, ate: quadros }
}
fn em_pontos(o: &[f32]) -> Vec<u16> {
    o.iter().map(|v| (v.clamp(0.0, 1.0) * 65535.0) as u16).collect()
}
/// Lê o original de novo, do jeito que ele entrou, e grava em `para` só quando está inteiro.
fn refaz_pcm(a: &Path, para: &Path, x: &FaixaInfo, segue: &(dyn Fn() -> bool + Sync)) -> R<()> {
    let t = para.with_extension("novo");
    let r = (|| {
        let mut w = BufWriter::with_capacity(1 << 18, File::create(&t).map_err(e)?);
        let mut n = 0i64;
        decodifica_em(a, &mut |ch, d| {
            if !segue() {
                return Err(PAREI.into());
            }
            for q in d.chunks_exact(ch) {
                for c in 0..x.canais.max(1) {
                    w.write_all(&quantiza(q[c.min(ch - 1)])).map_err(e)?;
                }
            }
            n += (d.len() / ch) as i64;
            Ok(())
        })?;
        w.flush().map_err(e)?;
        if n == x.quadros { Ok(()) } else { Err("o arquivo mudou depois que a música entrou. Importe a música de novo.".to_string()) }
    })();
    r.and_then(|_| std::fs::rename(&t, para).map_err(e)).inspect_err(|_| drop(std::fs::remove_file(&t)))
}
fn copia_pcm(de: &Path, para: &Path, segue: &(dyn Fn() -> bool + Sync)) -> R<()> {
    use std::io::Read;
    let t = para.with_extension("novo");
    let r = (|| {
        let (mut a, mut w, mut b) = (File::open(de).map_err(e)?, File::create(&t).map_err(e)?, vec![0u8; 1 << 20]);
        loop {
            if !segue() {
                return Err(PAREI.to_string());
            }
            match a.read(&mut b).map_err(e)? {
                0 => return Ok(()),
                n => w.write_all(&b[..n]).map_err(e)?,
            }
        }
    })();
    r.and_then(|_| std::fs::rename(&t, para).map_err(e)).inspect_err(|_| drop(std::fs::remove_file(&t)))
}
/// O arquivo tem, do começo ao fim, o mesmo som que o programa guardou?
fn mesmo_som(a: &Path, pcm: &Path, x: &FaixaInfo) -> bool {
    let Some(m) = File::open(pcm).ok().and_then(|f| unsafe { memmap2::Mmap::map(&f) }.ok()) else { return false };
    let (canais, mut n) = (x.canais.max(1), 0usize);
    if m.len() as i64 != x.quadros * canais as i64 * 2 {
        return false;
    }
    let r = decodifica_em(a, &mut |ch, d| {
        for q in d.chunks_exact(ch) {
            for c in 0..canais {
                let g = m.get(n..n + 2).ok_or("maior")?;
                // versões antigas do programa podiam arredondar diferente
                if (i16::from_le_bytes([g[0], g[1]]) as i32 - i16::from_le_bytes(quantiza(q[c.min(ch - 1)])) as i32).abs() > 3 {
                    return Err("outro som".into());
                }
                n += 2;
            }
        }
        Ok(())
    });
    r.is_ok() && n == m.len()
}

/// Pastas com áudio: cada uma é uma música. Sem `links`, não segue atalhos nem entra em pasta oculta. Para ao passar de `limite`.
pub fn procura(p: &Path, fundo: usize, links: bool, limite: usize, v: &mut Vec<(PathBuf, Vec<PathBuf>)>) {
    let a = if links { audios(p) } else { audios(p).into_iter().filter(|x| !x.is_symlink()).collect() };
    if !a.is_empty() {
        return v.push((p.into(), a));
    }
    if fundo > 0 {
        let mut subs: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|x| x.path()).filter(|p| p.is_dir()).collect();
        if !links {
            subs.retain(|x| !x.is_symlink() && !x.file_name().unwrap_or_default().to_string_lossy().starts_with('.'));
        }
        subs.sort();
        for s in subs {
            if v.len() > limite {
                return;
            }
            procura(&s, fundo - 1, links, limite, v);
        }
    }
}

/// Converte os áudios para `destino`, numerados a partir de `ja` + 1, na ordem recebida.
fn converte_faixas(destino: &Path, ja: usize, nome: &str, arqs: &[PathBuf], aviso: &(dyn Fn(String) + Sync)) -> R<Vec<(FaixaInfo, Vec<f32>, Option<Click>)>> {
    let (prox, feitas) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let saida = Mutex::new(vec![]);
    // metade do processador, até três faixas por vez
    let juntas = std::thread::available_parallelism().map_or(3, |n| (n.get() / 2).clamp(1, 3));
    std::thread::scope(|s| {
        for _ in 0..juntas.min(arqs.len()) {
            s.spawn(|| loop {
                let i = prox.fetch_add(1, Ordering::Relaxed);
                let Some(a) = arqs.get(i) else { break };
                let r = uma_faixa(a, destino, ja + i);
                aviso(format!("{nome}: {} de {} faixas", feitas.fetch_add(1, Ordering::Relaxed) + 1, arqs.len()));
                saida.lock().unwrap().push((i, r));
            });
        }
    });
    let mut v = saida.into_inner().unwrap();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|(i, r)| r.map_err(|m: String| format!("{}: {m}", arqs[i].file_name().unwrap_or_default().to_string_lossy()))).collect()
}

/// Volume de uma faixa inteira, 20 pontos por segundo.
fn onda_de(s: &Som) -> Vec<f32> {
    let mut b = [[0f32; 2]; 2400];
    (0..s.quadros).step_by(2400).map(|q| {
        s.le(q, &mut b);
        b.iter().fold(0f32, |m, x| m.max(x[0].abs()).max(x[1].abs()))
    }).collect()
}

/// O que a faixa guia fala. `None` = a música não tem guia.
fn ouve(abre: &dyn Fn(&FaixaInfo) -> R<Som>, f: &Ficha) -> R<Option<(Vec<Parte>, usize)>> {
    let Some(g) = f.faixas.iter().find(|x| x.guia.unwrap_or_else(|| e_guia(&x.nome))) else { return Ok(None) };
    Ok(Some(crate::escuta::da_faixa(&abre(g)?, f)))
}

/// "Click 68bpm" diz 68.
fn bpm_no_nome(n: &str) -> Option<f64> {
    let n = n.to_lowercase();
    let antes = n[..n.find("bpm")?].trim_end();
    let i = antes.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + antes[i..].chars().next().map_or(1, char::len_utf8));
    antes[i..].parse().ok().filter(|b| (30.0..=300.0).contains(b))
}

/// Capa do álbum junto das faixas (ou na pasta de cima, se as faixas estão em "MultiTracks").
fn acha_capa(pasta: &Path) -> Option<PathBuf> {
    let imagens = |p: &Path| -> Vec<PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|x| x.path()).filter(|x| {
            matches!(x.extension().map(|s| s.to_string_lossy().to_lowercase()).as_deref(), Some("jpg" | "jpeg" | "png" | "webp"))
                && !x.file_name().unwrap_or_default().to_string_lossy().starts_with('.')
                && x.metadata().is_ok_and(|m| m.is_file() && m.len() < 6 << 20)
        }).collect();
        v.sort();
        v
    };
    let mut v = imagens(pasta);
    if crate::projeto::generica(&pasta.file_name()?.to_string_lossy()) {
        v.extend(pasta.parent().map(imagens).unwrap_or_default());
    }
    let certo = |p: &PathBuf| {
        let n = crate::projeto::sem_acento(&p.file_stem().unwrap_or_default().to_string_lossy());
        ["album", "capa", "cover", "folder", "front", "artwork"].iter().any(|x| n.contains(x))
    };
    v.iter().find(|p| certo(p)).or(if v.len() == 1 { v.first() } else { None }).cloned()
}

/// Pasta deixada por uma importação interrompida: só áudio convertido, sem a ficha.
#[cfg(windows)]
pub fn lixeira(p: &Path) -> R<()> {
    #[cfg(test)]
    if let Some(l) = p.ancestors().map(|a| a.join("lixeira_de_teste")).find(|l| l.is_dir()) {
        return std::fs::rename(p, l.join(p.file_name().unwrap_or_default())).map_err(e);
    }
    #[cfg(test)]
    if p.join("sem_lixeira").exists() {
        return Err("teste".into());
    }
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::*;
    let de: Vec<u16> = p.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).chain([0, 0]).collect();
    // o Windows só pergunta se a música não couber na Lixeira e for sumir de vez
    let mut o = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: de.as_ptr(), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING) as u16, ..Default::default() };
    let r = unsafe { SHFileOperationW(&mut o) };
    if r != 0 || o.fAnyOperationsAborted != 0 || p.exists() { Err(format!("O Windows não deixou apagar a música ({r})")) } else { Ok(()) }
}
#[cfg(not(windows))]
pub fn lixeira(p: &Path) -> R<()> {
    #[cfg(test)]
    if let Some(l) = p.ancestors().map(|a| a.join("lixeira_de_teste")).find(|l| l.is_dir()) {
        return std::fs::rename(p, l.join(p.file_name().unwrap_or_default())).map_err(e);
    }
    #[cfg(test)]
    if p.join("sem_lixeira").exists() {
        return Err("teste".into());
    }
    // nunca apaga de vez: a tela promete a Lixeira
    let r = std::process::Command::new("gio").arg("trash").arg("--").arg(p).output().map_err(|x| format!("Não consegui usar a Lixeira: {x}"))?;
    if !r.status.success() || p.exists() { Err(format!("Não consegui mandar para a Lixeira: {}", String::from_utf8_lossy(&r.stderr).trim())) } else { Ok(()) }
}

pub fn so_resto(p: &Path) -> bool {
    std::fs::read_dir(p).is_ok_and(|d| d.flatten().all(|x| x.path().extension().is_some_and(|e| e == "pcm")))
}

/// Janela em que os ataques são procurados: 5 ms.
const H: usize = 240;
/// Os ataques da bateria (ou de tudo, se não houver bateria), com a força de cada um, em janelas de `H`.
fn batidas(faixas: &[Faixa], f: &Ficha) -> Option<Vec<f32>> {
    let toca = |i: usize| !e_guia(&f.faixas[i].nome);
    let ritmo = |i: usize| {
        let n = f.faixas[i].nome.to_lowercase();
        ["bat", "drum", "bumbo", "kick", "caixa", "snare", "perc", "loop", "chimbal", "hat"].iter().any(|x| n.contains(x))
    };
    let mut usa: Vec<usize> = (0..faixas.len()).filter(|&i| toca(i) && ritmo(i)).collect();
    if usa.is_empty() {
        usa = (0..faixas.len()).filter(|&i| toca(i)).collect();
    }
    let n = usa.iter().map(|&i| faixas[i].quadros as usize / H).max()?;
    let mut o = vec![0f32; n];
    for i in usa {
        let fx = &faixas[i];
        let (mut ant, mut e0) = (0f32, None);
        let mut en: Vec<f32> = Vec::with_capacity(n);
        let mut b = [[0f32; 2]; H];
        for q in 0..fx.quadros / H as i64 {
            let mut s = 0f32;
            fx.som.le(q * H as i64, &mut b);
            for [x, _] in b {
                s += (x - ant) * (x - ant);
                ant = x;
            }
            en.push((s / H as f32 + 1e-9).log10());
        }
        let mx = en.iter().cloned().fold(-9f32, f32::max);
        let (desl, de, ate) = f.faixas[i].trecho(f.veloc, fx.quadros);
        for (k, v) in en.iter().enumerate() {
            let sobe = v - e0.replace(*v).unwrap_or(*v);
            let q = (k * H) as i64;
            if sobe > 0.15 && *v > mx - 3.0 && (de..ate).contains(&q) && q + desl >= 0 {
                let k = ((q + desl) as f64 / H as f64).round() as usize;
                if k >= o.len() {
                    o.resize(k + 1, 0.0);
                }
                o[k] += sobe;
            }
        }
    }
    Some(o)
}
/// Os mesmos ataques em amostras, para o Tap tempo.
pub fn ataques_da_musica(faixas: &[Faixa], f: &Ficha) -> Vec<(f64, f64)> {
    batidas(faixas, f).unwrap_or_default().iter().enumerate().filter(|x| *x.1 > 0.0).map(|(k, v)| ((k * H) as f64, *v as f64)).collect()
}

/// Descobre o andamento pelos ataques da bateria. Com `fixo`, mantém o BPM informado e só encontra onde os tempos caem.
pub fn acha_tempo(faixas: &[Faixa], f: &Ficha, fixo: Option<f64>) -> Option<Click> {
    let o = batidas(faixas, f)?;
    let n = o.len();
    let pts: Vec<(f64, f64)> = o.iter().enumerate().filter(|x| *x.1 > 0.0).map(|(k, v)| (k as f64, *v as f64)).collect();
    let soma: f64 = pts.iter().map(|p| p.1).sum();
    if pts.len() < 32 {
        return None;
    }
    let por_min = SR * 60.0 / H as f64;
    let roda = |bpm: f64| {
        let w = -std::f64::consts::TAU * bpm / por_min;
        let (re, im) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.1 * (w * p.0).cos(), a.1 + p.1 * (w * p.0).sin()));
        (re / soma, im / soma)
    };
    let forca = |bpm: f64| roda(bpm).0.hypot(roda(bpm).1);
    let bpm = match fixo {
        Some(b) => b,
        None => {
            // o andamento é o que junta batida, meia batida e quarto de batida
            let nota = |b: f64| forca(b) + forca(b * 2.0) + 0.5 * forca(b * 4.0);
            let passo = 6.0 / (n as f64 / por_min).max(0.5) * 0.02;
            let mut v: Vec<(f64, f64)> = (0..).map(|k| 70.0 + k as f64 * passo).take_while(|b| *b < 160.0).map(|b| (nota(b), b)).collect();
            v.sort_by(|a, b| b.0.total_cmp(&a.0));
            let (m, b0) = v[0];
            let media = v.iter().map(|x| x.0).sum::<f64>() / v.len() as f64;
            if m < media * 3.0 {
                return None;
            }
            let b = (-50..=50).map(|k| b0 + k as f64 * passo / 50.0).map(|b| (nota(b), b)).max_by(|a, b| a.0.total_cmp(&b.0))?.1;
            // quase inteiro: música feita com click é inteira
            if (b - b.round()).abs() < 0.06 && nota(b.round()) > m * 0.93 { b.round() } else { (b * 100.0).round() / 100.0 }
        }
    };
    // onde caem os tempos: a fase da meia batida é firme; escolhe entre tempo e contratempo
    let passo = por_min / bpm;
    let (re, im) = roda(bpm * 2.0);
    let meia = (-im.atan2(re) / std::f64::consts::TAU).rem_euclid(1.0) * passo / 2.0;
    let peso = |f0: f64| pts.iter().filter(|p| { let d = (p.0 - f0).rem_euclid(passo); d.min(passo - d) < 6.0 }).map(|p| p.1).sum::<f64>();
    let zero = meia.min(passo / 2.0 - meia) * (H as f64 / SR) < 0.03;
    // quem exporta as faixas do estúdio começa no compasso 1
    let fase = if zero { 0.0 } else if peso(meia) >= peso(meia + passo / 2.0) { meia } else { meia + passo / 2.0 };
    Some(Click { bpm, tempos: f.tempos.max(2), inicio: fase * H as f64 })
}

/// Grava num arquivo ao lado e troca no fim, para não perder nada se faltar luz.
pub fn grava(p: &Path, b: &[u8]) -> R<()> {
    let t = p.with_extension("novo");
    let mut a = File::create(&t).map_err(e)?;
    a.write_all(b).and_then(|_| a.sync_all()).map_err(e)?;
    drop(a);
    std::fs::rename(&t, p).map_err(e)
}

pub fn e_audio(x: &Path) -> bool {
    matches!(x.extension().map(|s| s.to_string_lossy().to_lowercase()).as_deref(), Some("wav" | "mp3" | "m4a" | "aac" | "flac" | "ogg" | "aif" | "aiff"))
}
pub fn audios(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|x| x.path())
        .filter(|x| x.is_file() && !x.file_name().unwrap_or_default().to_string_lossy().starts_with('.'))
        .filter(|x| e_audio(x))
        .collect();
    v.sort_by_key(|x| x.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
    v
}

pub fn e_click(n: &str) -> bool {
    let n = n.to_lowercase();
    ["click", "clique", "metron", "metrôn"].iter().any(|x| n.contains(x)) || n.split(|c: char| !c.is_alphanumeric()).any(|p| p == "clk" || p == "clic")
}
pub fn e_guia(n: &str) -> bool {
    n.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|p| matches!(p, "guia" | "guias" | "guide" | "guides" | "cue" | "cues"))
}

/// Faixa sem nota definida: mudar o tom só estragaria.
pub fn sem_nota(n: &str) -> bool {
    let n = crate::projeto::sem_acento(n);
    e_click(&n) || e_guia(&n) || n.split(|c: char| !c.is_alphanumeric()).any(|p| ["bat", "bateria", "drum", "drums", "perc", "percussao", "percussion", "kick", "bumbo", "snare", "caixa", "hat", "hats", "hihat", "chimbal", "tom", "toms", "tons", "overhead", "overheads", "oh", "cymbal", "cymbals", "pratos", "shaker", "claps", "clap", "palmas"].contains(&p.trim_end_matches(|c: char| c.is_ascii_digit())))
}

/// O nome da faixa, tirado do arquivo: "03 - Baixo.wav" é "Baixo".
fn nome_de(a: &Path) -> String {
    let cru = a.file_stem().unwrap_or_default().to_string_lossy().to_string();
    let limpo = cru.trim_start_matches(|c: char| c.is_ascii_digit() || " .-_".contains(c)).trim();
    if limpo.is_empty() { cru.clone() } else { limpo.to_string() }
}

fn uma_faixa(a: &Path, destino: &Path, i: usize) -> R<(FaixaInfo, Vec<f32>, Option<Click>)> {
    let nome = nome_de(a);
    let (e_click, guia) = (e_click(&nome), e_guia(&nome));
    let arq = format!("{:02}.pcm", i + 1);
    let caminho = destino.join(&arq);
    let mut w = BufWriter::with_capacity(1 << 18, File::create(&caminho).map_err(e)?);
    // em pedaços: a faixa inteira na memória não cabe em computador fraco
    let (mut iguais, mut picos, mut pico, mut no_pico, mut total) = (true, Vec::<f32>::new(), 0f32, 0usize, 0usize);
    let mut mono = vec![]; // só a faixa de click precisa ser olhada inteira
    let mut canais = decodifica_em(a, &mut |ch, d| {
        for q in d.chunks_exact(ch) {
            iguais &= ch == 2 && (q[0] - q[1]).abs() < 2e-5;
            for v in q {
                pico = pico.max(v.abs());
                w.write_all(&quantiza(*v)).map_err(e)?;
            }
            no_pico += 1;
            if no_pico == 2400 {
                picos.push(std::mem::take(&mut pico));
                no_pico = 0;
            }
        }
        if e_click {
            mono.extend(d.chunks_exact(ch).map(|q| q[0]));
        }
        total += d.len() / ch;
        Ok(())
    })?;
    if no_pico > 0 {
        picos.push(pico);
    }
    w.flush().map_err(e)?;
    drop(w);
    // estéreo com os dois lados iguais vira mono: metade do disco e do trabalho
    if canais == 2 && iguais && total > 0 {
        so_esquerda(&caminho)?;
        canais = 1;
    }
    let achado = if e_click { acha_click(&mono) } else { None };
    let nome = if guia { "Guia".into() } else { nome };
    let info = FaixaInfo { nome, arq, canais, quadros: total as i64, fones: e_click || guia, vol: 0.8, ganho: 0.0, mudo: false, fixa: None, lado: 0.0, guia: Some(guia), corte: None, origem: None };
    Ok((info, picos, achado))
}

pub fn quantiza(v: f32) -> [u8; 2] {
    ((v.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()
}

/// Regrava um arquivo estéreo só com o lado esquerdo.
fn so_esquerda(p: &Path) -> R<()> {
    use std::io::Read;
    let t = p.with_extension("mono");
    let mut le = File::open(p).map_err(e)?;
    let mut w = BufWriter::with_capacity(1 << 18, File::create(&t).map_err(e)?);
    let mut falta = le.metadata().map_err(e)?.len() as usize;
    let mut b = vec![0u8; 1 << 18];
    while falta > 0 {
        let n = falta.min(b.len());
        le.read_exact(&mut b[..n]).map_err(e)?;
        for q in b[..n].chunks_exact(4) {
            w.write_all(&q[..2]).map_err(e)?;
        }
        falta -= n;
    }
    w.flush().map_err(e)?;
    drop((w, le));
    std::fs::rename(&t, p).map_err(e)
}

/// Quem recebe o som em pedaços: (canais, amostras entrelaçadas em 48 kHz).
type Recebe<'a> = &'a mut dyn FnMut(usize, &[f32]) -> R<()>;

/// Lê qualquer formato e entrega inteiro em 48 kHz, 1 ou 2 canais entrelaçados.
pub fn decodifica(a: &Path) -> R<(usize, Vec<f32>)> {
    let mut o = vec![];
    let ch = decodifica_em(a, &mut |_, d| {
        o.extend_from_slice(d);
        Ok(())
    })?;
    Ok((ch, o))
}

/// Só até tantos segundos: um arquivo de horas não enche a memória.
pub fn decodifica_ate(a: &Path, segundos: usize) -> R<(usize, Vec<f32>)> {
    let mut o = vec![];
    const CHEGA: &str = "chega";
    let mut canais = 1;
    let r = decodifica_em(a, &mut |ch, d| {
        canais = ch;
        o.extend_from_slice(d);
        if o.len() / ch >= segundos * SR as usize { Err(CHEGA.into()) } else { Ok(()) }
    });
    match r {
        Err(e) if e != CHEGA => Err(e),
        _ if o.is_empty() => Err("Não achei som nesse arquivo".into()),
        _ => Ok((canais, o)),
    }
}

/// O mesmo, em pedaços.
fn decodifica_em(a: &Path, sai: Recebe) -> R<usize> {
    let mut h = Hint::new();
    if let Some(x) = a.extension() {
        h.with_extension(&x.to_string_lossy());
    }
    let mss = MediaSourceStream::new(Box::new(File::open(a).map_err(e)?), Default::default());
    // M4A traz um começo de enchimento que não faz parte da música (uns 23 ms)
    let mut pula = 0;
    if a.extension().is_some_and(|x| x.eq_ignore_ascii_case("m4a")) {
        let s = std::fs::read(a).ok().and_then(|b| sobra_m4a(&b)).unwrap_or(0.0);
        pula = (s * SR).round() as usize;
    }
    fluxo_em(mss, h, &mut |ch, d| {
        let n = pula.min(d.len() / ch);
        pula -= n;
        sai(ch, &d[n * ch..])
    })
}

/// Partes de dentro de um bloco MP4: (tipo, conteúdo).
fn atomos(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let (mut v, mut i) = (vec![], 0usize);
    while let Some(c) = b.get(i..i + 8) {
        let (mut t, mut cab) = (u32::from_be_bytes(c[..4].try_into().unwrap()) as usize, 8usize);
        if t == 1 {
            let Some(g) = b.get(i + 8..i + 16) else { break };
            (t, cab) = (u64::from_be_bytes(g.try_into().unwrap()) as usize, 16);
        } else if t == 0 {
            t = b.len() - i;
        }
        if t < cab {
            break;
        }
        let Some(x) = i.checked_add(t).and_then(|f| b.get(i + cab..f)) else { break };
        v.push((&b[i + 4..i + 8], x));
        i += t;
    }
    v
}

/// Segundos de enchimento no começo de um M4A, pela lista de edição ou pela marca do iTunes.
fn sobra_m4a(b: &[u8]) -> Option<f64> {
    let filho = |b, n: &[u8]| atomos(b).into_iter().find(|x| x.0 == n).map(|x| x.1);
    let n32 = |b: &[u8], i: usize| b.get(i..i + 4).map(|x| u32::from_be_bytes(x.try_into().unwrap()));
    let moov = filho(b, b"moov")?;
    let trilha = atomos(moov).into_iter().filter(|x| x.0 == b"trak").map(|x| x.1).find(|t| {
        filho(t, b"mdia").and_then(|m| filho(m, b"hdlr")).and_then(|h| h.get(8..12)) == Some(b"soun")
    })?;
    let mdhd = filho(filho(trilha, b"mdia")?, b"mdhd")?;
    let escala = n32(mdhd, if mdhd.first() == Some(&1) { 20 } else { 12 })? as f64;
    if let Some(l) = filho(trilha, b"edts").and_then(|x| filho(x, b"elst")) {
        let v1 = l.first() == Some(&1);
        for k in 0..n32(l, 4)?.min(8) as usize {
            let ini = if v1 { i64::from_be_bytes(l.get(8 + k * 20 + 8..8 + k * 20 + 16)?.try_into().ok()?) } else { n32(l, 8 + k * 12 + 4)? as i32 as i64 };
            if ini > 0 && (ini as f64) < escala {
                return Some(ini as f64 / escala);
            }
        }
    }
    let i = moov.windows(8).position(|w| w == b"iTunSMPB")?;
    let t = String::from_utf8_lossy(moov.get(i + 8..(i + 120).min(moov.len()))?).to_string();
    let q = i64::from_str_radix(t[t.find(" 00000000 ")? + 10..].split(' ').next()?, 16).ok()?;
    (q > 0 && (q as f64) < escala).then_some(q as f64 / escala)
}

pub fn decodifica_fluxo(mss: MediaSourceStream, h: Hint) -> R<(usize, Vec<f32>)> {
    let mut o = vec![];
    let ch = fluxo_em(mss, h, &mut |_, d| {
        o.extend_from_slice(d);
        Ok(())
    })?;
    Ok((ch, o))
}

fn fluxo_em(mss: MediaSourceStream, h: Hint, sai: Recebe) -> R<usize> {
    let fo = FormatOptions { enable_gapless: true, ..Default::default() };
    let mut fmt = symphonia::default::get_probe().format(&h, mss, &fo, &MetadataOptions::default()).map_err(e)?.format;
    let tr = fmt.default_track().ok_or("sem áudio")?;
    let id = tr.id;
    let mut dec = symphonia::default::get_codecs().make(&tr.codec_params, &DecoderOptions::default()).map_err(e)?;
    let (mut o, mut sr, mut ch) = (Vec::<f32>::new(), 0u32, 1usize);
    let mut rea = None;
    loop {
        let pk = match fmt.next_packet() {
            Ok(p) => p,
            Err(SErro::IoError(x)) if x.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(x) => return Err(e(x)),
        };
        if pk.track_id() != id {
            continue;
        }
        let b = match dec.decode(&pk) {
            Ok(b) => b,
            Err(SErro::DecodeError(_)) => continue,
            Err(x) => return Err(e(x)),
        };
        let spec = *b.spec();
        let c = spec.channels.count().max(1);
        if sr == 0 {
            sr = spec.rate;
            ch = c.min(2);
            if sr as f64 != SR {
                rea = Some(Reamostra::novo(sr as usize, ch)?);
            }
        }
        let mut sb = SampleBuffer::<f32>::new(b.capacity() as u64, spec);
        sb.copy_interleaved_ref(b);
        o.clear();
        for q in sb.samples().chunks_exact(c) {
            // arquivo que passa de estéreo para mono no meio repete o lado que tem
            o.extend((0..ch).map(|i| q[i.min(c - 1)]));
        }
        match &mut rea {
            Some(r) => r.poe(&o, sai)?,
            None => sai(ch, &o)?,
        }
    }
    if sr == 0 {
        return Err("arquivo vazio ou formato não suportado".into());
    }
    if let Some(r) = rea {
        r.fim(sai)?;
    }
    Ok(ch)
}

/// Leva o som para 48 kHz conforme ele chega.
struct Reamostra {
    r: rubato::FftFixedIn<f32>,
    ch: usize,
    de: usize,
    ent: Vec<Vec<f32>>,
    /// quadros já postos em `ent`
    n: usize,
    /// quadros recebidos, entregues, e os do atraso do filtro que ainda faltam jogar fora
    veio: usize,
    foi: usize,
    pula: usize,
    o: Vec<f32>,
}
impl Reamostra {
    const BLOCO: usize = 2048;
    fn novo(de: usize, ch: usize) -> R<Self> {
        let r = rubato::FftFixedIn::<f32>::new(de, SR as usize, Self::BLOCO, 2, ch).map_err(e)?;
        Ok(Self { pula: r.output_delay(), r, ch, de, ent: vec![vec![0f32; Self::BLOCO]; ch], n: 0, veio: 0, foi: 0, o: vec![] })
    }
    fn poe(&mut self, d: &[f32], sai: Recebe) -> R<()> {
        for q in d.chunks_exact(self.ch) {
            for (x, v) in self.ent.iter_mut().zip(q) {
                x[self.n] = *v;
            }
            self.n += 1;
            self.veio += 1;
            if self.n == Self::BLOCO {
                self.bloco(usize::MAX, sai)?;
            }
        }
        Ok(())
    }
    /// Converte o bloco cheio e entrega, sem passar de `ate` quadros no total.
    fn bloco(&mut self, ate: usize, sai: Recebe) -> R<()> {
        self.n = 0;
        let s = self.r.process(&self.ent, None).map_err(e)?;
        let fim = s[0].len();
        let ini = self.pula.min(fim);
        self.pula -= ini;
        let fim = fim.min(ini.saturating_add(ate - self.foi));
        self.o.clear();
        for i in ini..fim {
            self.o.extend(s.iter().map(|x| x[i]));
        }
        self.foi += fim - ini;
        sai(self.ch, &self.o)
    }
    fn fim(mut self, sai: Recebe) -> R<()> {
        let quer = (self.veio as f64 * SR / self.de as f64).round() as usize;
        while self.foi < quer {
            // completa com silêncio até sair tudo o que ficou no filtro
            let n = self.n;
            self.ent.iter_mut().for_each(|x| x[n..].fill(0.0));
            self.bloco(quer, sai)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Click {
    pub bpm: f64,
    pub tempos: i64,
    pub inicio: f64,
}

/// Amostra em que cada batida do click começa.
pub fn ataques(mono: &[f32]) -> Option<Vec<usize>> {
    let mx = mono.iter().fold(0f32, |m, v| m.max(v.abs()));
    if mx < 0.01 {
        return None;
    }
    // ataque = passou de 25% do pico depois de pelo menos 60 ms de som baixo
    let (mut on, mut quieto) = (vec![], 100_000usize);
    let mut i = 0;
    while i < mono.len() {
        if mono[i].abs() > mx * 0.25 {
            if quieto > 2880 {
                on.push(i);
            }
            quieto = 0;
        } else {
            quieto += 1;
        }
        i += 1;
    }
    (on.len() >= 8).then_some(on)
}

/// Descobre andamento, compasso e primeiro tempo pelos ataques da faixa de click.
pub fn acha_click(mono: &[f32]) -> Option<Click> {
    let mx = mono.iter().fold(0f32, |m, v| m.max(v.abs()));
    let on = ataques(mono)?;
    let mut iv: Vec<f64> = on.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    iv.sort_by(f64::total_cmp);
    let med = iv[iv.len() / 2];
    // reta pelos ataques que caem na grade: acerta o andamento com muitas casas
    let (mut k, mut pts) = (0f64, vec![(0f64, on[0] as f64)]);
    for w in on.windows(2) {
        let n = (w[1] - w[0]) as f64 / med;
        if (n - n.round()).abs() > 0.12 {
            continue;
        }
        k += n.round();
        pts.push((k, w[1] as f64));
    }
    if (pts.len() as f64) < on.len() as f64 * 0.8 {
        return None; // andamento varia: melhor o músico informar
    }
    let n = pts.len() as f64;
    let (sx, sy) = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
    let (mxk, my) = (sx / n, sy / n);
    let (a, b) = pts.iter().fold((0.0, 0.0), |s, p| (s.0 + (p.0 - mxk) * (p.1 - my), s.1 + (p.0 - mxk).powi(2)));
    let passo = a / b;
    let zero = my - passo * mxk;
    if pts.iter().any(|p| (p.1 - (zero + passo * p.0)).abs() > passo * 0.12) {
        return None;
    }
    // timbre de cada ataque (cruzamentos por zero e força) para achar o tempo 1
    let marca: Vec<(i64, f64)> = pts
        .iter()
        .map(|p| {
            let s = &mono[p.1 as usize..(p.1 as usize + 960).min(mono.len())];
            let cz = s.windows(2).filter(|w| w[0].signum() != w[1].signum()).count() as f64;
            let pk = s.iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
            (p.0 as i64, cz / 100.0 + pk / mx as f64)
        })
        .collect();
    let (mut melhor, mut tempos, mut fase) = (0.08, 4i64, 0i64);
    for t in [4i64, 3, 6, 2] {
        for f0 in 0..t {
            let (mut s1, mut n1, mut s2, mut n2) = (0.0, 0.0, 0.0, 0.0);
            for (k, v) in &marca {
                if k.rem_euclid(t) == f0 {
                    s1 += v;
                    n1 += 1.0
                } else {
                    s2 += v;
                    n2 += 1.0
                }
            }
            let dif = (s1 / f64::max(n1, 1.0) - s2 / f64::max(n2, 1.0)).abs();
            if dif > melhor * 1.15 {
                (melhor, tempos, fase) = (dif, t, f0);
            }
        }
    }
    let bpm = SR * 60.0 / passo;
    let bpm = if (bpm - bpm.round()).abs() < 0.03 { bpm.round() } else { (bpm * 1000.0).round() / 1000.0 };
    let mut inicio = zero + fase as f64 * passo;
    if inicio < 0.0 && inicio > -480.0 {
        inicio = 0.0;
    }
    Some(Click { bpm, tempos, inicio })
}

#[cfg(test)]
mod teste {
    use super::*;
    fn a(n: &[u8], c: &[u8]) -> Vec<u8> {
        [&(c.len() as u32 + 8).to_be_bytes()[..], n, c].concat()
    }
    fn m4a(edts: &[u8], resto: &[u8]) -> Vec<u8> {
        let mdhd = a(b"mdhd", &[[0u8; 12].as_slice(), &44100u32.to_be_bytes(), &[0; 8]].concat());
        let hdlr = a(b"hdlr", &[[0u8; 8].as_slice(), b"soun", &[0; 12]].concat());
        a(b"moov", &[a(b"trak", &[edts, &a(b"mdia", &[mdhd, hdlr].concat())].concat()), resto.to_vec()].concat())
    }
    #[test]
    fn andamento_no_nome_do_arquivo() {
        assert_eq!(bpm_no_nome("Click 68bpm"), Some(68.0));
        assert_eq!(bpm_no_nome("Música - 145Bpm"), Some(145.0));
        assert_eq!(bpm_no_nome("Click 72 BPM"), Some(72.0));
        assert_eq!(bpm_no_nome("Refrão bpm"), None);
        assert_eq!(bpm_no_nome("Bass"), None);
    }
    #[test]
    fn m4a_sem_enchimento() {
        let l = [0u32, 1, 40000, 1024, 65536].map(u32::to_be_bytes).concat();
        assert_eq!(sobra_m4a(&m4a(&a(b"edts", &a(b"elst", &l)), &[])), Some(1024.0 / 44100.0));
        let it = b"iTunSMPB\0\0\0\x84data\0\0\0\x01\0\0\0\0 00000000 00000840 000001CA 00000000003F31F6";
        assert_eq!(sobra_m4a(&m4a(&[], it)), Some(2112.0 / 44100.0));
        assert_eq!(sobra_m4a(&m4a(&[], &[])), None);
        assert_eq!(sobra_m4a(b"\0\0\0\x04lixo"), None);
    }
    /// Importar em pedaços tem que dar o mesmo som que converter tudo de uma vez.
    #[test]
    fn reamostra_em_pedacos_igual_ao_inteiro() {
        for (de, total, ch) in [(44100usize, 100_001usize, 2usize), (44100, 2048, 1), (96000, 50_000, 2), (22050, 700, 1)] {
            let d: Vec<f32> = (0..total * ch).map(|i| ((i * i) as f32 * 0.00013).sin() * 0.7).collect();
            let quer = (total as f64 * SR / de as f64).round() as usize;
            let mut r = rubato::FftFixedIn::<f32>::new(de, SR as usize, 2048, 2, ch).unwrap();
            let atraso = r.output_delay();
            let (mut certo, mut p) = (vec![], 0);
            while certo.len() / ch < quer + atraso {
                let ent: Vec<Vec<f32>> = (0..ch).map(|c| (0..2048).map(|i| d.get((p + i) * ch + c).copied().unwrap_or(0.0)).collect()).collect();
                p += 2048;
                let s = r.process(&ent, None).unwrap();
                (0..s[0].len()).for_each(|i| certo.extend(s.iter().map(|x| x[i])));
            }
            certo.drain(..atraso * ch);
            certo.truncate(quer * ch);
            let mut o = vec![];
            let mut sai = |_: usize, x: &[f32]| { o.extend_from_slice(x); Ok(()) };
            let mut x = Reamostra::novo(de, ch).unwrap();
            for q in d.chunks(577 * ch) {
                x.poe(q, &mut sai).unwrap();
            }
            x.fim(&mut sai).unwrap();
            assert_eq!(o.len(), certo.len(), "{de} {total}");
            assert!(o == certo, "{de} {total}: o som mudou");
        }
    }
    #[test]
    fn estereo_igual_vira_mono_no_disco() {
        let p = std::env::temp_dir().join(format!("multitrack-mono-{}.pcm", std::process::id()));
        let n = 170_001;
        std::fs::write(&p, (0..n).flat_map(|i| [(i as i16).to_le_bytes(), 7i16.to_le_bytes()].concat()).collect::<Vec<u8>>()).unwrap();
        so_esquerda(&p).unwrap();
        let b = std::fs::read(&p).unwrap();
        std::fs::remove_file(&p).unwrap();
        assert!(b == (0..n).flat_map(|i| (i as i16).to_le_bytes()).collect::<Vec<u8>>());
    }
    /// Importa a pasta MULTITRACK_DE para MULTITRACK_PARA, para comparar versões e medir a memória.
    #[test]
    #[ignore]
    fn importa_de_verdade() {
        let v = |n: &str| PathBuf::from(std::env::var_os(n).expect(n));
        let ini = std::time::Instant::now();
        let f = Biblioteca::nova(v("MULTITRACK_PARA")).unwrap().importa(&v("MULTITRACK_DE"), &|_| {}).unwrap();
        println!("{} faixas em {:.1} s, {} BPM, {} partes", f[0].faixas.len(), ini.elapsed().as_secs_f64(), f[0].bpm, f[0].partes.len());
    }
}
