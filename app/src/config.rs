//! Configuração de uma música num arquivo: partes, guias, cifra e letra, sem o áudio.
//! O arquivo leva uma impressão da gravação (tamanho das faixas e desenho da onda) para achar a música em outro computador.
//! Todos os tempos ficam na velocidade original.

use crate::biblioteca::{Corte, Ficha, Guia, Letra, Parte, R};
use crate::cifra::{self, Cifra};
use crate::motor::SR;
use crate::pasta::sem_lixo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// muda quando um programa antigo não souber mais ler o arquivo
pub const FORMATO: u64 = 1;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FaixaDe {
    pub nome: String,
    pub quadros: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corte: Option<Corte>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub nome: String,
    pub duracao: i64,
    pub faixas: Vec<FaixaDe>,
    /// desenho da onda, 10 pontos por segundo, em hexadecimal
    #[serde(default)]
    pub onda: String,
    #[serde(default)]
    pub tom: String,
    #[serde(default)]
    pub bpm: f64,
    #[serde(default)]
    pub tempos: i64,
    #[serde(default)]
    pub den: i64,
    #[serde(default)]
    pub varia: bool,
    #[serde(default)]
    pub inicio: f64,
    #[serde(default)]
    pub partes: Vec<Parte>,
    #[serde(default)]
    pub ordem: Vec<usize>,
    #[serde(default)]
    pub guias: Vec<Guia>,
    #[serde(default)]
    pub guia_app: bool,
    #[serde(default, rename = "clickPasso", skip_serializing_if = "crate::biblioteca::e_zero")]
    pub click_passo: f64,
    #[serde(default)]
    pub cifra: Cifra,
    #[serde(default, rename = "cifraNome", skip_serializing_if = "String::is_empty")]
    pub cifra_nome: String,
    #[serde(default, rename = "cifrasOutras", skip_serializing_if = "Vec::is_empty")]
    pub outras: Vec<cifra::Outra>,
    #[serde(default)]
    pub letra: Letra,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Quais {
    pub partes: bool,
    pub guias: bool,
    pub cifra: bool,
    pub letra: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub enum Nivel {
    /// só o texto da cifra serve
    Outra,
    /// quase certo que é a mesma gravação: vale conferir tocando
    Parecida,
    Igual,
}
impl Nivel {
    pub fn nome(self) -> &'static str {
        match self {
            Nivel::Outra => "outra",
            Nivel::Parecida => "parecida",
            Nivel::Igual => "igual",
        }
    }
}

fn vezes(q: i64, r: f64) -> i64 {
    (q as f64 * r).round() as i64
}
fn dez_por_segundo(p: &[u8]) -> Vec<u8> {
    p.chunks(2).map(|x| (x.iter().map(|v| *v as u32).sum::<u32>() / x.len() as u32) as u8).collect()
}
fn para_hex(p: &[u8]) -> String {
    p.iter().map(|v| format!("{v:02x}")).collect()
}
fn de_hex(s: &str) -> Vec<u8> {
    s.as_bytes().chunks_exact(2).filter_map(|x| u8::from_str_radix(std::str::from_utf8(x).ok()?, 16).ok()).collect()
}

pub fn tira(f: &Ficha) -> Item {
    let v = f.veloc;
    let mut i = Item {
        nome: f.nome.clone(),
        duracao: vezes(f.duracao, v),
        faixas: f.faixas.iter().map(|x| FaixaDe { nome: x.nome.clone(), quadros: x.quadros, corte: x.corte }).collect(),
        onda: para_hex(&dez_por_segundo(&f.picos)),
        tom: if f.tom_incerto { String::new() } else { f.tom.clone() },
        bpm: f.bpm / v,
        tempos: f.tempos,
        den: f.den,
        varia: f.varia,
        inicio: f.inicio * v,
        partes: f.partes.clone(),
        ordem: f.ordem.clone(),
        guias: f.guias.clone(),
        guia_app: f.guia_app,
        click_passo: f.click_passo,
        cifra: f.cifra.clone(),
        cifra_nome: f.cifra_nome.clone(),
        outras: f.outras.iter().filter(|o| !o.cifra.texto.trim().is_empty()).map(|o| cifra::Outra { antes: None, ..o.clone() }).collect(),
        letra: f.letra.clone(),
    };
    i.escala(v);
    i
}

impl Item {
    fn cifras(&mut self) -> impl Iterator<Item = &mut Cifra> {
        std::iter::once(&mut self.cifra).chain(self.outras.iter_mut().map(|o| &mut o.cifra))
    }
    fn escala(&mut self, r: f64) {
        self.partes.iter_mut().for_each(|x| x.ini = vezes(x.ini, r));
        self.guias.iter_mut().for_each(|x| x.ini = vezes(x.ini, r));
        self.letra.marcas.iter_mut().for_each(|x| x.ini = vezes(x.ini, r));
        self.cifras().flat_map(|c| &mut c.marcas).for_each(|x| x.ini = vezes(x.ini, r));
    }
    /// O que este arquivo tem para dar.
    pub fn tem(&self) -> Quais {
        Quais { partes: !self.partes.is_empty(), guias: !self.guias.is_empty() || self.guia_app || self.click_passo > 0.0, cifra: !self.cifra.texto.trim().is_empty() || self.outras.iter().any(|o| !o.cifra.texto.trim().is_empty()), letra: !self.letra.id.is_empty() }
    }
    pub fn vazio(&self) -> bool {
        self.tem() == Quais::default()
    }
    /// O arquivo pode ter sido mexido à mão: nada fora do normal entra na música.
    pub fn confere(&mut self) -> R<()> {
        let ruim = || "Esse arquivo de configuração está estragado".to_string();
        let certo = self.bpm == 0.0 || (13.0..=670.0).contains(&self.bpm);
        if !certo || !self.inicio.is_finite() || self.partes.len() > 500 || self.guias.len() > 2000 || self.letra.marcas.len() > 5000 || self.letra.slides.len() > 2000 || self.faixas.len() > 500 || self.onda.len() > 200_000 {
            return Err(ruim());
        }
        self.nome = self.nome.trim().chars().take(80).collect();
        let curto = |s: &mut String| *s = s.trim().chars().take(40).collect();
        self.partes.iter_mut().for_each(|p| curto(&mut p.nome));
        self.guias.iter_mut().for_each(|g| curto(&mut g.voz));
        if self.partes.iter().any(|p| p.nome.is_empty()) {
            return Err(ruim());
        }
        (self.tempos, self.den) = (self.tempos.clamp(1, 12), if self.den == 8 { 8 } else { 4 });
        self.tom = crate::projeto::tom(&self.tom).unwrap_or_default();
        if !crate::motor::PASSOS.contains(&self.click_passo) {
            self.click_passo = 0.0;
        }
        if self.outras.len() >= cifra::QUANTAS {
            return Err(ruim());
        }
        self.cifra_nome = cifra::nome_certo(&self.cifra_nome);
        for o in &mut self.outras {
            (o.nome, o.antes) = (cifra::nome_certo(&o.nome), None);
            if o.nome.is_empty() {
                return Err(ruim());
            }
        }
        for c in self.cifras() {
            c.texto = cifra::limpa(&c.texto);
            if c.texto.len() > cifra::MAIOR || c.capo > 11 {
                return Err(ruim());
            }
            c.tom = crate::projeto::tom(&c.tom).unwrap_or_default();
            let certas: std::collections::HashSet<usize> = cifra::le(&c.texto).linhas.iter().map(|l| l.i).collect();
            c.marcas.retain(|m| certas.contains(&m.linha));
            c.marcas.sort_by_key(|m| m.ini);
            c.marcas.truncate(5000);
            c.trechos.iter_mut().for_each(|t| curto(&mut t.parte));
            c.trechos.retain(|t| certas.contains(&t.linha));
            c.trechos.truncate(200);
        }
        self.partes.sort_by_key(|x| x.ini);
        self.guias.sort_by_key(|x| x.ini);
        self.letra.marcas.sort_by_key(|x| x.ini);
        let n = self.partes.len();
        // pode haver um "Início" sem marca antes da primeira parte
        if self.ordem.len() > 1000 || self.ordem.iter().any(|x| *x > n) {
            self.ordem.clear();
        }
        Ok(())
    }
}

/// Semelhança de duas ondas, de -1 a 1, deixando uma andar até 0,2 s: mp3 e wav não começam no mesmo ponto.
fn semelhanca(a: &[u8], b: &[u8]) -> f32 {
    // média de meio segundo: o volume geral conta, o detalhe não
    let liso = |p: &[u8]| -> Vec<f32> { p.windows(5).map(|w| w.iter().map(|v| *v as f32).sum::<f32>() / 5.0).collect() };
    let (a, b) = (liso(a), liso(b));
    let conta = |a: &[f32], b: &[f32]| {
        let n = a.len().min(b.len());
        if n < 50 {
            return 0.0;
        }
        let (a, b) = (&a[..n], &b[..n]);
        let (ma, mb) = (a.iter().sum::<f32>() / n as f32, b.iter().sum::<f32>() / n as f32);
        let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
        for (x, y) in a.iter().zip(b) {
            let (x, y) = ((x - ma) as f64, (y - mb) as f64);
            (ab, aa, bb) = (ab + x * y, aa + x * x, bb + y * y);
        }
        if aa * bb > 0.0 { (ab / (aa * bb).sqrt()) as f32 } else { 0.0 }
    };
    (0..=2).flat_map(|k| [conta(a.get(k..).unwrap_or(&[]), &b), conta(&a, b.get(k..).unwrap_or(&[]))]).fold(-1.0, f32::max)
}

/// De 0 a 1, quanto os nomes têm em comum.
pub fn nomes(a: &str, b: &str) -> f32 {
    let (a, mut b) = (sem_lixo(a), sem_lixo(b));
    let total = a.len() + b.len();
    let mut iguais = 0;
    for p in &a {
        if let Some(i) = b.iter().position(|q| cifra::parecida(p, q)) {
            b.remove(i);
            iguais += 1;
        }
    }
    if total == 0 { 0.0 } else { 2.0 * iguais as f32 / total as f32 }
}

/// O arquivo é desta música? A nota desempata: a maior é a melhor.
pub fn compara(i: &Item, f: &Ficha) -> (Nivel, f32) {
    let nome = nomes(&i.nome, &f.nome);
    let perto = (i.duracao - vezes(f.duracao, f.veloc)).abs();
    if i.faixas.is_empty() || f.faixas.is_empty() {
        // música feita do zero não tem som para comparar
        let mesma = i.faixas.is_empty() && f.faixas.is_empty() && nome > 0.99 && perto <= SR as i64;
        return (if mesma { Nivel::Parecida } else { Nivel::Outra }, nome);
    }
    let mut livres: Vec<i64> = f.faixas.iter().map(|x| x.quadros).collect();
    let iguais = i.faixas.iter().filter(|x| livres.iter().position(|q| *q == x.quadros).map(|k| livres.swap_remove(k)).is_some()).count();
    // exatamente do mesmo tamanho, em pelo menos metade das faixas
    let tamanho = iguais * 2 >= i.faixas.len().min(f.faixas.len());
    let onda = semelhanca(&de_hex(&i.onda), &dez_por_segundo(&f.picos));
    let nivel = if (tamanho && onda >= 0.7) || (onda >= 0.95 && perto <= SR as i64) {
        Nivel::Igual
    } else if (tamanho && nome >= 0.5) || (onda >= 0.8 && perto <= 3 * SR as i64) {
        Nivel::Parecida
    } else {
        Nivel::Outra
    };
    (nivel, nome + if nivel == Nivel::Outra { 0.0 } else { onda })
}

/// A música de cada nível e a que o programa sugere.
pub fn acha(i: &Item, todas: &[Ficha]) -> Value {
    let v: Vec<(&Ficha, Nivel, f32)> = todas.iter().map(|f| { let (n, t) = compara(i, f); (f, n, t) }).collect();
    let melhor = v.iter().filter(|x| x.1 > Nivel::Outra || x.2 >= 0.6).max_by(|a, b| (a.1, a.2).partial_cmp(&(b.1, b.2)).unwrap_or(std::cmp::Ordering::Equal));
    json!({
        "nome": i.nome, "tem": i.tem(), "marcada": std::iter::once(&i.cifra).chain(i.outras.iter().map(|o| &o.cifra)).any(|c| c.apertada && !c.marcas.is_empty()), "sugerida": melhor.map(|x| &x.0.id),
        "musicas": v.iter().map(|(f, n, _)| json!({"id": f.id, "nivel": n.nome(), "tem": tira(f).tem()})).collect::<Vec<_>>()
    })
}

/// Põe na ficha o que foi pedido e o arquivo tem. Devolve o que entrou de verdade.
pub fn poe(i: &Item, f: &mut Ficha, pede: Quais) -> Quais {
    let (tem, nivel) = (i.tem(), compara(i, f).0);
    let tempo = nivel > Nivel::Outra; // de outra gravação, os tempos cairiam no lugar errado
    let q = Quais { partes: pede.partes && tem.partes && tempo, guias: pede.guias && tem.guias && tempo, cifra: pede.cifra && tem.cifra, letra: pede.letra && tem.letra && tempo };
    let mut i = i.clone();
    i.escala(1.0 / f.veloc);
    if q.partes {
        let mut usadas = vec![];
        let mut cortes = vec![];
        for x in &i.faixas {
            // primeiro a de mesmo nome e tamanho
            let livre = |k: &usize| !usadas.contains(k) && f.faixas[*k].quadros == x.quadros;
            let Some(k) = (0..f.faixas.len()).filter(livre).min_by_key(|k| f.faixas[*k].nome != x.nome) else { continue };
            usadas.push(k);
            let c = x.corte.unwrap_or(Corte { desl: 0, de: 0, ate: x.quadros });
            // sem o mesmo nome, só mexe se for a faixa certa sem dúvida
            if f.faixas[k].nome == x.nome {
                cortes.push((f.faixas[k].arq.clone(), c));
            }
        }
        f.corta(&cortes);
        (f.bpm, f.tempos, f.den, f.varia, f.inicio) = (i.bpm * f.veloc, i.tempos, i.den, i.varia, i.inicio / f.veloc);
        (f.partes, f.ordem) = (i.partes, i.ordem);
        f.partes.iter_mut().for_each(|x| x.ini = x.ini.clamp(0, f.duracao));
        if !i.tom.is_empty() && (f.tom.is_empty() || f.tom_incerto) {
            (f.tom, f.tom_incerto) = (i.tom, false);
        }
    }
    let d = f.duracao;
    if q.guias {
        (f.guias, f.guia_app) = (i.guias, i.guia_app);
        // arquivo de versão antiga não diz nada do click: fica o que a música já tinha
        if i.click_passo > 0.0 {
            f.poe_click(i.click_passo);
        }
        f.guias.iter_mut().for_each(|x| x.ini = x.ini.clamp(0, d));
    }
    if q.letra {
        f.letra = i.letra;
        f.letra.marcas.iter_mut().for_each(|x| x.ini = x.ini.clamp(0, d));
    }
    if q.cifra {
        let igual = |a: &str, b: &str| !a.is_empty() && crate::projeto::sem_acento(a).eq_ignore_ascii_case(&crate::projeto::sem_acento(b));
        let primeira = (!i.cifra.texto.trim().is_empty()).then_some((i.cifra_nome, i.cifra, true));
        for (nome, mut c, primeira) in primeira.into_iter().chain(i.outras.into_iter().map(|o| (o.nome, o.cifra, false))) {
            if c.texto.trim().is_empty() {
                continue;
            }
            if tempo {
                c.marcas.iter_mut().for_each(|x| x.ini = x.ini.clamp(0, d));
                c.marcas.dedup_by_key(|x| x.ini);
            } else {
                (c.marcas, c.trechos, c.apertada, c.dividida) = (vec![], vec![], false, false);
            }
            // cada uma entra no lugar da que tem o mesmo nome. As que só existem aqui ficam
            let aqui = f.outras.iter().position(|o| igual(&nome, &o.nome));
            let na_primeira = aqui.is_none() && (primeira || igual(&nome, &f.cifra_nome));
            c.versao = f.cifras_mut().map(|c| c.versao).max().unwrap_or(0) + 1;
            let (cifra, antes) = if na_primeira {
                if f.cifra_nome.is_empty() {
                    f.cifra_nome = nome;
                }
                f.cifra_sugere = Some("feita".into());
                (&mut f.cifra, &mut f.cifra_antes)
            } else {
                let k = match aqui {
                    Some(k) => k,
                    None if f.outras.len() + 1 >= cifra::QUANTAS => continue,
                    None => {
                        let qual = f.outras.iter().map(|o| o.qual).max().unwrap_or(0) + 1;
                        f.outras.push(cifra::Outra { qual, nome, ..Default::default() });
                        f.outras.len() - 1
                    }
                };
                let o = &mut f.outras[k];
                (&mut o.cifra, &mut o.antes)
            };
            let velha = std::mem::replace(cifra, c);
            *antes = (!velha.texto.trim().is_empty()).then_some(velha);
        }
    }
    q
}

/// Volta só o que a importação trocou.
pub fn volta(antes: Ficha, f: &mut Ficha, q: Quais) -> R<()> {
    if antes.veloc != f.veloc {
        return Err("A velocidade da música mudou depois disso. Não dá mais para desfazer".into());
    }
    if q.partes {
        for x in f.faixas.iter_mut() {
            if let Some(a) = antes.faixas.iter().find(|a| a.arq == x.arq) {
                x.corte = a.corte;
            }
        }
        (f.bpm, f.tempos, f.den, f.varia, f.inicio, f.duracao) = (antes.bpm, antes.tempos, antes.den, antes.varia, antes.inicio, antes.duracao);
        (f.partes, f.ordem, f.tom, f.tom_incerto, f.picos) = (antes.partes, antes.ordem, antes.tom, antes.tom_incerto, antes.picos);
    }
    if q.guias {
        (f.guias, f.guia_app) = (antes.guias, antes.guia_app);
        if f.click_passo != antes.click_passo {
            f.poe_click(antes.click_passo);
        }
    }
    if q.letra {
        f.letra = antes.letra;
    }
    if q.cifra {
        let versao = f.cifras_mut().map(|c| c.versao).max().unwrap_or(0) + 1;
        (f.cifra, f.cifra_antes, f.cifra_sugere, f.cifra_nome, f.outras) = (antes.cifra, antes.cifra_antes, antes.cifra_sugere, antes.cifra_nome, antes.outras);
        f.cifra.versao = versao;
        f.outras.iter_mut().for_each(|o| o.cifra.versao = versao);
    }
    Ok(())
}
