//! Troca a letra no Holyrics junto com a música, pela API que ele abre na rede.
//! Roda numa thread só dela: se o Holyrics travar ou sumir, o som nem fica sabendo.

use crate::biblioteca::{Letra, Slide, R};
use crate::motor::Painel;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Config {
    pub ligado: bool,
    pub endereco: String,
    pub token: String,
}

#[derive(Default)]
pub struct Holy {
    pub cfg: Mutex<Config>,
    pub letra: Mutex<Letra>,
    pub erro: Mutex<String>,
}

fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

fn sem_pedacos(mut b: &[u8]) -> Vec<u8> {
    let mut o = vec![];
    while let Some(i) = b.windows(2).position(|w| w == b"\r\n") {
        let n = usize::from_str_radix(String::from_utf8_lossy(&b[..i]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        let Some(c) = b.get(i + 2..i + 2 + n).filter(|_| n > 0) else { break };
        o.extend_from_slice(c);
        b = b.get(i + 4 + n..).unwrap_or(&[]);
    }
    o
}

pub fn chama(c: &Config, acao: &str, dados: Value) -> R<Value> {
    const FORA: &str = "Não achei o Holyrics nesse endereço. Ele está aberto, com o API Server ligado?";
    let end = c.endereco.trim().trim_start_matches("http://").trim_end_matches('/');
    let end = if end.is_empty() { "127.0.0.1:8091".to_string() } else if end.contains(':') { end.to_string() } else { format!("{end}:8091") };
    let token: String = c.token.trim().bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let alvo = end.to_socket_addrs().map_err(|_| FORA)?.find(|a| a.is_ipv4()).ok_or(FORA)?;
    let mut s = TcpStream::connect_timeout(&alvo, Duration::from_millis(1200)).map_err(|_| FORA)?;
    s.set_read_timeout(Some(Duration::from_secs(4))).map_err(e)?;
    s.set_write_timeout(Some(Duration::from_secs(2))).map_err(e)?;
    let corpo = dados.to_string();
    s.write_all(format!("POST /api/{acao}?token={token} HTTP/1.1\r\nHost: {end}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{corpo}", corpo.len()).as_bytes()).map_err(e)?;
    // lê até ter a resposta inteira, mesmo que ele deixe a ligação aberta
    let (mut b, mut p) = (vec![], [0u8; 16384]);
    let corpo = loop {
        let n = match s.read(&mut p) {
            Ok(n) => n,
            Err(_) if !b.is_empty() => 0,
            Err(_) => return Err("O Holyrics não respondeu".into()),
        };
        b.extend_from_slice(&p[..n]);
        if b.len() > 16 << 20 {
            return Err("Resposta grande demais".into());
        }
        if let Some(i) = b.windows(4).position(|w| w == b"\r\n\r\n") {
            let cab = String::from_utf8_lossy(&b[..i]).to_lowercase();
            let resto = &b[i + 4..];
            let tam = cab.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok());
            let picado = cab.contains("transfer-encoding: chunked");
            if n == 0 || tam.is_some_and(|t| resto.len() >= t) || (picado && resto.ends_with(b"0\r\n\r\n")) {
                break if picado { sem_pedacos(resto) } else { resto.to_vec() };
            }
        } else if n == 0 {
            return Err("O Holyrics não respondeu".into());
        }
    };
    let v: Value = serde_json::from_slice(&corpo).map_err(|_| "Esse endereço respondeu, mas não parece o Holyrics".to_string())?;
    if v["status"] == "ok" {
        return Ok(v["data"].clone());
    }
    let m = v["error"].as_str().map(str::to_string).unwrap_or_else(|| v["error"].to_string());
    Err(if m.contains("token") { "O Holyrics recusou o token. Confira o token e as permissões dele.".into() } else { format!("Holyrics: {m}") })
}

pub const PERMISSOES: &str = "SearchSong,GetSong,ShowSong,GetCurrentPresentation,ActionGoToIndex";

pub fn procura(c: &Config, texto: &str) -> R<Value> {
    let v = chama(c, "SearchSong", json!({"text": texto}))?;
    Ok(v.as_array().map(|l| l.iter().take(40).map(|x| json!({"id": texto_de(&x["id"]), "titulo": x["title"], "artista": x["artist"]})).collect()).unwrap_or(json!([])))
}

fn texto_de(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })
}

