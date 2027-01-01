//! A pasta de cifras da igreja: um PDF com uma música por página. O texto sai por `folha.rs` e vira um índice.

use crate::biblioteca::{grava, R};
use crate::cifra;
use crate::projeto::{sem_acento, tom};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MAIOR: u64 = 40 << 20;
const MAIOR_TEXTO: u64 = 20 << 20;
/// abaixo disto a música não tem cifra parecida
pub const FRACA: u32 = 50;
const FOTO: &str = "Não achei letras nesse PDF. Ele parece feito de fotos, e assim não dá para ler as cifras.";
const LIXO: [&str; 26] = ["mt", "multitrack", "multitracks", "multi", "track", "tracks", "vs", "stems", "playback", "bpm", "tom", "oficial", "official", "video", "clipe", "live", "voz", "guia", "original", "cover", "feat", "ft", "audio", "son", "session", "medley"];
const COMUNS: [&str; 40] = ["a", "o", "e", "as", "os", "de", "do", "da", "dos", "das", "em", "no", "na", "nos", "nas", "um", "uma", "que", "eu", "tu", "te", "me", "se", "ao", "aos", "pra", "para", "por", "com", "teu", "tua", "meu", "minha", "sou", "es", "foi", "vou", "mais", "nao", "the"];

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Pagina {
    pub pagina: usize,
    pub numero: u32,
    pub titulo: String,
    /// o tom que soa; vazio se a página não diz
    pub tom: String,
    pub capo: u8,
    pub texto: String,
}
#[derive(Serialize, Deserialize, Default)]
pub struct Pasta {
    pub nome: String,
    /// ms desde 1970
    pub quando: u64,
    pub paginas: Vec<Pagina>,
}

const TONS: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];
fn altura(t: &str) -> Option<(i32, bool)> {
    let me = t.ends_with('m');
    Some((TONS.iter().position(|x| *x == t.trim_end_matches('m'))? as i32, me))
}
fn mais(t: &str, n: i32) -> String {
    altura(t).map_or(String::new(), |(k, me)| format!("{}{}", TONS[(k + n).rem_euclid(12) as usize], if me { "m" } else { "" }))
}
/// Semitons, de -6 a 6, para a música no tom `musica` soar como a cifra escrita em `cifra` com esse capo.
/// Mesma nota (D e Dm) ou relativo (C e Am) não pede mudança: é a mesma altura, lida de outro jeito.
pub fn semis_ate(musica: &str, cifra: &str, capo: u8) -> Option<i32> {
    let ((m, mm), (c, cm)) = (altura(musica)?, altura(cifra)?);
    let c = c + capo as i32;
    let maior = |k: i32, me: bool| if me { k + 3 } else { k };
    let d = if (c - m).rem_euclid(12) == 0 { 0 } else { (maior(c, cm) - maior(m, mm)).rem_euclid(12) };
    Some(if d > 6 { d - 12 } else { d })
}

impl Pagina {
    /// (tom em que os acordes estão escritos, os acordes concordam com ele?)
    pub fn escrito(&self) -> (String, bool) {
        let pelos_acordes = cifra::le(&self.texto).tom;
        if self.tom.is_empty() {
            return (pelos_acordes, true);
        }
        let e = mais(&self.tom, -(self.capo as i32));
        // o menor e o relativo maior usam os mesmos acordes
        let maior = |t: &str| altura(t).map(|(k, me)| if me { (k + 3) % 12 } else { k });
        // o palpite pelos acordes às vezes cai no tom vizinho; o que não pode é eles já estarem no tom que soa
        let certo = match (maior(&pelos_acordes), maior(&e), maior(&self.tom)) {
            (Some(p), Some(e), soa) => p == e || (matches!((p - e).rem_euclid(12), 5 | 7) && Some(p) != soa),
            _ => true,
        };
        (e, certo)
    }
    pub fn soa(&self) -> String {
        if self.tom.is_empty() { mais(&self.escrito().0, self.capo as i32) } else { self.tom.clone() }
    }
    pub fn mostra(&self) -> Value {
        let (escrito, confere) = self.escrito();
        json!({"pagina": self.pagina, "titulo": self.titulo, "tom": self.soa(), "capo": self.capo, "escrito": escrito, "confere": confere})
    }
}

