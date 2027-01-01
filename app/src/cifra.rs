//! Cifra colada pela pessoa: entende os acordes em cima da letra (ou ChordPro) e acha onde cada verso entra.

use crate::biblioteca::{Ficha, SEM_LETRA};
use crate::projeto::{sem_acento, traduz};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAIOR: usize = 64 << 10;

/// Da linha `linha` do texto em diante é a parte `parte` da música.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Trecho {
    pub linha: usize,
    pub parte: String,
}
/// No ponto `ini` da música entra a linha `linha` do texto.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq)]
pub struct Marca {
    pub ini: i64,
    pub linha: usize,
}
/// Mais uma cifra da mesma música: a da guitarra, a do teclado...
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Outra {
    /// nunca 0, que é a primeira cifra da música
    pub qual: u32,
    pub nome: String,
    pub cifra: Cifra,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub antes: Option<Cifra>,
}
/// Quantas cifras cabem numa música, com a primeira.
pub const QUANTAS: usize = 12;
/// Nome de instrumento, numa linha só.
pub fn nome_certo(n: &str) -> String {
    n.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(24).collect::<String>().trim().into()
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Cifra {
    pub texto: String,
    /// tom em que os acordes estão escritos
    pub tom: String,
    pub capo: u8,
    /// as marcas foram apertadas por uma pessoa com a música tocando; sem isso, são palpite de versão antiga
    #[serde(default)]
    pub apertada: bool,
    /// foi a pessoa que disse que parte é cada trecho
    #[serde(default)]
    pub dividida: bool,
    /// os acordes aparecem como foram escritos: nem o tom da música nem o capotraste mexem neles
    #[serde(default)]
    pub fixa: bool,
    pub marcas: Vec<Marca>,
    /// que pedaço do texto é de cada parte da música; cada um vai até o próximo
    pub trechos: Vec<Trecho>,
    /// cresce a cada vez que alguém salva
    pub versao: u64,
}

#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct Acorde {
    /// em caracteres; pode passar do fim do verso
    pub pos: usize,
    pub nome: String,
}
#[derive(Clone, Serialize, Debug, PartialEq)]
pub struct Linha {
    /// linha do texto
    pub i: usize,
    /// "parte", "verso" ou "nota"
    pub tipo: &'static str,
    pub texto: String,
    pub acordes: Vec<Acorde>,
}
#[derive(Default, Debug)]
pub struct Lida {
    pub linhas: Vec<Linha>,
    pub tom: String,
    pub capo: u8,
}