/// Slides na ordem em que passam (a mesma letra pode repetir).
pub fn letra(c: &Config, id: &str) -> R<Letra> {
    let v = chama(c, "GetSong", json!({"id": id}))?;
    let todos: Vec<Slide> = v["slides"]
        .as_array()
        .ok_or("Essa letra veio sem slides. O Holyrics precisa ser 2.21 ou mais novo.")?
        .iter()
        .map(|s| Slide { texto: texto_de(&s["text"]), parte: crate::projeto::traduz(s["slide_description"].as_str().unwrap_or("")).unwrap_or_default() })
        .collect();
    let ordem: Vec<usize> = v["order"].as_str().unwrap_or("").split(',').filter_map(|x| x.trim().parse::<usize>().ok()).filter(|i| (1..=todos.len()).contains(i)).collect();
    let slides: Vec<Slide> = if ordem.is_empty() { todos } else { ordem.iter().map(|i| todos[i - 1].clone()).collect() };
    if slides.is_empty() {
        return Err("Essa letra está vazia no Holyrics".into());
    }
    Ok(Letra { id: id.into(), titulo: texto_de(&v["title"]), slides, marcas: vec![] })
}

/// Slide que tem que estar na tela no ponto `q` da música.
pub fn slide_em(l: &Letra, q: i64) -> Option<usize> {
    l.marcas.iter().filter(|m| m.ini <= q).max_by_key(|m| m.ini).map(|m| m.slide)
}

/// Quantos slides a apresentação tem antes do primeiro da letra (o do título, por exemplo).
/// O tema pode mudar o texto (tudo em maiúsculas), então só letras e números contam.
fn quantos_antes(tela: &[String], l: &Letra) -> usize {
    let limpa = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let tela: Vec<String> = tela.iter().map(|s| limpa(s)).collect();
    let letra: Vec<String> = l.slides.iter().map(|s| limpa(&s.texto)).collect();
    let iguais = |a: usize| letra.iter().zip(&tela[a..]).filter(|(x, y)| !x.is_empty() && x == y).count();
    let (mut melhor, mut n) = (0, 0);
    for a in 0..tela.len().min(4) {
        if iguais(a) > n {
            (melhor, n) = (a, iguais(a));
        }
    }
    let titulo = limpa(&l.titulo);
    if n == 0 && !titulo.is_empty() && tela.first().is_some_and(|t| t.starts_with(&titulo)) { 1 } else { melhor }
}

/// Põe a música na tela e devolve quantos slides vêm antes do primeiro (capa, por exemplo).
fn mostra(c: &Config, l: &Letra, i: usize) -> R<usize> {
    let ve = || chama(c, "GetCurrentPresentation", json!({"include_slides": true}));
    let nossa = |v: &Value| v["type"] == "song" && (texto_de(&v["song_id"]) == l.id || texto_de(&v["id"]) == l.id);
    let mut v = ve()?;
    // a primeira apresentação demora a abrir, e até lá o Holyrics recusa a troca de slide
    let limite = Instant::now() + Duration::from_secs(4);
    if !nossa(&v) {
        chama(c, "ShowSong", json!({"id": l.id, "initial_index": i}))?;
    }
    loop {
        let r = if nossa(&v) {
            let tela: Vec<String> = v["slides"].as_array().map(|s| s.iter().map(|x| texto_de(&x["text"])).collect()).unwrap_or_default();
            let antes = quantos_antes(&tela, l);
            chama(c, "ActionGoToIndex", json!({"index": i + antes})).map(|_| antes)
        } else {
            Err("O Holyrics não abriu a letra".into())
        };
        if r.is_ok() || Instant::now() > limite {
            return r;
        }
        std::thread::sleep(Duration::from_millis(60));
        v = ve().unwrap_or(Value::Null);
    }
}