fn sem_repetido<'a>(l: &'a str, n: &str) -> &'a str {
    let l = l.trim();
    l.strip_suffix(n).filter(|x| x.ends_with("  ")).unwrap_or(l).trim()
}
/// "361 - EMAÚS (B)" dá (361, "EMAÚS (B)").
fn cabeca(l: &str) -> Option<(u32, String)> {
    let l = l.trim();
    let n: String = l.chars().take_while(|c| c.is_ascii_digit()).collect();
    if n.is_empty() || n.len() > 4 {
        return None;
    }
    let r = l[n.len()..].trim_start();
    let r = r.strip_prefix(['-', '–', '—', '.', ')'])?.trim();
    // o número da página às vezes se repete no fim da linha
    let r = sem_repetido(r, &n);
    r.chars().any(char::is_alphabetic).then(|| (n.parse().unwrap_or(0), r.to_string()))
}

fn capotraste(l: &str) -> Option<u8> {
    let s = sem_acento(l);
    let (_, r) = s.split_once("capotraste").or_else(|| s.trim().starts_with("capo ").then(|| s.split_once("capo")).flatten())?;
    let n: String = r.chars().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
    n.parse().ok().filter(|n| (1..=11).contains(n) && l.trim().chars().count() < 50)
}

/// Uma página: (número, título, tom, capo, texto), ou só o texto se ela não tem título.
fn le_pagina(p: &str) -> (Option<(u32, String)>, String, u8, String) {
    let ls: Vec<&str> = p.lines().map(str::trim_end).collect();
    let cheias: Vec<usize> = (0..ls.len()).filter(|&i| !ls[i].trim().is_empty()).take(6).collect();
    let mut tira: HashSet<usize> = HashSet::new();
    let (mut titulo, mut t) = (None, String::new());
    if let Some((k, (n, mut nome))) = cheias.iter().take(4).enumerate().find_map(|(k, &i)| Some((k, cabeca(ls[i])?))) {
        tira.insert(cheias[k]);
        // "TÍTULO A / TÍTULO B /" continua na linha de baixo
        for &i in &cheias[k + 1..] {
            if !nome.ends_with('/') {
                break;
            }
            nome = format!("{nome} {}", sem_repetido(ls[i], &n.to_string()));
            tira.insert(i);
        }
        if let Some((a, x)) = nome.strip_suffix(')').and_then(|x| x.rsplit_once('(')).and_then(|(a, x)| Some((a.trim().to_string(), tom(x)?))) {
            (nome, t) = (a, x);
        }
        // "LONGE - Parte 2" é a mesma música que "LONGE - Parte 1"
        let ps: Vec<&str> = nome.split_whitespace().collect();
        if let [antes @ .., parte, n] = ps.as_slice() {
            if parte.eq_ignore_ascii_case("parte") && n.parse::<u32>().is_ok() {
                nome = antes.join(" ").trim_end_matches([' ', '-', '–', '/']).to_string();
            }
        }
        titulo = Some((n, nome.trim_end_matches([' ', '/']).split_whitespace().collect::<Vec<_>>().join(" ")));
    }
    let mut capo = 0;
    for (i, l) in ls.iter().enumerate() {
        if let Some(n) = capotraste(l) {
            capo = if capo == 0 { n } else { capo };
            tira.insert(i);
        } else if !l.trim().is_empty() && l.trim().chars().all(|c| c.is_ascii_digit()) {
            tira.insert(i);
        }
    }
    // o PDF põe uma linha em branco entre todas: só um vão maior separa estrofes
    let (mut texto, mut vao, mut vaos, mut cheia) = (vec![], 0, 0, 0);
    let margem = ls.iter().enumerate().filter(|(i, l)| !tira.contains(i) && !l.trim().is_empty()).map(|(_, l)| l.chars().take_while(|c| *c == ' ').count()).min().unwrap_or(0);
    for (i, l) in ls.iter().enumerate() {
        if tira.contains(&i) {
            continue;
        }
        if l.trim().is_empty() {
            vao += 1;
            continue;
        }
        if !texto.is_empty() {
            cheia += 1;
            vaos += (vao > 0) as usize;
        }
        texto.push((vao, l.chars().skip(margem).collect::<String>()));
        vao = 0;
    }
    let normal = (vaos * 2 > cheia) as usize;
    let texto = texto.into_iter().enumerate().map(|(i, (v, l))| if i > 0 && v > normal { format!("\n{l}") } else { l }).collect::<Vec<_>>().join("\n");
    (titulo, t, capo, cifra::limpa(&texto))
}

