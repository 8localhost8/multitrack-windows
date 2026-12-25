//! O que dá para saber da música sem ouvir: o projeto do Ableton que vem junto e o nome da pasta.

use std::io::Read;
use std::path::{Path, PathBuf};

pub struct Projeto {
    /// andamento em semínimas por minuto
    pub bpm: f64,
    pub num: i64,
    pub den: i64,
    /// segundos do primeiro tempo 1
    pub inicio: f64,
    /// o andamento muda bastante no meio da música
    pub varia: bool,
    /// (nome original, segundos)
    pub marcas: Vec<(String, f64)>,
}

fn sem_xml(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&#x27;", "'").replace("&amp;", "&")
}
fn com_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
/// Pedaço entre `<nome>` ou `<nome ...>` e `</nome>`.
fn blocos<'a>(d: &'a str, nome: &str) -> impl Iterator<Item = &'a str> {
    let (a, f) = (format!("<{nome}"), format!("</{nome}>"));
    let mut p = 0;
    std::iter::from_fn(move || loop {
        let i = p + d[p..].find(&a)?;
        p = i + a.len();
        if !matches!(d.as_bytes().get(p), Some(b'>' | b' ' | b'\r' | b'\n')) {
            continue;
        }
        let cab = p + d[p..].find('>')?;
        if d.as_bytes()[cab - 1] == b'/' {
            continue;
        }
        let fim = cab + d[cab..].find(&f)?;
        p = fim;
        return Some(&d[i..fim]);
    })
}
fn atributo<'a>(tag: &'a str, nome: &str) -> Option<&'a str> {
    let i = tag.find(&format!(" {nome}=\""))? + nome.len() + 3;
    tag[i..].split('"').next()
}
fn valor<'a>(d: &'a str, nome: &str) -> Option<&'a str> {
    let i = d.find(&format!("<{nome} "))?;
    atributo(d[i..].split('>').next()?, "Value")
}
fn eventos(d: &str, tipo: &str) -> Vec<(f64, f64)> {
    let a = format!("<{tipo} ");
    d.match_indices(&a)
        .filter_map(|(i, _)| {
            let t = d[i..].split('>').next()?;
            Some((atributo(t, "Time")?.parse().ok()?, atributo(t, "Value")?.parse().ok()?))
        })
        .collect()
}
/// Valores ao longo do tempo: dentro do bloco (versões antigas) ou na automação separada (novas).
fn automacao(d: &str, nome: &str, tipo: &str) -> Vec<(f64, f64)> {
    // o primeiro bloco com valor de verdade é o do canal mestre
    let Some(b) = blocos(d, nome).find(|b| b.contains(&format!("<{tipo} ")) || b.contains("<Manual ")) else { return vec![] };
    let mut v = eventos(b, tipo);
    if v.is_empty() {
        if let Some(id) = b.find("<AutomationTarget ").and_then(|i| atributo(b[i..].split('>').next()?, "Id")) {
            let quer = format!("<PointeeId Value=\"{id}\"");
            if let Some(e) = blocos(d, "AutomationEnvelope").find(|e| e.contains(&quer)) {
                v = eventos(e, tipo);
            }
        }
    }
    if v.is_empty() {
        v.extend(valor(b, "Manual").and_then(|x| x.parse().ok()).map(|x| (0.0, x)));
    }
    v
}

/// Segundos da batida `b`, com o andamento andando em linha reta entre os pontos.
fn segundos(ev: &[(f64, f64)], b: f64) -> f64 {
    let mut s = 0.0;
    let (mut t, mut v) = (0.0, ev[0].1);
    let trecho = |de: f64, para: f64, n: f64| if n <= 0.0 { 0.0 } else if (para - de).abs() < 1e-6 { 60.0 * n / de } else { 60.0 * n * (para / de).ln() / (para - de) };
    for &(t2, v2) in ev {
        if t2 <= t {
            v = v2;
            continue;
        }
        if t2 >= b {
            let vb = v + (v2 - v) * (b - t) / (t2 - t);
            return s + trecho(v, vb, b - t);
        }
        s += trecho(v, v2, t2 - t);
        (t, v) = (t2, v2);
    }
    s + 60.0 * (b - t) / v
}