pub fn segue(h: Arc<Holy>, p: Arc<Painel>) {
    std::thread::spawn(move || {
        let mut antes: Option<usize> = None; // apresentação nossa no ar, com tantos slides antes
        let mut na_tela = None;
        let mut qual = String::new();
        let mut espera = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(40));
            let c = h.cfg.lock().unwrap().clone();
            let l = h.letra.lock().unwrap().clone();
            let rodando = p.tocando.load(Relaxed) && p.contando.load(Relaxed) <= 0;
            if !c.ligado || l.id.is_empty() || l.slides.is_empty() || !rodando {
                (antes, na_tela) = (None, None);
                if !c.ligado {
                    h.erro.lock().unwrap().clear();
                }
                continue;
            }
            if qual != l.id {
                (antes, na_tela) = (None, None);
                qual = l.id.clone();
            }
            // um respiro antes, porque o data show leva um instante para trocar
            let Some(s) = slide_em(&l, p.leitura.load(Relaxed) + 7200).filter(|s| *s < l.slides.len()) else { continue };
            if na_tela == Some(s) || Instant::now() < espera {
                continue;
            }
            let r = match antes {
                Some(a) => chama(&c, "ActionGoToIndex", json!({"index": s + a})).map(|_| a),
                None => mostra(&c, &l, s),
            };
            match r {
                Ok(a) => {
                    (antes, na_tela) = (Some(a), Some(s));
                    h.erro.lock().unwrap().clear();
                }
                Err(m) => {
                    antes = None;
                    *h.erro.lock().unwrap() = m;
                    espera = Instant::now() + Duration::from_secs(3);
                }
            }
        }
    });
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn pedacos_e_slides() {
        assert_eq!(sem_pedacos(b"4\r\nabcd\r\n2\r\nef\r\n0\r\n\r\n"), b"abcdef");
        let m = |ini, slide| crate::biblioteca::Marca { ini, slide };
        let l = Letra { marcas: vec![m(100, 0), m(300, 2), m(200, 1)], ..Default::default() };
        assert_eq!([50, 100, 250, 900].map(|q| slide_em(&l, q)), [None, Some(0), Some(1), Some(2)]);
    }

    #[test]
    fn desconta_o_slide_do_titulo() {
        let sl = |t: &str| Slide { texto: t.into(), parte: String::new() };
        let l = Letra { titulo: "Canção Exemplo".into(), slides: vec![sl("primeira linha é\nassim"), sl("segunda"), sl("segunda")], ..Default::default() };
        let q = |t: &[&str]| quantos_antes(&t.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &l);
        assert_eq!(q(&["Canção Exemplo\nAutor", "PRIMEIRA LINHA É\nASSIM", "SEGUNDA", "SEGUNDA", ""]), 1);
        assert_eq!(q(&["primeira linha é assim", "segunda", "segunda"]), 0);
        assert_eq!(q(&["CANÇÃO EXEMPLO", "outra coisa"]), 1);
        assert_eq!(q(&[]), 0);
    }

    /// Com o Holyrics aberto e nada na tela dele:
    /// HOLY_JSON=<Documentos/Multitrack/holyrics.json> HOLY_LETRA=<nome> cargo test ao_vivo -- --ignored --nocapture
    #[test]
    #[ignore]
    fn ao_vivo() {
        let c: Config = serde_json::from_slice(&std::fs::read(std::env::var("HOLY_JSON").unwrap()).unwrap()).unwrap();
        let id = texto_de(&procura(&c, &std::env::var("HOLY_LETRA").unwrap()).unwrap()[0]["id"]);
        let l = letra(&c, &id).unwrap();
        println!("antes: {}", chama(&c, "GetCurrentPresentation", json!({})).unwrap()["name"]);
        for i in [2, 4, 0] {
            let t = Instant::now();
            let a = mostra(&c, &l, i).unwrap();
            println!("slide {} em {} ms, {a} antes", i + 1, t.elapsed().as_millis());
            std::thread::sleep(Duration::from_millis(400));
            let v = chama(&c, "GetCurrentPresentation", json!({"include_slides": true})).unwrap();
            let n = v["slide_number"].as_u64().unwrap() as usize;
            assert_eq!(texto_de(&v["slides"][n - 1]["text"]).to_lowercase(), l.slides[i].texto.to_lowercase());
        }
    }
}