/// O texto de uma foto, com título, tom e capotraste separados como numa página da pasta.
pub fn da_foto(t: &str, duvidas: serde_json::Value) -> serde_json::Value {
    let (titulo, tom, capo, mut texto) = le_pagina(t);
    let l = cifra::le(&texto);
    let mut titulo = titulo.map(|t| t.1);
    if titulo.is_none() {
        (titulo, texto) = sem_titulo(&texto, &l);
    }
    let tom = if tom.is_empty() { l.tom } else { tom };
    serde_json::json!({"titulo": titulo, "tom": tom, "capo": if capo == 0 { l.capo } else { capo }, "texto": texto, "duvidas": duvidas})
}

/// O nome da música (e o do autor) no alto da folha não é letra: uma ou duas linhas soltas antes do primeiro acorde.
fn sem_titulo(t: &str, l: &cifra::Lida) -> (Option<String>, String) {
    let ls: Vec<&str> = t.split('\n').collect();
    let ate = ls.iter().position(|x| !x.trim().is_empty() && cifra::e_de_acordes(x)).unwrap_or(0);
    let alto: Vec<&cifra::Linha> = l.linhas.iter().filter(|x| x.i < ate).collect();
    let solta = |i: usize| ls[i].trim().is_empty() || !alto.iter().any(|x| x.i == i);
    match alto.as_slice() {
        v @ ([_] | [_, _]) if v.iter().all(|x| x.tipo == "verso" && x.acordes.is_empty()) && v[v.len() - 1].i + 1 < ate && solta(v[v.len() - 1].i + 1) => {
            let nome = v.iter().map(|x| x.texto.trim()).collect::<Vec<_>>().join(" / ");
            let fica: Vec<&str> = (0..ls.len()).filter(|i| !v.iter().any(|x| x.i == *i)).map(|i| ls[i]).collect();
            (Some(nome), fica.join("\n").trim_start_matches('\n').to_string())
        }
        _ => (None, t.to_string()),
    }
}

/// O índice, a partir do texto do PDF (páginas separadas por `\f`).
pub fn le(texto: &str) -> Vec<Pagina> {
    let mut v: Vec<Pagina> = vec![];
    for (i, p) in texto.split('\u{c}').enumerate() {
        let (titulo, tom, capo, texto) = le_pagina(p);
        let mesma = match (&titulo, v.last()) {
            (None, Some(_)) => true,
            // "Parte 1" e "Parte 2" em páginas seguidas
            (Some((n, t)), Some(u)) => sem_acento(t) == sem_acento(&u.titulo) || (*n == u.numero && parentes(t, &u.titulo)),
            _ => false,
        };
        if texto.trim().is_empty() && titulo.is_none() {
            continue;
        }
        if mesma {
            let u = v.last_mut().unwrap();
            u.texto = format!("{}\n\n{texto}", u.texto).trim_matches('\n').into();
            u.capo = if u.capo == 0 { capo } else { u.capo };
            u.tom = if u.tom.is_empty() { tom } else { std::mem::take(&mut u.tom) };
        } else if let Some((numero, titulo)) = titulo {
            v.push(Pagina { pagina: i + 1, numero, titulo, tom, capo, texto });
        }
    }
    v.retain(|p| !p.texto.trim().is_empty() && p.texto.len() <= cifra::MAIOR);
    v
}
fn parentes(a: &str, b: &str) -> bool {
    let (a, b) = (palavras(a), palavras(b));
    a.iter().any(|x| b.contains(x))
}