/// Deixa o texto num formato só: quebras de linha, espaços e acentos separados da letra.
pub fn limpa(t: &str) -> String {
    let t = t.replace("\r\n", "\n").replace('\r', "\n");
    let mut o = String::with_capacity(t.len());
    let mut col = 0;
    for c in t.chars() {
        match c {
            '\n' => {
                o.push(c);
                col = 0;
                continue;
            }
            '\t' => {
                let n = 8 - col % 8;
                (0..n).for_each(|_| o.push(' '));
                col += n;
                continue;
            }
            '\u{feff}' | '\u{200b}' => continue,
            '\u{300}'..='\u{36f}' => {
                if let Some(j) = o.chars().last().and_then(|a| junta(a, c)) {
                    o.pop();
                    o.push(j);
                    continue;
                }
                o.push(c);
            }
            '\u{a0}' | '\u{2007}' | '\u{202f}' => o.push(' '),
            c if c.is_control() => continue,
            c => o.push(c),
        }
        col += 1;
    }
    o
}
fn junta(a: char, m: char) -> Option<char> {
    let (de, para) = match m {
        '\u{300}' => ("aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
        '\u{301}' => ("aeiouAEIOU", "áéíóúÁÉÍÓÚ"),
        '\u{302}' => ("aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
        '\u{303}' => ("aonAON", "ãõñÃÕÑ"),
        '\u{308}' => ("aeiouAEIOU", "äëïöüÄËÏÖÜ"),
        '\u{327}' => ("cC", "çÇ"),
        _ => return None,
    };
    para.chars().nth(de.chars().position(|x| x == a)?)
}

/// Tira a nota do começo: "F#m7" dá (6, "m7").
fn nota(s: &str) -> Option<(i32, &str)> {
    let n = match s.chars().next()? {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let r = &s[1..];
    Some(match r.chars().next() {
        Some(c @ ('#' | '♯')) => ((n + 1) % 12, &r[c.len_utf8()..]),
        Some(c @ ('b' | '♭')) => ((n + 11) % 12, &r[c.len_utf8()..]),
        _ => (n, r),
    })
}

pub fn acorde(s: &str) -> bool {
    const SOBRA: [&str; 34] = ["maj", "min", "dim", "aug", "sus", "add", "omit", "no", "alt", "m", "M", "13", "11", "10", "2", "3", "4", "5", "6", "7", "9", "+", "-", "º", "°", "ø", "Δ", "#", "♯", "b", "♭", "(", ")", ","];
    let Some((_, mut r)) = nota(s).filter(|_| s.chars().count() <= 16) else { return false };
    while !r.is_empty() {
        if let Some(b) = r.strip_prefix('/') {
            // baixo ("D/F#") ou mais uma nota ("A7/9")
            if let Some((_, x)) = nota(b) {
                r = x;
                if !r.is_empty() && !r.starts_with(['(', ')']) {
                    return false;
                }
                continue;
            }
            if !b.starts_with(|c: char| c.is_ascii_digit() || "#b+-".contains(c)) {
                return false;
            }
            r = b;
            continue;
        }
        match SOBRA.iter().find_map(|x| r.strip_prefix(x)) {
            Some(x) => r = x,
            None => return false,
        }
    }
    s.matches('(').count() == s.matches(')').count()
}

/// "2x", "(3x)", "x2", "bis"
fn repete(t: &str) -> bool {
    let t = t.trim_matches(|c| "()[]".contains(c)).to_lowercase();
    let n = t.strip_suffix('x').or(t.strip_prefix('x')).unwrap_or("");
    t == "bis" || (!n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// "BA" e "CD": o PDF junta acordes vizinhos. Só maiúsculas de nota não fazem palavra comum numa linha de acordes.
fn colados(t: &str) -> Option<Vec<&str>> {
    let mut cortes: Vec<usize> = t.char_indices().filter(|(i, c)| ('A'..='G').contains(c) && !t[..*i].ends_with('/')).map(|x| x.0).collect();
    if cortes.first() != Some(&0) || !(2..=8).contains(&cortes.len()) {
        return None;
    }
    cortes.push(t.len());
    let v: Vec<&str> = cortes.windows(2).map(|w| &t[w[0]..w[1]]).collect();
    v.iter().all(|x| acorde(x)).then_some(v)
}

/// A linha inteira só tem acordes? "A" e "E" soltos no meio da letra não contam.
/// "G  D/F#  Em", com ou sem recado entre parênteses.
pub fn e_de_acordes(l: &str) -> bool {
    so_acordes(l).is_some()
}
fn so_acordes(l: &str) -> Option<Vec<Acorde>> {
    let (mut v, mut col, mut t, mut ini) = (vec![], 0, String::new(), 0);
    // recado entre parênteses: "(voltar no início)", "(1ª vez)"
    let (mut dentro, mut recado) = (false, false);
    for c in l.chars().chain([' ']) {
        if !c.is_whitespace() && c != '|' {
            if t.is_empty() {
                ini = col;
            }
            t.push(c);
        } else if dentro {
            dentro = !t.ends_with(')');
            t.clear();
        } else if !t.is_empty() {
            let limpo = t.trim_start_matches(['(', '[']);
            let pula = t.chars().count() - limpo.chars().count();
            let limpo = limpo.trim_end_matches([',', ']', '.']);
            let limpo = if acorde(limpo) { limpo } else { limpo.trim_end_matches(')') };
            if acorde(&t) {
                v.push(Acorde { pos: ini, nome: t.clone() });
            } else if acorde(limpo) {
                v.push(Acorde { pos: ini + pula, nome: limpo.into() });
            } else if let Some(x) = colados(limpo) {
                let mut p = ini + pula;
                for n in x {
                    v.push(Acorde { pos: p, nome: n.into() });
                    p += n.chars().count();
                }
            } else if !(repete(&t) || matches!(t.trim_matches(|c| "()[]:".contains(c)).to_lowercase().as_str(), "final" | "intro") || matches!(t.to_lowercase().as_str(), "n.c." | "nc" | "n.c") || t.chars().all(|c| "-–—/%.:()*,".contains(c))) {
                if !t.starts_with(['(', '{']) {
                    return None;
                }
                recado = true;
                dentro = !t.ends_with([')', '}']);
            }
            t.clear();
        }
        col += 1;
    }
    (v.len() > recado as usize).then_some(v)
}

/// "[G]Santo, [D]santo". Colchete que não é acorde fica no texto.
fn chordpro(l: &str) -> Option<(String, Vec<Acorde>)> {
    let (mut o, mut v, mut r, mut n) = (String::new(), vec![], l, 0);
    while let Some(c) = r.chars().next() {
        if let Some((d, resto)) = r.strip_prefix('[').and_then(|x| x.split_once(']')) {
            if acorde(d.trim()) {
                v.push(Acorde { pos: n, nome: d.trim().into() });
                r = resto;
                continue;
            }
        }
        o.push(c);
        n += 1;
        r = &r[c.len_utf8()..];
    }
    if v.is_empty() {
        return None;
    }
    if o.trim().is_empty() {
        // só acordes: um do lado do outro
        let mut p = 0;
        for a in v.iter_mut() {
            a.pos = p;
            p += a.nome.chars().count() + 2;
        }
        o.clear();
    }
    Some((o.trim_end().into(), v))
}

fn tablatura(l: &str) -> bool {
    let n = l.matches('-').count();
    (n >= 5 && l.contains('|')) || (n >= 8 && l.chars().all(|c| "-|0123456789hpbrtx/\\~()^* eEBGDA#".contains(c)))
}

const BASES: [&str; 13] = ["Pré-refrão", "Refrão final", "Refrão", "Verso", "Ponte", "Intro", "Interlúdio", "Instrumental", "Solo", "Tag", "Final", "Ministração", "Espontâneo"];
fn sem_numero(s: &str) -> (&str, Option<u32>) {
    match s.rsplit_once(' ').and_then(|(a, n)| Some((a, n.parse().ok()?))) {
        Some((a, n)) => (a, Some(n)),
        None => (s, None),
    }
}
/// Quantas palavras são de título de parte; `None` se alguma não é.
fn palavras_de_titulo(s: &str) -> Option<(usize, usize)> {
    let s = sem_acento(s);
    let (mut certas, mut todas) = (0, 0);
    for p in s.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()) {
        todas += 1;
        let extra = ["parte", "part", "primeira", "segunda", "terceira", "quarta", "primeiro", "segundo", "terceiro", "ultimo", "dedilhado", "riff", "base", "repete"].contains(&p);
        let ordem = p.trim_end_matches(['a', 'o', 'ª', 'º']).chars().all(|c| c.is_ascii_digit());
        if extra || traduz(p).is_some_and(|t| BASES.contains(&sem_numero(&t).0)) {
            certas += if extra { 0 } else { 1 };
        } else if !ordem && !repete(p) && p != "a" && p != "b" {
            return None;
        }
    }
    (todas > 0).then_some((certas, todas))
}

/// Título de parte e o que vier depois dele na mesma linha ("[Intro] G D").
fn titulo(l: &str) -> Option<(String, &str)> {
    let t = l.trim();
    if let Some((d, r)) = t.strip_prefix('[').and_then(|x| x.split_once(']')) {
        let d = d.trim().trim_end_matches(':');
        if d.is_empty() || d.chars().count() > 40 || acorde(d) || repete(d) {
            return None;
        }
        let r = r.trim_start_matches(':').trim();
        return Some(if repete(r) { (format!("{d} {r}"), "") } else { (d.into(), r) });
    }
    if let Some((a, r)) = t.split_once(':') {
        let (a, r) = (a.trim(), r.trim());
        if palavras_de_titulo(a).is_some_and(|(_, n)| n <= 4 && a.chars().any(char::is_alphabetic)) {
            return Some(if repete(r) { (format!("{a} {r}"), "") } else { (a.into(), r) });
        }
        return None;
    }
    palavras_de_titulo(t).filter(|(c, n)| *c > 0 && *n <= 3).map(|_| (t.trim_matches(|c| "()".contains(c)).to_string(), ""))
}

/// "Tom: A (forma dos acordes no tom de G)" e "Capotraste na 2ª casa".
fn cabecalho(l: &str, o: &mut Lida) -> bool {
    let s = sem_acento(l.trim());
    let resto = |n: &str| s.strip_prefix(n).filter(|r| r.starts_with([':', ' ', '='])).map(|_| l.trim().chars().skip(n.chars().count()).collect::<String>());
    if let Some(r) = resto("tom").or_else(|| resto("key")) {
        let v: Vec<String> = r.split(|c: char| c.is_whitespace() || ":=(),.".contains(c)).filter(|x| !x.is_empty()).filter_map(crate::projeto::tom).collect();
        let primeiro = r.trim_start_matches([':', '=', ' ']).split(|c: char| c.is_whitespace() || "(),.".contains(c)).next().and_then(crate::projeto::tom);
        // o que vale é o tom em que os acordes estão escritos: o último dito
        if let (Some(_), Some(t)) = (primeiro, v.last()) {
            if o.tom.is_empty() {
                o.tom = if s.contains("forma") || s.contains("tom de") { t.clone() } else { v[0].clone() };
            }
            return true;
        }
        return false;
    }
    if let Some(r) = ["capotraste", "capo"].iter().find_map(|n| resto(n)) {
        let n: String = r.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
        if let Some(n) = n.parse::<u8>().ok().filter(|n| *n <= 11 && r.split_whitespace().count() <= 5) {
            o.capo = n;
            return true;
        }
    }
    false
}

/// `{nome: valor}` do ChordPro.
fn diretiva(l: &str) -> Option<(String, &str)> {
    let d = l.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (n, v) = d.split_once(':').or_else(|| d.split_once(' ')).unwrap_or((d, ""));
    let v = v.trim();
    let v = v.strip_prefix("label=").map_or(v, |x| x.trim_matches('"'));
    Some((n.trim().to_lowercase(), v))
}

pub fn le(texto: &str) -> Lida {
    let texto = limpa(texto);
    let ls: Vec<&str> = texto.split('\n').collect();
    let mut o = Lida::default();
    let mut em_tab = false;
    let mut k = 0;
    while k < ls.len() {
        let (i, l) = (k, ls[k].trim_end());
        k += 1;
        let poe = |o: &mut Lida, i, tipo, texto: &str, acordes| o.linhas.push(Linha { i, tipo, texto: texto.into(), acordes });
        if l.trim().is_empty() {
            continue;
        }
        if let Some((n, v)) = diretiva(l) {
            let com = |p: &str| if v.is_empty() { p.to_string() } else { v.to_string() };
            match n.as_str() {
                "key" | "k" => o.tom = crate::projeto::tom(v).unwrap_or_default(),
                "capo" => o.capo = v.parse().ok().filter(|n| *n <= 11).unwrap_or(0),
                "comment" | "c" | "ci" | "cb" | "comment_italic" | "comment_box" if !v.is_empty() => poe(&mut o, i, "parte", v, vec![]),
                "soc" | "start_of_chorus" | "chorus" => poe(&mut o, i, "parte", &com("Refrão"), vec![]),
                "sov" | "start_of_verse" => poe(&mut o, i, "parte", &com("Verso"), vec![]),
                "sob" | "start_of_bridge" => poe(&mut o, i, "parte", &com("Ponte"), vec![]),
                "sot" | "start_of_tab" | "sog" | "start_of_grid" => em_tab = true,
                "eot" | "end_of_tab" | "eog" | "end_of_grid" => em_tab = false,
                _ => {}
            }
            continue;
        }
        if em_tab || tablatura(l) || l.starts_with('#') || repete(l.trim()) {
            poe(&mut o, i, "nota", l, vec![]);
            continue;
        }
        if cabecalho(l, &mut o) {
            continue;
        }
        if let Some((t, r)) = titulo(l) {
            poe(&mut o, i, "parte", &t, vec![]);
            if let Some(v) = so_acordes(r) {
                poe(&mut o, i, "verso", "", v);
            } else if let Some((t, v)) = chordpro(r) {
                poe(&mut o, i, "verso", &t, v);
            } else if !r.is_empty() {
                poe(&mut o, i, "verso", r, vec![]);
            }
            continue;
        }
        // antes de "só acordes": "[G]   [D]" também é ChordPro
        if let Some((t, v)) = chordpro(l) {
            poe(&mut o, i, "verso", &t, v);
            continue;
        }
        let Some(mut v) = so_acordes(l) else {
            poe(&mut o, i, "verso", l.trim(), vec![]);
            continue;
        };
        let letra = ls.get(k).map(|x| x.trim_end()).filter(|x| {
            !x.trim().is_empty() && diretiva(x).is_none() && !tablatura(x) && !x.starts_with('#') && !repete(x.trim()) && titulo(x).is_none() && so_acordes(x).is_none() && chordpro(x).is_none() && !cabecalho(x, &mut Lida::default())
        });
        let recuo = |x: &str| x.chars().take_while(|c| *c == ' ').count();
        let n = letra.map_or(usize::MAX, recuo).min(v[0].pos);
        v.iter_mut().for_each(|a| a.pos -= n);
        match letra {
            Some(x) => {
                poe(&mut o, k, "verso", &x.chars().skip(n).collect::<String>(), v);
                k += 1;
            }
            None => poe(&mut o, i, "verso", "", v),
        }
    }
    if o.tom.is_empty() {
        o.tom = adivinha(&o.linhas).unwrap_or_default();
    }
    o
}

/// Tom que melhor explica os acordes.
fn adivinha(l: &[Linha]) -> Option<String> {
    let v: Vec<(i32, bool)> = l.iter().flat_map(|x| &x.acordes).filter_map(|a| nota(&a.nome).map(|(n, r)| (n, r.starts_with('-') || (r.starts_with('m') && !r.starts_with("maj"))))).collect();
    let (a, b) = (v.first()?, v.last()?);
    let mut melhor = (f32::MIN, 0, false);
    for k in 0..12 {
        for menor in [false, true] {
            let casa = |(n, m): &(i32, bool)| match ((n - k).rem_euclid(12), m, menor) {
                (0, m, t) if *m == t => 3.0,
                (5, false, false) | (7, false, false) => 2.0,
                (2, true, false) | (4, true, false) | (9, true, false) => 1.5,
                (5, true, true) | (7, true, true) | (7, false, true) | (8, false, true) | (10, false, true) => 1.7,
                (3, false, true) => 1.5,
                _ => -2.0,
            };
            let ponta = |x: &(i32, bool)| if *x == (k, menor) { 0.3 * v.len() as f32 } else { 0.0 };
            let s = v.iter().map(casa).sum::<f32>() + ponta(a) + ponta(b);
            if s > melhor.0 {
                melhor = (s, k, menor);
            }
        }
    }
    let n = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"][melhor.1 as usize];
    Some(format!("{n}{}", if melhor.2 { "m" } else { "" }))
}

#[derive(Serialize, Debug)]
pub struct Encaixe {
    pub linhas: Vec<Linha>,
    pub marcas: Vec<Marca>,
    pub tom: String,
    pub capo: u8,
    pub como: &'static str,
    /// versos que ficaram sem lugar na música
    pub sobrou: usize,
}

/// Procura onde cada verso entra: pela letra já marcada do Holyrics ou, sem ela, pelas partes da música.
pub fn encaixa(f: &Ficha, texto: &str) -> Encaixe {
    let lida = le(texto);
    let l = &lida.linhas;
    let (mut como, mut m) = ("letra", pela_letra(f, l));
    if m.is_empty() {
        (como, m) = ("partes", pelas_partes(f, l, None));
    }
    if m.is_empty() {
        como = "nada";
    }
    let marcas: Vec<Marca> = m.into_iter().map(|(ini, linha)| Marca { ini, linha }).collect();
    let usadas: std::collections::HashSet<usize> = marcas.iter().map(|m| m.linha).collect();
    let sobrou = l.iter().filter(|x| x.tipo == "verso" && !usadas.contains(&x.i)).count();
    Encaixe { marcas, tom: lida.tom, capo: lida.capo, como, sobrou, linhas: lida.linhas }
}

/// Para onde foi cada linha quando o texto mudou: só as que continuam iguais, na mesma ordem.
pub fn linhas_que_ficam(antes: &str, agora: &str) -> std::collections::HashMap<usize, usize> {
    let (a, b): (Vec<&str>, Vec<&str>) = (antes.split('\n').map(str::trim).collect(), agora.split('\n').map(str::trim).collect());
    let ini = a.iter().zip(&b).take_while(|x| x.0 == x.1).count();
    let fim = a[ini..].iter().rev().zip(b[ini..].iter().rev()).take_while(|x| x.0 == x.1).count();
    let mut m: std::collections::HashMap<usize, usize> = (0..ini).map(|i| (i, i)).chain((1..=fim).map(|k| (a.len() - k, b.len() - k))).collect();
    let (x, y) = (&a[ini..a.len() - fim], &b[ini..b.len() - fim]);
    if x.len() * y.len() <= 4_000_000 {
        let mut t = vec![vec![0u16; y.len() + 1]; x.len() + 1];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                t[i][j] = if x[i] == y[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < x.len() && j < y.len() {
            if x[i] == y[j] {
                m.insert(ini + i, ini + j);
                (i, j) = (i + 1, j + 1);
            } else if t[i + 1][j] >= t[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    m
}

fn palavras(s: &str) -> Vec<String> {
    sem_acento(s).split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).map(str::to_string).collect()
}
/// Iguais, ou com uma letra de diferença se a palavra for comprida.
pub fn parecida(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.len() < 4 || b.len() < 4 || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let i = a.iter().zip(b).take_while(|x| x.0 == x.1).count();
    let j = a[i..].iter().rev().zip(b[i..].iter().rev()).take_while(|x| x.0 == x.1).count();
    a.len().max(b.len()) - i - j <= 1
}

/// Tabela das palavras em comum, na ordem, do fim para o começo.
fn comuns(s: &[String], w: &[(String, usize, usize)]) -> Vec<Vec<u16>> {
    let mut t = vec![vec![0u16; w.len() + 1]; s.len() + 1];
    for i in (0..s.len()).rev() {
        for j in (0..w.len()).rev() {
            t[i][j] = if parecida(&s[i], &w[j].0) { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
        }
    }
    t
}

fn pela_letra(f: &Ficha, l: &[Linha]) -> BTreeMap<i64, usize> {
    let mut m = BTreeMap::new();
    let versos: Vec<(usize, usize)> = l.iter().filter(|x| x.tipo == "verso").map(|x| (x.i, palavras(&x.texto).len())).collect();
    // (palavra, verso, lugar dela no verso)
    let w: Vec<(String, usize, usize)> = l.iter().filter(|x| x.tipo == "verso").enumerate().flat_map(|(n, x)| palavras(&x.texto).into_iter().enumerate().map(move |(k, p)| (p, n, k))).collect();
    let mut marcas = f.letra.marcas.clone();
    marcas.sort_by_key(|x| x.ini);
    let blocos = f.blocos();
    let (mut depois, mut tinha, mut achou) = (0, 0, 0);
    for (n, x) in marcas.iter().enumerate() {
        let Some(slide) = f.letra.slides.get(x.slide).filter(|_| x.slide != SEM_LETRA) else { continue };
        // vai até a próxima marca (mesmo a de tirar a letra) ou o fim da parte
        let mut fim = marcas.get(n + 1).map_or(f.duracao, |y| y.ini.min(f.duracao));
        fim = blocos.iter().find(|b| (b.1..b.2).contains(&x.ini)).map_or(fim, |b| fim.min(b.2));
        if fim <= x.ini {
            continue; // outra marca no mesmo ponto, ou marca depois do fim da música
        }
        let mut s = palavras(&slide.texto);
        s.truncate(80);
        if s.is_empty() {
            continue;
        }
        tinha += 1;
        let janela = |k: usize| &w[k..(k + s.len() * 3 / 2 + 2).min(w.len())];
        let mut onde: Vec<usize> = (0..w.len()).filter(|&k| s.iter().take(3).any(|p| parecida(p, &w[k].0))).collect();
        // refrão escrito duas vezes: vale o que vem logo depois do último verso achado
        onde.sort_by_key(|&k| (k < depois, k.abs_diff(depois)));
        onde.truncate(400);
        let mut melhor = (0, 0);
        for k in onde {
            let c = comuns(&s, janela(k))[0][0];
            if c > melhor.0 {
                melhor = (c, k);
            }
        }
        if (melhor.0 as usize) * 10 < s.len() * 6 {
            continue;
        }
        achou += 1;
        let jan = janela(melhor.1);
        let t = comuns(&s, jan);
        let (mut i, mut j) = (0, 0);
        // por verso: (primeira palavra no slide, lugar dela no verso, quantas bateram)
        let mut por: BTreeMap<usize, (usize, usize, usize)> = BTreeMap::new();
        while i < s.len() && j < jan.len() && t[i][j] > 0 {
            if parecida(&s[i], &jan[j].0) {
                por.entry(jan[j].1).or_insert((i, jan[j].2, 0)).2 += 1;
                depois = melhor.1 + j + 1;
                (i, j) = (i + 1, j + 1);
            } else if t[i + 1][j] >= t[i][j + 1] {
                i += 1
            } else {
                j += 1
            }
        }
        let ultimo = por.keys().last().copied();
        for (v, (i, k, c)) in por {
            let q = versos[v].1;
            // o verso começou no slide anterior, ou foi só uma palavra perdida
            if k * 2 > q || !(c * 2 >= q || (Some(v) == ultimo && c >= 2)) {
                continue;
            }
            let p = x.ini as f64 + (fim - x.ini) as f64 * i as f64 / s.len() as f64;
            let p = if i <= 1 { x.ini } else { na_batida(f, p).clamp(x.ini, fim - 1) };
            m.entry(p).or_insert(versos[v].0);
        }
    }
    if m.is_empty() || achou * 2 < tinha {
        return BTreeMap::new();
    }
    // partes em que a letra não diz nada: introdução e solo só têm acordes
    for (ini, linha) in pelas_partes(f, l, Some(&marcas.iter().map(|x| x.ini).collect::<Vec<_>>())) {
        m.entry(ini).or_insert(linha);
    }
    m
}

fn na_batida(f: &Ficha, q: f64) -> i64 {
    let b = f.batida();
    if b <= 0.0 || f.varia {
        return q.round() as i64;
    }
    (f.comeco() + ((q - f.comeco()) / b).round() * b).round() as i64
}

/// Nome da parte sem enfeite: "Primeira parte" é "Verso" 1; "Refrão (2x)" é "Refrão".
fn secao(n: &str) -> Option<(String, Option<u32>)> {
    let ps: Vec<&str> = n.split_whitespace().filter(|p| !repete(p)).collect();
    let s = sem_acento(&ps.join(" "));
    let dito = ["primeir", "segund", "terceir", "quart"].iter().position(|x| s.contains(x)).map(|x| x as u32 + 1);
    if s.split(' ').any(|p| p == "parte" || p == "part") {
        let n = dito.or_else(|| s.chars().find_map(|c| c.to_digit(10)));
        return n.map(|n| ("Verso".into(), Some(n)));
    }
    let t = traduz(&ps.join(" "))?;
    let (b, n) = sem_numero(&t);
    Some((b.into(), n.or(dito)))
}

/// Casa os títulos da cifra com as partes da música. Com `ocupadas` (onde a letra já manda),
/// só preenche o resto, e a parte que tem marca de letra só recebe trecho sem letra.
fn pelas_partes(f: &Ficha, l: &[Linha], ocupadas: Option<&[i64]>) -> BTreeMap<i64, usize> {
    let mut secoes: Vec<(String, Option<u32>, Vec<&Linha>)> = vec![];
    let mut atual = None;
    for x in l {
        match x.tipo {
            "parte" => atual = secao(&x.texto).map(|(b, n)| secoes.push((b, n, vec![]))),
            "verso" if atual.is_some() => secoes.last_mut().unwrap().2.push(x),
            _ => {}
        }
    }
    secoes.retain(|s| !s.2.is_empty()); // título repetido sem letra: vale o de antes
    let mut vezes = std::collections::HashMap::<String, usize>::new();
    let mut m = BTreeMap::new();
    for (nome, ini, fim) in f.blocos() {
        if matches!(nome.as_str(), "Início" | "Música inteira") {
            continue;
        }
        let Some((base, num)) = secao(&nome) else { continue };
        let vez = vezes.entry(base.clone()).or_insert(0);
        *vez += 1;
        let quer = num.map_or(*vez, |n| n.max(1) as usize);
        let outras: &[&str] = match base.as_str() {
            "Refrão final" => &["Refrão"],
            "Instrumental" => &["Interlúdio", "Solo"],
            "Interlúdio" => &["Instrumental", "Solo"],
            "Solo" => &["Instrumental", "Interlúdio"],
            _ => &[],
        };
        let iguais = std::iter::once(base.as_str()).chain(outras.iter().copied()).map(|b| secoes.iter().filter(|s| s.0 == b).collect::<Vec<_>>()).find(|v| !v.is_empty());
        let Some(v) = iguais else { continue };
        let s = v.iter().find(|s| num.is_some() && s.1 == num).unwrap_or(&v[quer.min(v.len()) - 1]);
        if ocupadas.is_some_and(|o| o.iter().any(|q| (ini..fim).contains(q))) && s.2.iter().any(|x| !x.texto.is_empty()) {
            continue;
        }
        for (q, x) in divide(f, ini, fim, s.2.len()).into_iter().zip(&s.2) {
            if m.range(ini..fim).next_back().is_none_or(|(a, _)| *a < q) {
                m.insert(q, x.i);
            }
        }
    }
    m
}

/// `n` pontos iguais entre `ini` e `fim`, em compasso inteiro se couber, senão em batida.
fn divide(f: &Ficha, ini: i64, fim: i64, n: usize) -> Vec<i64> {
    let t = (fim - ini) as f64;
    let b = if f.varia { 0.0 } else { f.batida() };
    for passo in [b * f.tempos.clamp(1, 12) as f64, b] {
        let q = if passo > 0.0 { (t / passo).round() as usize } else { 0 };
        if q >= n {
            return (0..n).map(|k| ini + ((k * q / n) as f64 * passo).round() as i64).collect();
        }
    }
    (0..n).map(|k| ini + (t * k as f64 / n as f64).round() as i64).collect()
}

#[cfg(test)]
mod teste {
    use super::*;
    use crate::biblioteca::{Letra, Marca as MarcaLetra, Slide};

    fn v(t: &str) -> Vec<(usize, &'static str, String, String)> {
        le(t).linhas.into_iter().map(|l| (l.i, l.tipo, l.texto, l.acordes.iter().map(|a| format!("{}@{}", a.nome, a.pos)).collect::<Vec<_>>().join(" "))).collect()
    }
    fn ficha(partes: &[(&str, i64)], compassos: i64) -> Ficha {
        let ps: Vec<_> = partes.iter().map(|(n, c)| serde_json::json!({"nome": n, "ini": c * 96000})).collect();
        serde_json::from_value(serde_json::json!({"nome": "x", "tom": "G", "bpm": 120.0, "tempos": 4, "inicio": 0.0, "duracao": compassos * 96000, "faixas": [], "partes": ps, "picos": []})).unwrap()
    }

    #[test]
    fn reconhece_acorde() {
        for x in ["G", "Em", "F#m7", "Bb", "D/F#", "A7/9", "C7M", "Bm7(b5)", "E7(9-)", "D7M(9)", "F#m7/5-", "Gsus4", "Cadd9", "B°", "Ebmaj7/G", "A4", "G6/9"] {
            assert!(acorde(x), "{x}");
        }
        for x in ["Amém", "Deus", "Ele", "Eu", "Dá", "Cada", "a", "H", "C/", "Bem", "Fim", "E-mail", "Glória", "Dai", ""] {
            assert!(!acorde(x), "{x}");
        }
    }
    #[test]
    fn acordes_em_cima_da_letra() {
        let t = "Tom: G\n\n[Intro] G  D/F#  Em\n\n[Refrão]\n  G        D\n  Santo é o Senhor\nA Ele a glória\nE\nA E\n";
        assert_eq!(v(t), [
            (2, "parte", "Intro".into(), "".into()),
            (2, "verso", "".into(), "G@0 D/F#@3 Em@9".into()),
            (4, "parte", "Refrão".into(), "".into()),
            (6, "verso", "Santo é o Senhor".into(), "G@0 D@9".into()),
            (7, "verso", "A Ele a glória".into(), "".into()),
            (8, "verso", "".into(), "E@0".into()),
            (9, "verso", "".into(), "A@0 E@2".into()),
        ]);
        assert_eq!(le(t).tom, "G");
    }
    #[test]
    fn chordpro_e_cabecalho() {
        let t = "{title: X}\n{key: F#}\n{capo: 2}\n{soc}\n[G]Santo, [D/F#]é o [x]\n{eoc}\n{comment: Ponte}\n[G] [D]\n{sot}\nqualquer\n{eot}";
        assert_eq!(v(t), [
            (3, "parte", "Refrão".into(), "".into()),
            (4, "verso", "Santo, é o [x]".into(), "G@0 D/F#@7".into()),
            (6, "parte", "Ponte".into(), "".into()),
            (7, "verso", "".into(), "G@0 D@3".into()),
            (9, "nota", "qualquer".into(), "".into()),
        ]);
        let l = le(t);
        assert_eq!((l.tom.as_str(), l.capo), ("Gb", 2));
        let l = le("Tom: A (forma dos acordes no tom de G)\nCapotraste na 2ª casa\nG D Em C");
        assert_eq!((l.tom.as_str(), l.capo, l.linhas.len()), ("G", 2, 1));
        assert_eq!(v("Tom de Deus")[0].1, "verso");
    }
    #[test]
    fn titulos_e_tablatura() {
        let tipo = |t: &str| v(t)[0].1;
        for t in ["Refrão:", "REFRÃO", "[Primeira Parte]", "Verso 2", "Pré-Refrão", "(Refrão 2x)", "Parte 1:"] {
            assert_eq!(tipo(t), "parte", "{t}");
        }
        for t in ["Ele disse:", "Parte do meu ser", "O final chegou"] {
            assert_eq!(tipo(t), "verso", "{t}");
        }
        assert_eq!(tipo("E|--0--2--3--|"), "nota");
        assert_eq!(tipo("(2x)"), "nota");
    }
    #[test]
    fn texto_limpo_e_posicao_em_caracteres() {
        assert_eq!(limpa("a\u{301}\r\nc\u{327}\ta\rb"), "á\nç       a\nb");
        assert_eq!(v("     D\nCoração")[0].3, "D@5");
        assert_eq!(v("[C]É [D]não")[0].3, "C@0 D@2");
    }
    #[test]
    fn adivinha_o_tom() {
        assert_eq!(le("G D Em C\nC D G").tom, "G");
        assert_eq!(le("Am F C G\nAm").tom, "Am");
        assert_eq!(le("só letra").tom, "");
    }
    #[test]
    fn encaixa_pelas_partes() {
        let f = ficha(&[("Intro", 0), ("Verso 1", 4), ("Refrão", 8), ("Verso 2", 12), ("Refrão", 16)], 20);
        let t = "sem título\n[Intro] G D\n[Primeira parte]\nvida um\nvida dois\n[Refrão]\nsanto\nsenhor\n[Segunda parte]\nmar\n[Refrão]\n";
        let e = encaixa(&f, t);
        assert_eq!((e.como, e.sobrou), ("partes", 1));
        assert_eq!(e.marcas.iter().map(|m| (m.ini / 96000, m.linha)).collect::<Vec<_>>(), [(0, 1), (4, 3), (6, 4), (8, 6), (10, 7), (12, 9), (16, 6), (18, 7)]);
        // sem andamento, ou com andamento que muda, divide pelo tempo
        let f = Ficha { varia: true, ..f };
        assert_eq!(encaixa(&f, "Refrão\na1\nb1\nc1").marcas[1].ini, 8 * 96000 + 128000);
    }
    #[test]
    fn sem_partes_nem_letra_nao_inventa() {
        for f in [ficha(&[], 20), ficha(&[("Verso", 4)], 20)] {
            let e = encaixa(&f, "[Início]\numa linha\noutra linha");
            assert_eq!((e.como, e.marcas.len(), e.sobrou), ("nada", 0, 2));
        }
    }
    #[test]
    fn encaixa_pela_letra() {
        let mut f = ficha(&[("Intro", 0), ("Verso", 4), ("Refrão", 8), ("Solo", 12), ("Refrão", 16)], 20);
        let s = |t: &str| Slide { texto: t.into(), parte: "".into() };
        let m = |c: i64, slide| MarcaLetra { ini: c * 96000, slide };
        f.letra = Letra {
            slides: vec![s("Meu coracao te adora\nquero cantar pra ti"), s("SANTO, santo é o Senhor!\nDeus de amor")],
            marcas: vec![m(4, 0), m(8, 1), m(10, SEM_LETRA), m(16, 1), m(19, SEM_LETRA)],
            ..Letra::default()
        };
        let t = "[Intro]\nG D\n[Verso]\nMeu coração te adora\nQuero cantar para ti\n[Refrão]\nSanto, santo é o Senhor\nDeus de amor\n[Solo]\nEm C\n\nNunca cantado aqui";
        let e = encaixa(&f, t);
        assert_eq!(e.como, "letra");
        let v: Vec<_> = e.marcas.iter().map(|m| (m.ini as f64 / 96000.0, m.linha)).collect();
        assert_eq!(v.iter().map(|x| x.1).collect::<Vec<_>>(), [1, 3, 4, 6, 7, 9, 11, 6, 7]);
        assert_eq!((v[1].0, v[3].0, v[7].0), (4.0, 8.0, 16.0));
        // a letra saiu no compasso 10: o segundo verso do refrão entra antes disso
        assert!(v[4].0 > 8.0 && v[4].0 < 10.0 && v[8].0 < 19.0, "{v:?}");
        assert!(e.marcas.windows(2).all(|w| w[0].ini < w[1].ini));
    }
    #[test]
    fn marcas_no_mesmo_ponto_ou_depois_do_fim() {
        let mut f = ficha(&[("Verso", 0)], 20);
        f.letra.slides = ["meu primeiro verso inteiro\nmais uma linha dele", "segundo verso cantado\noutra linha qualquer"].map(|t| Slide { texto: t.into(), parte: "".into() }).into();
        f.letra.marcas = [(4, 0), (4, 1), (20, 0), (25, 1)].map(|(c, slide)| MarcaLetra { ini: c * 96000, slide }).into();
        let e = encaixa(&f, "meu primeiro verso inteiro\nmais uma linha dele\nsegundo verso cantado\noutra linha qualquer");
        assert_eq!((e.como, e.marcas[0], e.marcas.len()), ("letra", Marca { ini: 4 * 96000, linha: 2 }, 2));
    }
    #[test]
    fn texto_malicioso_nao_demora() {
        let mut f = ficha(&[("Verso", 0)], 200);
        f.letra.slides = vec![Slide { texto: "a ".repeat(200), parte: "".into() }];
        f.letra.marcas = (0..50).map(|k| MarcaLetra { ini: k * 96000, slide: 0 }).collect();
        let t = std::time::Instant::now();
        encaixa(&f, &"a ".repeat(MAIOR / 2));
        encaixa(&f, &"[".repeat(MAIOR));
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
    }
    #[test]
    fn acordes_colados_do_pdf() {
        let v = |l: &str| so_acordes(l).map(|v| v.iter().map(|a| (a.pos, a.nome.clone())).collect::<Vec<_>>());
        assert_eq!(v("   BA  E").unwrap(), [(3, "B".into()), (4, "A".into()), (7, "E".into())]);
        assert_eq!(v("G/BC9 (Final) D").unwrap().len(), 3);
        assert_eq!(v("C  D/F#  G (voltar ao início)").unwrap().len(), 3);
        assert_eq!(v("G (1ª vez) A (2ª vez)").unwrap().len(), 2);
        for l in ["DEUS", "A BANDA", "CASA", "E (Senhor)", "(Aleluia)"] {
            assert!(v(l).is_none(), "{l}");
        }
    }
    #[test]
    fn linhas_seguem_o_texto() {
        let m = linhas_que_ficam("a\nb\nc\nd", "x\na\nc\ny\nd");
        assert_eq!([m.get(&0), m.get(&1), m.get(&2), m.get(&3)], [Some(&1), None, Some(&2), Some(&4)]);
    }
}