pub fn interpreta(d: &str) -> Option<Projeto> {
    let mut ev = automacao(d, "Tempo", "FloatEvent");
    ev.retain(|e| (10.0..=999.0).contains(&e.1));
    if ev.is_empty() {
        return None;
    }
    let comp = automacao(d, "TimeSignature", "EnumEvent").first().map_or(201, |e| e.1 as i64);
    let (num, den) = if (0..99 * 5).contains(&comp) { (comp % 99 + 1, 1i64 << (comp / 99)) } else { (4, 4) };
    // as faixas podem não começar na batida zero do projeto
    let zero = d.match_indices("<AudioClip ").filter_map(|(i, _)| atributo(d[i..].split('>').next()?, "Time")?.parse::<f64>().ok()).fold(f64::INFINITY, f64::min);
    let zero = if zero.is_finite() { zero.max(0.0) } else { 0.0 };
    let s0 = segundos(&ev, zero);
    let mut marcas: Vec<(String, f64)> = blocos(d, "Locator")
        .filter_map(|l| Some((sem_xml(valor(l, "Name")?).trim().to_string(), valor(l, "Time")?.parse::<f64>().ok()?)))
        .map(|(n, b)| (n, b, segundos(&ev, b) - s0))
        .filter(|m| m.2 > -0.05)
        .map(|m| (m.0, m.2.max(0.0)))
        .collect();
    marcas.sort_by(|a, b| a.1.total_cmp(&b.1));
    // o andamento da música é o do trecho parado mais comprido
    let fim = d.match_indices("<CurrentEnd ").filter_map(|(i, _)| atributo(d[i..].split('>').next()?, "Value")?.parse::<f64>().ok()).fold(0.0, f64::max);
    let fim = fim.max(marcas.len() as f64 * 8.0).max(64.0);
    let mut melhor = (0.0, ev[0].1, 0.0);
    let mut total = 0.0;
    for (i, e) in ev.iter().enumerate() {
        let de = e.0.max(0.0);
        let ate = ev.get(i + 1).map_or(fim, |x| x.0.min(fim)).max(de);
        total += ate - de;
        if ev.get(i + 1).is_none_or(|x| (x.1 - e.1).abs() < 0.01) && ate - de > melhor.0 {
            melhor = (ate - de, e.1, de);
        }
    }
    let bpm = (melhor.1 * 1000.0).round() / 1000.0;
    // onde cairia a batida zero se o andamento fosse sempre esse
    let inicio = segundos(&ev, melhor.2) - melhor.2 * 60.0 / bpm - s0;
    Some(Projeto { bpm, num, den, inicio, varia: melhor.0 < total * 0.9, marcas })
}

/// Projeto do Ableton na pasta das faixas ou na de cima, desde que fale dessas faixas.
pub fn acha(pasta: &Path, arqs: &[PathBuf]) -> Option<Projeto> {
    let als = |p: &Path| -> Vec<PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|x| x.path()).filter(|x| x.extension().is_some_and(|e| e.eq_ignore_ascii_case("als"))).collect();
        v.sort();
        v
    };
    let mut v = als(pasta);
    if let Some(p) = pasta.parent() {
        v.extend(als(p));
        // faixas numa pasta e o projeto em outra, lado a lado
        if generica(&pasta.file_name().unwrap_or_default().to_string_lossy()) {
            let mut l: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|x| x.path()).filter(|x| x.is_dir() && x != pasta).take(20).collect();
            l.sort();
            l.iter().for_each(|x| v.extend(als(x)));
        }
    }
    v.into_iter().take(8).find_map(|a| {
        let mut d = Vec::new();
        flate2::read::MultiGzDecoder::new(std::fs::File::open(a).ok()?).take(300 << 20).read_to_end(&mut d).ok()?;
        let d = String::from_utf8_lossy(&d);
        let achou = arqs.iter().filter(|x| x.file_name().is_some_and(|n| d.contains(&com_xml(&n.to_string_lossy())))).count();
        if achou * 2 < arqs.len().max(1) {
            return None;
        }
        interpreta(&d)
    })
}