fn palavras(s: &str) -> Vec<String> {
    sem_acento(s).split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).map(str::to_string).collect()
}
/// O nome da música sem o que é da gravação: `MT_`, `bpm138`, "Ao Vivo"...
pub fn sem_lixo(s: &str) -> Vec<String> {
    let v = palavras(s);
    let mut o = vec![];
    for (i, p) in v.iter().enumerate() {
        let vivo = (p == "vivo" && i > 0 && v[i - 1] == "ao") || (p == "ao" && v.get(i + 1).is_some_and(|x| x == "vivo"));
        let numero = p.trim_start_matches("bpm").trim_end_matches("bpm").chars().all(|c| c.is_ascii_digit());
        if !vivo && !numero && !LIXO.contains(&p.as_str()) {
            o.push(p.clone());
        }
    }
    o
}

impl Pasta {
    pub fn info(&self) -> Value {
        json!({"nome": self.nome, "musicas": self.paginas.len(), "quando": self.quando})
    }
    pub fn pagina(&self, n: usize) -> R<&Pagina> {
        self.paginas.iter().find(|p| p.pagina == n).ok_or("Essa página não está mais na pasta de cifras".into())
    }
    /// As cifras de nome parecido, da melhor para a pior, com nota de 0 a 100.
    pub fn procura(&self, nome: &str) -> Vec<(u32, &Pagina)> {
        let titulos: Vec<Vec<Vec<String>>> = self.paginas.iter().map(|p| {
            let mut v: Vec<Vec<String>> = p.titulo.split(['/', '+']).map(palavras).filter(|x| !x.is_empty()).collect();
            if v.len() > 1 {
                v.push(palavras(&p.titulo));
            }
            v
        }).collect();
        // palavra que aparece em muitos títulos diz pouco
        let mut vezes: HashMap<&str, usize> = HashMap::new();
        for t in &titulos {
            t.iter().flatten().map(String::as_str).collect::<HashSet<_>>().into_iter().for_each(|p| *vezes.entry(p).or_default() += 1);
        }
        let n = self.paginas.len().max(1) as f32;
        let peso = |p: &str| {
            let raro = (n / (1 + vezes.get(p).copied().unwrap_or(0)) as f32).max(1.0).ln() / n.ln().max(1.0);
            (if COMUNS.contains(&p) { 0.15 } else { 0.4 + 0.6 * raro }) + 0.001
        };
        let todo = sem_lixo(nome);
        // "Música - Artista", "Música + Medley", "MT_Nome__Artista"
        let marcado = nome.replace("__", "|").replace(" - ", "|").replace(" – ", "|");
        let mut pedacos: Vec<Vec<String>> = marcado.split(['|', '+', '/', '(', ')', '[', ']']).map(sem_lixo).filter(|x| !x.is_empty()).collect();
        pedacos.push(todo.clone());
        pedacos.push(palavras(nome)); // "medley" ou "voz" podem ser do título
        let soma = |v: &[String]| v.iter().map(|p| peso(p)).sum::<f32>();
        let comum = |a: &[String], b: &[String]| {
            let mut livres: Vec<&String> = b.iter().collect();
            a.iter().filter_map(|p| {
                let i = livres.iter().position(|q| cifra::parecida(p, q))?;
                let q = livres.remove(i);
                Some(peso(p) * if p == q { 1.0 } else { 0.9 })
            }).sum::<f32>()
        };
        let mut v: Vec<(u32, &Pagina)> = self.paginas.iter().zip(&titulos).filter_map(|(p, ts)| {
            let mut nota = 0f32;
            for t in ts {
                for q in &pedacos {
                    nota = nota.max(2.0 * comum(q, t) / (soma(q) + soma(t)));
                }
                // título inteiro no meio do nome, sem nada separando do artista
                let fortes = t.iter().filter(|p| !COMUNS.contains(&p.as_str())).count();
                if (fortes >= 2 || t.len() >= 3) && todo.windows(t.len()).any(|w| w.iter().zip(t).all(|(a, b)| cifra::parecida(a, b))) {
                    nota = nota.max(0.9);
                }
            }
            let nota = (nota * 100.0).round().min(100.0) as u32;
            (nota >= FRACA).then_some((nota, p))
        }).collect();
        v.sort_by_key(|(n, p)| (std::cmp::Reverse(*n), p.pagina));
        // com uma certeza na mão, os palpites fracos só atrapalham
        let corte = v.first().map_or(0, |x| if x.0 >= 85 { 60 } else { FRACA });
        v.retain(|x| x.0 >= corte);
        v.truncate(8);
        v
    }
}

/// Grava o PDF em pedaços, conferindo o começo. Quem chama apaga o arquivo se der erro.
pub fn recebe(de: &mut dyn Read, para: &Path, prazo: Duration, aviso: &dyn Fn(u64)) -> R<()> {
    let erro = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::StorageFull => "O disco está cheio".to_string(),
        _ => "O envio parou no meio. Tente de novo.".to_string(),
    };
    let fim = Instant::now() + prazo;
    let mut a = std::fs::File::create(para).map_err(|e| e.to_string())?;
    let (mut b, mut total, mut comeco) = (vec![0u8; 64 << 10], 0u64, vec![]);
    loop {
        let n = de.read(&mut b).map_err(erro)?;
        if n == 0 {
            break;
        }
        if comeco.len() < 1024 {
            comeco.extend_from_slice(&b[..n.min(1024)]);
            if comeco.len() >= 5 && !comeco.windows(5).any(|w| w == b"%PDF-") && comeco.len() >= 1024 {
                break;
            }
        }
        total += n as u64;
        if total > MAIOR {
            return Err("Esse PDF é grande demais. O limite é 40 MB.".into());
        }
        if Instant::now() > fim {
            return Err("O envio demorou demais. Tente de novo mais perto do Wi-Fi.".into());
        }
        a.write_all(&b[..n]).map_err(erro)?;
        aviso(total);
    }
    if !comeco.windows(5).any(|w| w == b"%PDF-") {
        return Err("Esse arquivo não é um PDF".into());
    }
    a.sync_all().map_err(erro)
}