pub fn sem_acento(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ã' | 'â' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// "Pre Chorus 2" vira "Pré-refrão 2". None = marca que não é parte (contagem, vazia).
pub fn traduz(nome: &str) -> Option<String> {
    let limpo: String = sem_acento(nome).chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let p: Vec<&str> = limpo.split_whitespace().collect();
    if p.is_empty() {
        return None;
    }
    let junto = p.join(" ");
    let so_letras = |s: &str| s.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let tem = |l: &[&str]| p.iter().any(|x| l.contains(&so_letras(x).as_str()));
    if junto.starts_with("count") || tem(&["contagem", "click", "clique"]) || junto == "song end" || junto == "stop" {
        return None;
    }
    let pre = tem(&["pre", "prechorus", "prerefrao", "precoro"]);
    let base = if pre {
        "Pré-refrão"
    } else if tem(&["chorus", "refrain", "refrao", "coro", "estribillo", "hook"]) {
        if tem(&["final", "last", "ultimo"]) {
            return Some("Refrão final".into());
        }
        "Refrão"
    } else if tem(&["verse", "vers", "verso", "estrofe"]) {
        "Verso"
    } else if tem(&["bridge", "ponte", "puente"]) {
        "Ponte"
    } else if tem(&["intro", "introduction", "introducao"]) {
        "Intro"
    } else if tem(&["interlude", "interludio", "turnaround", "turn", "link"]) {
        "Interlúdio"
    } else if tem(&["instrumental", "inst"]) {
        "Instrumental"
    } else if tem(&["solo"]) {
        "Solo"
    } else if tem(&["tag", "vamp"]) {
        "Tag"
    } else if tem(&["ending", "outro", "end", "final", "fim", "coda"]) {
        "Final"
    } else if tem(&["ministracao", "exhortation", "ministry"]) {
        "Ministração"
    } else if tem(&["spontaneous", "espontaneo"]) {
        "Espontâneo"
    } else if tem(&["prayer", "oracao"]) {
        "Oração"
    } else {
        return Some(nome.trim().chars().take(40).collect());
    };
    let n = p.iter().find_map(|x| x.trim_start_matches(|c: char| !c.is_ascii_digit()).chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<u32>().ok());
    Some(match n {
        Some(n) if matches!(base, "Pré-refrão" | "Refrão" | "Verso" | "Ponte") => format!("{base} {n}"),
        _ => base.into(),
    })
}

/// Tom escrito de qualquer jeito, no jeito do app: "A#" vira "Bb", "tom D" vira "D".
pub fn tom(s: &str) -> Option<String> {
    let s = s.trim().trim_matches(|c| "()[]".contains(c)).trim();
    let s = ["tom ", "Tom ", "TOM ", "key ", "Key "].iter().find_map(|p| s.strip_prefix(p)).unwrap_or(s).trim();
    let mut c = s.chars();
    let n = c.next().filter(|c| ('A'..='G').contains(c))?;
    let resto: String = c.collect();
    let (ac, menor) = match resto.as_str() {
        "" => ("", ""),
        "m" | "min" => ("", "m"),
        "b" | "♭" => ("b", ""),
        "#" | "♯" => ("#", ""),
        "bm" | "♭m" => ("b", "m"),
        "#m" | "♯m" => ("#", "m"),
        _ => return None,
    };
    let certo = match format!("{n}{ac}").as_str() {
        "C#" => "Db".into(),
        "D#" => "Eb".into(),
        "F#" => "Gb".into(),
        "G#" => "Ab".into(),
        "A#" => "Bb".into(),
        "Cb" => "B".into(),
        "Fb" => "E".into(),
        x => x.to_string(),
    };
    Some(certo + menor)
}

#[derive(Default, Debug, PartialEq)]
pub struct DoNome {
    pub nome: String,
    pub tom: String,
    pub bpm: Option<f64>,
}

pub fn generica(n: &str) -> bool {
    let n: String = sem_acento(n).chars().filter(|c| c.is_alphanumeric()).collect();
    matches!(n.as_str(), "multitracks" | "multitrack" | "stems" | "stem" | "faixas" | "tracks" | "trilhas" | "audio" | "audios" | "audiofiles" | "wav" | "wavs" | "mp3" | "samples" | "imported" | "media" | "canais")
}

/// Nome da música, tom e BPM tirados da pasta. "MultiTracks" e parecidas usam a pasta de cima.
pub fn da_pasta(p: &Path) -> DoNome {
    let texto = |p: &Path| p.file_name().map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default();
    let primeiro = texto(p);
    let mut q = p;
    while generica(&texto(q)) {
        match q.parent() {
            Some(a) if !texto(a).is_empty() && !matches!(sem_acento(&texto(a)).as_str(), "downloads" | "desktop" | "documents" | "documentos" | "music" | "musicas" | "area de trabalho") => q = a,
            _ => break,
        }
    }
    let mut n = if generica(&texto(q)) { primeiro } else { texto(q) };
    // "fulano - pode" dentro de "fulano - pode morar aqui": a de fora tem o nome inteiro
    if let Some(a) = q.parent().map(texto).filter(|a| a.len() > n.len() && n.len() > 5 && a.starts_with(&n)) {
        n = a;
    }
    let r = do_texto(&n);
    if r.nome.is_empty() { DoNome { nome: if n.is_empty() { "Música".into() } else { n }, ..r } } else { r }
}

pub fn do_texto(n: &str) -> DoNome {
    let mut r = DoNome::default();
    let so_bpm = |x: &str| {
        let x = sem_acento(x);
        let v = x.trim().strip_suffix("bpm").or(x.trim().strip_prefix("bpm"))?.trim().replace(',', ".");
        v.parse::<f64>().ok().filter(|v| (20.0..=400.0).contains(v))
    };
    let mut ficam: Vec<&str> = vec![];
    let partes: Vec<&str> = n.split(['-', '_', '(', ')', '[', ']', '|']).map(str::trim).filter(|x| !x.is_empty()).collect();
    // "G# 68.00", "Tom G 72 bpm": tom e andamento no mesmo pedaço
    let tom_e_bpm = |x: &str| {
        let x = x.to_lowercase().strip_suffix("bpm").map_or(x, |y| &x[..y.len()]).trim();
        let (a, b) = x.rsplit_once(char::is_whitespace)?;
        let b = b.replace(',', ".").parse::<f64>().ok().filter(|v| (20.0..=400.0).contains(v))?;
        Some((tom(a)?, b))
    };
    for (i, x) in partes.iter().enumerate() {
        if let (true, true, true, Some((t, b))) = (i > 0, r.tom.is_empty(), r.bpm.is_none(), tom_e_bpm(x)) {
            (r.tom, r.bpm) = (t, Some(b));
        } else if let (None, Some(b)) = (r.bpm, so_bpm(x)) {
            r.bpm = Some(b);
        } else if let (true, true, Some(t)) = (i > 0, r.tom.is_empty(), tom(x)) {
            r.tom = t;
        } else {
            ficam.push(x);
        }
    }
    if r.bpm.is_none() && r.tom.is_empty() {
        return DoNome { nome: n.trim().into(), ..r }; // nada para tirar: fica como está
    }
    // "72 bpm" solto no fim do nome
    let mut nome = String::new();
    // Título-Álbum-Tom-BPM: o álbum sai
    if ficam.len() > 1 && partes.len() >= 4 && !n.contains(" - ") && !r.tom.is_empty() && r.bpm.is_some() {
        ficam.pop();
    }
    for x in ficam {
        if !nome.is_empty() {
            nome.push_str(" - ");
        }
        nome.push_str(x);
    }
    r.nome = nome;
    r
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn nomes() {
        let v = |n: &str| { let d = do_texto(n); (d.nome, d.tom, d.bpm) };
        assert_eq!(v("Melhor Lugar-Melhor Lugar-Eb-74.00bpm"), ("Melhor Lugar".into(), "Eb".into(), Some(74.0)));
        assert_eq!(v("Santo Pra Sempre - Tom A# - 72 BPM"), ("Santo Pra Sempre".into(), "Bb".into(), Some(72.0)));
        assert_eq!(v("Sobre as Aguas-Felipe Rodrigues- G# 68.00"), ("Sobre as Aguas - Felipe Rodrigues".into(), "Ab".into(), Some(68.0)));
        assert_eq!(v("Saudade - Bb 120 bpm"), ("Saudade".into(), "Bb".into(), Some(120.0)));
        assert_eq!(v("Salmo - Parte 23"), ("Salmo - Parte 23".into(), "".into(), None));
        assert_eq!(v("vs"), ("vs".into(), "".into(), None));
        assert_eq!(v("Bem-aventurados"), ("Bem-aventurados".into(), "".into(), None));
        assert_eq!(v("Ousado Amor (F#m)"), ("Ousado Amor".into(), "Gbm".into(), None));
        assert_eq!(da_pasta(Path::new("C:/x/Grande És Tu - G/MultiTracks")).nome, "Grande És Tu");
        assert_eq!(da_pasta(Path::new("C:/x/vs")).nome, "vs");
        assert_eq!(da_pasta(Path::new("C:/x/fulano - pode morar/fulano - pode")).nome, "fulano - pode morar");
        assert_eq!(da_pasta(Path::new("C:/Downloads/Stems")).nome, "Stems");
        for (a, b) in [("Verse 1", "Verso 1"), ("Pre Chorus", "Pré-refrão"), ("Pre-Chorus 2", "Pré-refrão 2"), ("Chorus 1", "Refrão 1"), ("Refrain", "Refrão"), ("Turnaround", "Interlúdio"), ("Ending", "Final"), ("Refrão 2", "Refrão 2"), ("Bridge 1b", "Ponte 1"), ("Final Chorus", "Refrão final"), ("Rap", "Rap"), ("Intro 2", "Intro")] {
            assert_eq!(traduz(a).as_deref(), Some(b), "{a}");
        }
        assert!(traduz("Count Off").is_none() && traduz(" ").is_none());
    }
    #[test]
    fn projeto_novo_e_antigo() {
        // Live 9 em diante: valor em Manual e automação separada
        let d = r#"<AudioClip Id="1" Time="4"></AudioClip><AutomationEnvelope Id="1"><PointeeId Value="8" /><FloatEvent Id="0" Time="-63072000" Value="120" /></AutomationEnvelope><Tempo><Manual Value="99" /><AutomationTarget Id="8"></AutomationTarget></Tempo><TimeSignature><Manual Value="200" /></TimeSignature><Locators><Locators><Locator Id="0"><Time Value="10" /><Name Value="Verse &amp; Tag" /></Locator></Locators></Locators>"#;
        let p = interpreta(d).unwrap();
        assert_eq!((p.bpm, p.num, p.den, p.varia), (120.0, 3, 4, false));
        assert_eq!(p.marcas, vec![("Verse & Tag".to_string(), 3.0)]);
        assert!((p.inicio + 2.0).abs() < 1e-9);
        // andamento que sobe em linha reta de 60 a 120 em 60 batidas: 60*ln(2) segundos
        assert!((segundos(&[(0.0, 60.0), (60.0, 120.0)], 60.0) - 60.0 * 2f64.ln()).abs() < 1e-6);
    }
}