/// O texto do PDF, lido por outra cópia do programa: em prioridade baixa, com prazo e limite de memória e de tamanho.
fn extrai(pdf: &Path, txt: &Path) -> R<String> {
    if cfg!(test) {
        return crate::folha::le(pdf);
    }
    filho("--le-pdf", pdf, txt)?;
    texto_de(txt)
}
fn texto_de(txt: &Path) -> R<String> {
    if txt.metadata().map_or(true, |m| m.len() > MAIOR_TEXTO) {
        return Err(RUIM.into());
    }
    Ok(String::from_utf8_lossy(&std::fs::read(txt).map_err(|e| e.to_string())?).into_owned())
}
const RUIM: &str = "Não consegui ler esse PDF. Ele pode estar com defeito ou com senha.";
fn filho(que: &str, pdf: &Path, sai: &Path) -> R<()> {
    let eu = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let mut c = {
        let mut c = Command::new("prlimit");
        c.args(["--as=1073741824", "--fsize=20971520", "--core=0", "nice", "-n", "15"]).arg(eu);
        c
    };
    #[cfg(not(unix))]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(eu);
        c.creation_flags(0x0800_4000); // sem janela preta, prioridade baixa
        c
    };
    let mut f = c.arg(que).arg(pdf).arg(sai).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|_| "Não consegui abrir o leitor de PDF")?;
    #[cfg(windows)]
    let _cerca = crate::compacto::Cerca::nova(&mut f, 1 << 30)?;
    let fim = Instant::now() + Duration::from_secs(180);
    let r = loop {
        if let Some(r) = f.try_wait().map_err(|e| e.to_string())? {
            break r;
        }
        if Instant::now() > fim {
            let _ = f.kill();
            let _ = f.wait();
            return Err("Esse PDF demorou demais para ser lido".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if r.success() { Ok(()) } else { Err(RUIM.into()) }
}

/// Uma cifra avulsa em PDF: `Ok(Ok(texto))`, ou as folhas escaneadas, para o leitor de fotos.
pub fn avulsa(pdf: &Path, dir: &Path) -> R<Result<Value, Vec<std::path::PathBuf>>> {
    let txt = dir.join("cifra.txt");
    let t = if cfg!(test) {
        crate::folha::le_avulsa(pdf)?
    } else {
        filho("--le-cifra-pdf", pdf, &txt)?;
        texto_de(&txt)?
    };
    let folhas: Vec<&str> = t.split('\u{c}').map(|p| p.trim_matches('\n')).filter(|p| !p.trim().is_empty()).collect();
    if folhas.iter().flat_map(|p| p.lines()).filter(|l| !l.trim().is_empty()).count() >= 3 {
        if folhas.len() > crate::folha::FOLHAS {
            return Err(format!("Esse PDF tem {} páginas. Para uma pasta com várias músicas, use \"Trocar a cifra\" e depois \"Trocar a pasta de louvor\".", folhas.len()));
        }
        // letras que o PDF junta num desenho só
        let t = crate::folha::junta(folhas.into_iter().map(str::to_string)).replace('\u{fb01}', "fi").replace('\u{fb02}', "fl").replace('\u{fb00}', "ff").replace('♯', "#").replace('♭', "b");
        return Ok(Ok(da_foto(&t, json!([]))));
    }
    if cfg!(test) {
        crate::folha::tira_fotos(pdf, dir)?;
    } else {
        filho("--fotos-do-pdf", pdf, dir)?;
    }
    let v: Vec<_> = (0..crate::folha::FOLHAS).map(|i| dir.join(format!("folha-{i}"))).take_while(|p| p.exists()).collect();
    if v.is_empty() {
        return Err("Esse PDF não tem letras para ler. Tire uma foto da folha, ou um print da tela, e use \"Foto ou PDF da cifra\".".into());
    }
    Ok(Err(v))
}

/// Lê o PDF que chegou, guarda a cópia e o índice em `dir`. A pasta antiga vale até o fim.
pub fn guarda(dir: &Path, chegou: &Path, nome: &str) -> R<Pasta> {
    let txt = dir.join("chegando.txt");
    let t = extrai(chegou, &txt);
    let _ = std::fs::remove_file(&txt);
    let paginas = le(&t?);
    if paginas.iter().filter(|p| p.texto.lines().count() >= 3).count() == 0 {
        return Err(FOTO.into());
    }
    let nome: String = nome.chars().filter(|c| !c.is_control()).take(120).collect();
    let quando = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let p = Pasta { nome, quando, paginas };
    std::fs::rename(chegou, dir.join("pasta.pdf")).map_err(|e| e.to_string())?;
    grava(&dir.join("indice.json"), &serde_json::to_vec(&p).map_err(|e| e.to_string())?)?;
    Ok(p)
}
pub fn guardada(dir: &Path) -> Option<Pasta> {
    serde_json::from_slice(&std::fs::read(dir.join("indice.json")).ok()?).ok()
}

#[cfg(test)]
pub mod teste {
    use super::*;

    // cifras inventadas, no formato da pasta de verdade
    pub const TEXTO: &str = "                                   12\n\n      12 - RIO DE LUZ (B)\n\n        Capotraste na 4ª casa\n\nG          D\n\nVem o rio de luz\n\nEm         C9     G/B\n\nVem lavar a rua (2x)\n\nBA   D4\n\nTudo novo!!!\n\u{c}  13- CASA ABERTA / MESA POSTA /\n  PÃO QUENTE (F#m)          13\n\nF#m    D\n\nCasa aberta\n\u{c}   14- LONGE - Parte 1      14\n\nC   G\n\nLonge eu fui\n\u{c}   14- LONGE - Parte 2      14\n\nC   G\n\nVoltei\n\u{c}15 - O MONTE E O VALE\n\nC   G\n\nSubi o monte\n\u{c}16 - CANTO DO VALE (OUTRO DIA)\n\nCapotraste 2º Casa\n\nC  F  G  C\n\nCanta o vale\n\u{c}";

    fn pasta() -> Pasta {
        Pasta { nome: "Teste".into(), quando: 1, paginas: le(TEXTO) }
    }

    #[test]
    fn le_as_paginas() {
        let v = le(TEXTO);
        let r: Vec<_> = v.iter().map(|p| (p.pagina, p.numero, p.titulo.as_str(), p.tom.as_str(), p.capo)).collect();
        assert_eq!(r, [(1, 12, "RIO DE LUZ", "B", 4), (2, 13, "CASA ABERTA / MESA POSTA / PÃO QUENTE", "Gbm", 0), (3, 14, "LONGE", "", 0), (5, 15, "O MONTE E O VALE", "", 0), (6, 16, "CANTO DO VALE (OUTRO DIA)", "", 2)]);
        assert_eq!(v[0].texto, "G          D\nVem o rio de luz\nEm         C9     G/B\nVem lavar a rua (2x)\nBA   D4\nTudo novo!!!");
        assert_eq!(v[2].texto, "C   G\nLonge eu fui\n\nC   G\nVoltei");
        assert_eq!((v[0].escrito(), v[0].soa().as_str()), (("G".into(), true), "B"));
        assert_eq!((v[4].escrito(), v[4].soa().as_str()), (("C".into(), true), "D"));
        // a folha diz B, mas os acordes são de outro tom
        assert!(!Pagina { capo: 1, ..v[0].clone() }.escrito().1);
        let l = cifra::le(&v[0].texto).linhas;
        assert_eq!(l.iter().map(|x| (x.texto.as_str(), x.acordes.len())).collect::<Vec<_>>(), [("Vem o rio de luz", 2), ("Vem lavar a rua (2x)", 3), ("Tudo novo!!!", 3)]);
    }
    #[test]
    fn procura_pelo_nome() {
        let p = pasta();
        let acha = |n: &str| p.procura(n).first().map(|x| x.1.pagina);
        for (n, pagina) in [("Rio de Luz", 1), ("MT_Rio_de_Luz__Fulano_e_Sicrano-Ao-Vivo", 1), ("Fulano - Rio de Luz bpm138", 1), ("Rio de Luz Fulano Beltrano", 1), ("Mesa Posta + Medley", 2), ("quente pão", 2), ("Longe - Banda - MultiTrack", 3), ("O Vale e o Monte", 5)] {
            assert_eq!(acha(n), Some(pagina), "{n} {:?}", p.procura(n));
        }
        for n in ["Saudade - Fulano", "O", "", "MultiTrack bpm 90", "Luzia"] {
            assert_eq!(acha(n), None, "{n}");
        }
        assert_eq!(p.procura("Rio de Luz")[0].0, 100);
    }
    #[test]
    fn recebe_so_pdf() {
        let (c, _) = crate::explorador::teste::casa("recebe");
        let vai = |b: &[u8]| recebe(&mut &b[..], &c.0.join("a.pdf"), Duration::from_secs(5), &|_| {});
        assert!(vai(b"%PDF-1.4 oi").is_ok());
        assert_eq!(vai(b"").unwrap_err(), "Esse arquivo não é um PDF");
        assert_eq!(vai(&vec![b'x'; 200_000]).unwrap_err(), "Esse arquivo não é um PDF");
        let mut grande = std::io::Cursor::new(b"%PDF-1.4".to_vec()).chain(std::io::repeat(b' '));
        assert!(recebe(&mut grande, &c.0.join("a.pdf"), Duration::from_secs(60), &|_| {}).unwrap_err().contains("40 MB"));
    }
    /// PDF de verdade, com uma música inventada por página.
    pub fn pdf(paginas: &[&[&str]]) -> Vec<u8> {
        let n = paginas.len();
        let mut o = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Count {n} /Kids [{}] >>", (0..n).map(|i| format!("{} 0 R", 4 + i * 2)).collect::<Vec<_>>().join(" ")), "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>".into()];
        for (i, p) in paginas.iter().enumerate() {
            o.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + i * 2));
            let s = format!("BT /F1 10 Tf 24 TL 40 780 Td {} ET", p.iter().map(|l| format!("({}) Tj T*", l.replace('(', "\\(").replace(')', "\\)"))).collect::<Vec<_>>().join(" "));
            o.push(format!("<< /Length {} >>\nstream\n{s}\nendstream", s.len()));
        }
        let mut b = b"%PDF-1.4\n".to_vec();
        let mut onde = vec![];
        for (i, x) in o.iter().enumerate() {
            onde.push(b.len());
            b.extend(format!("{} 0 obj\n{x}\nendobj\n", i + 1).bytes());
        }
        let x = b.len();
        b.extend(format!("xref\n0 {}\n0000000000 65535 f \n{}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n", o.len() + 1, onde.iter().map(|p| format!("{p:010} 00000 n \n")).collect::<String>(), o.len() + 1).bytes());
        b
    }
}
