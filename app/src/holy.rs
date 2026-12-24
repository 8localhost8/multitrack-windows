//! Troca a letra no Holyrics junto com a música, pela API que ele abre na rede.
//! Roda numa thread só dela: se o Holyrics travar ou sumir, o som nem fica sabendo.

use crate::biblioteca::{Letra, Slide, R, SEM_LETRA};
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
    /// música aberta no programa
    pub aberta: Mutex<String>,
    /// título para mostrar agora; texto vazio = desistiu da troca
    pub titulo: Mutex<Option<Titulo>>,
}

pub struct Titulo {
    pub texto: String,
    pub musica: String,
    /// letra do Holyrics ligada à música; vazio = procura pelo nome
    pub letra: String,
    /// 0 = fica até a letra entrar
    pub segundos: u64,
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

pub const PERMISSOES: &str = "SearchSong,GetSong,ShowSong,GetCurrentPresentation,ActionGoToIndex,SetF9,ShowQuickPresentation,CloseCurrentPresentation";
/// as que chegaram na 0.7.1: quem já tinha o token precisa liberar
const NOVAS: &str = "SetF9,ShowQuickPresentation,CloseCurrentPresentation";

/// Falta de permissão vira uma explicação do que fazer.
fn explica(c: &Config, m: String) -> String {
    if sem_ligacao(&m) || chama(c, "CheckPermissions", json!({"actions": NOVAS})).is_ok() {
        return m;
    }
    format!("Falta liberar no token do Holyrics: {}", NOVAS.replace(',', ", "))
}
fn sem_ligacao(m: &str) -> bool {
    m.starts_with("Não achei") || m.contains("não respondeu")
}

/// O que está na tela fazendo papel de título.
enum NoAr {
    /// a capa da própria letra, com o tema e o artista
    Capa(String),
    /// sem letra com esse nome no Holyrics: só o texto
    Texto(String),
}

/// Mostra o título como o Holyrics faz com dois cliques na letra: a capa dela.
fn poe_titulo(c: &Config, t: &Titulo) -> R<NoAr> {
    // com a letra escondida o título não apareceria; sem essa permissão, tenta assim mesmo
    let _ = chama(c, "SetF9", json!({"enable": false}));
    let capa = |id: &str| match mostra(c, &letra(c, id)?, None) {
        Ok(0) => Err("sem capa".to_string()),
        r => r,
    };
    let mut id = t.letra.clone();
    if id.is_empty() {
        let v = procura(c, &t.texto)?;
        id = v.as_array().and_then(|l| l.iter().find(|x| limpa(x["titulo"].as_str().unwrap_or("")) == limpa(&t.texto))).map(|x| texto_de(&x["id"])).unwrap_or_default();
    }
    if !id.is_empty() && capa(&id).is_ok() {
        return Ok(NoAr::Capa(id));
    }
    // < e > seriam lidos como formatação
    let texto = t.texto.replace(['<', '>'], "");
    chama(c, "ShowQuickPresentation", json!({"text": texto})).map_err(|m| explica(c, m))?;
    Ok(NoAr::Texto(texto))
}

/// Tira o título, mas só se ainda é ele que está na tela.
fn tira_titulo(c: &Config, t: &NoAr) -> R<()> {
    let v = chama(c, "GetCurrentPresentation", json!({"include_slides": true}))?;
    let nosso = match t {
        NoAr::Texto(t) => v["type"] == "quick_presentation" && v["slides"][0]["text"].as_str().is_none_or(|x| limpa(x) == limpa(t)),
        NoAr::Capa(id) => v["type"] == "song" && (texto_de(&v["song_id"]) == *id || texto_de(&v["id"]) == *id) && v["slide_number"].as_u64().is_none_or(|n| n <= 1),
    };
    if nosso {
        chama(c, "CloseCurrentPresentation", json!({})).map_err(|m| explica(c, m))?;
    }
    Ok(())
}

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

fn limpa(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Quantos slides a apresentação tem antes do primeiro da letra (o do título, por exemplo).
/// O tema pode mudar o texto (tudo em maiúsculas), então só letras e números contam.
fn quantos_antes(tela: &[String], l: &Letra) -> usize {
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
/// `None` = a capa, com o título.
fn mostra(c: &Config, l: &Letra, i: Option<usize>) -> R<usize> {
    let ve = || chama(c, "GetCurrentPresentation", json!({"include_slides": true}));
    let nossa = |v: &Value| v["type"] == "song" && (texto_de(&v["song_id"]) == l.id || texto_de(&v["id"]) == l.id);
    let mut v = ve()?;
    // a primeira apresentação demora a abrir, e até lá o Holyrics recusa a troca de slide
    let limite = Instant::now() + Duration::from_secs(4);
    if !nossa(&v) {
        chama(c, "ShowSong", json!({"id": l.id, "initial_index": i.unwrap_or(0)}))?;
    }
    loop {
        let r = if nossa(&v) {
            let tela: Vec<String> = v["slides"].as_array().map(|s| s.iter().map(|x| texto_de(&x["text"])).collect()).unwrap_or_default();
            let antes = quantos_antes(&tela, l);
            chama(c, "ActionGoToIndex", json!({"index": i.map_or(0, |i| i + antes)})).map(|_| antes)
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
        let mut apagou = false; // fomos nós que tiramos a letra da tela
        let mut no_ar: Option<(NoAr, Option<Instant>)> = None; // título na tela e quando sai
        let mut cala: Option<(String, Instant)> = None; // trocando para esta música: a letra da outra não volta
        loop {
            std::thread::sleep(Duration::from_millis(40));
            let c = h.cfg.lock().unwrap().clone();
            let l = h.letra.lock().unwrap().clone();
            let pedido = h.titulo.lock().unwrap().take();
            if !c.ligado {
                (no_ar, cala) = (None, None);
            } else if let Some(t) = pedido {
                if t.texto.is_empty() {
                    cala = None;
                    if let Some(x) = no_ar.as_mut() {
                        x.1 = Some(Instant::now());
                    }
                } else {
                    let agora = Instant::now();
                    match poe_titulo(&c, &t) {
                        Ok(x) => {
                            apagou = false;
                            no_ar = Some((x, (t.segundos > 0).then(|| agora + Duration::from_secs(t.segundos))));
                            cala = Some((t.musica, agora + Duration::from_secs(20)));
                            (antes, na_tela) = (None, None);
                            h.erro.lock().unwrap().clear();
                        }
                        Err(m) => *h.erro.lock().unwrap() = m,
                    }
                }
            }
            if let Some((t, _)) = no_ar.take_if(|x| x.1.is_some_and(|f| Instant::now() >= f)) {
                (antes, na_tela) = (None, None);
                if let Err(m) = tira_titulo(&c, &t) {
                    *h.erro.lock().unwrap() = m;
                }
            }
            if cala.as_ref().is_some_and(|x| Instant::now() > x.1 || *h.aberta.lock().unwrap() == x.0) {
                cala = None;
            }
            if cala.is_some() {
                continue;
            }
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
            let Some(s) = slide_em(&l, p.leitura.load(Relaxed) + 7200).filter(|s| *s < l.slides.len() || *s == SEM_LETRA) else { continue };
            if na_tela == Some(s) || Instant::now() < espera {
                continue;
            }
            if s == SEM_LETRA {
                match chama(&c, "SetF9", json!({"enable": true})) {
                    Ok(_) => {
                        (apagou, na_tela) = (true, Some(s));
                        h.erro.lock().unwrap().clear();
                    }
                    Err(m) => {
                        *h.erro.lock().unwrap() = explica(&c, m);
                        espera = Instant::now() + Duration::from_secs(3);
                    }
                }
                continue;
            }
            let mut r = match antes {
                Some(a) => chama(&c, "ActionGoToIndex", json!({"index": s + a})).map(|_| a),
                None => mostra(&c, &l, Some(s)),
            };
            // o slide certo já está lá embaixo: agora a letra pode voltar
            if apagou && r.is_ok() {
                match chama(&c, "SetF9", json!({"enable": false})) {
                    Ok(_) => apagou = false,
                    Err(m) => r = Err(m),
                }
            }
            match r {
                Ok(a) => {
                    (antes, na_tela) = (Some(a), Some(s));
                    no_ar = None; // a letra tomou o lugar do título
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

    /// Holyrics de mentira: guarda o que está na tela e o F9.
    fn falso() -> (Config, Arc<Mutex<(Value, bool, Vec<String>)>>) {
        let ouve = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let c = Config { ligado: true, endereco: ouve.local_addr().unwrap().to_string(), token: "x".into() };
        let tela = Arc::new(Mutex::new((Value::Null, false, vec![])));
        let t = tela.clone();
        std::thread::spawn(move || {
            for s in ouve.incoming() {
                let mut s = s.unwrap();
                let (mut b, mut p) = (vec![], [0u8; 4096]);
                let (acao, v) = loop {
                    let n = s.read(&mut p).unwrap();
                    b.extend_from_slice(&p[..n]);
                    let x = String::from_utf8_lossy(&b).to_string();
                    if let Some(v) = x.split_once("\r\n\r\n").and_then(|x| serde_json::from_str::<Value>(x.1).ok()) {
                        break (x["POST /api/".len()..].split('?').next().unwrap().to_string(), v);
                    }
                };
                let mut g = t.lock().unwrap();
                let mut d = Value::Null;
                match acao.as_str() {
                    "SetF9" => g.1 = v["enable"] == true,
                    "ShowQuickPresentation" => g.0 = json!({"type": "quick_presentation", "slides": [{"text": v["text"].as_str().unwrap().to_uppercase()}]}),
                    "SearchSong" => d = json!([{"id": 6, "title": "Outra com letra"}, {"id": 7, "title": "Com Letra"}]),
                    "GetSong" => d = json!({"title": "Com letra", "slides": [{"text": "letra"}, {"text": "fim"}]}),
                    "ShowSong" => g.0 = json!({"type": "song", "song_id": v["id"], "slide_number": 1, "slides": [{"text": "COM LETRA\nAutor"}, {"text": "LETRA"}, {"text": "FIM"}]}),
                    "ActionGoToIndex" => g.0["slide_number"] = json!(v["index"].as_u64().unwrap() + 1),
                    "CloseCurrentPresentation" => g.0 = Value::Null,
                    "GetCurrentPresentation" => d = g.0.clone(),
                    _ => {}
                }
                g.2.push(acao);
                let o = json!({"status": "ok", "data": d}).to_string();
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{o}", o.len()).as_bytes()).unwrap();
            }
        });
        (c, tela)
    }

    #[test]
    fn titulo_entra_sai_e_da_lugar_para_a_letra() {
        let (c, tela) = falso();
        let h = Arc::new(Holy::default());
        let p = Arc::new(Painel::default());
        *h.cfg.lock().unwrap() = c;
        *h.aberta.lock().unwrap() = "velha".into();
        let letra = |id: &str| Letra { id: id.into(), titulo: "t".into(), slides: vec![Slide { texto: "letra".into(), parte: String::new() }], marcas: vec![crate::biblioteca::Marca { ini: 0, slide: 0 }] };
        *h.letra.lock().unwrap() = letra("1");
        let tipo = || tela.lock().unwrap().0["type"].as_str().unwrap_or("").to_string();
        let espera = |ms| std::thread::sleep(Duration::from_millis(ms));
        let pede = |t: &str, s| *h.titulo.lock().unwrap() = Some(Titulo { texto: t.into(), musica: "nova".into(), letra: String::new(), segundos: s });
        tela.lock().unwrap().1 = true;
        segue(h.clone(), p.clone());
        // parado: o título aparece, tira o F9 e sai sozinho
        pede("Música <Nova>", 1);
        espera(400);
        assert_eq!((tipo().as_str(), tela.lock().unwrap().1), ("quick_presentation", false));
        assert_eq!(tela.lock().unwrap().0["slides"][0]["text"], "MÚSICA NOVA");
        espera(1000);
        assert_eq!(tipo(), "");
        // trocando com fade: a letra da música que está saindo não passa por cima
        p.tocando.store(true, Relaxed);
        pede("Nova", 0);
        espera(500);
        assert_eq!(tipo(), "quick_presentation");
        // a nova abriu e está tocando: entra a letra dela
        *h.letra.lock().unwrap() = letra("2");
        *h.aberta.lock().unwrap() = "nova".into();
        espera(400);
        assert_eq!(tela.lock().unwrap().0["song_id"], "2");
        // o título com hora para sair não fecha o que já é letra
        p.tocando.store(false, Relaxed);
        pede("Nova", 1);
        espera(300);
        p.tocando.store(true, Relaxed);
        espera(1300);
        assert_eq!(tipo(), "song");
        assert!(h.erro.lock().unwrap().is_empty());
    }

    #[test]
    fn capa_e_letra_que_some_sozinha() {
        let (c, tela) = falso();
        let h = Arc::new(Holy::default());
        let p = Arc::new(Painel::default());
        *h.cfg.lock().unwrap() = c;
        let espera = |ms| std::thread::sleep(Duration::from_millis(ms));
        let slide = || {
            let g = tela.lock().unwrap();
            (g.0["song_id"].as_str().unwrap_or("").to_string(), g.0["slide_number"].as_u64().unwrap_or(0), g.1)
        };
        segue(h.clone(), p.clone());
        // música com letra de mesmo nome no Holyrics: aparece a capa dela, e sai na hora marcada
        *h.titulo.lock().unwrap() = Some(Titulo { texto: "com letra".into(), musica: "m".into(), letra: String::new(), segundos: 1 });
        espera(500);
        assert_eq!(slide(), ("7".into(), 1, false));
        espera(1000);
        assert!(tela.lock().unwrap().0.is_null());
        // tocando: slide, some, volta já no slide certo
        let m = |ini, slide| crate::biblioteca::Marca { ini, slide };
        let sl = |t: &str| Slide { texto: t.into(), parte: String::new() };
        *h.letra.lock().unwrap() = Letra { id: "7".into(), titulo: "Com letra".into(), slides: vec![sl("letra"), sl("fim")], marcas: vec![m(0, 0), m(100_000, SEM_LETRA), m(200_000, 1)] };
        *h.aberta.lock().unwrap() = "m".into();
        p.tocando.store(true, Relaxed);
        for (q, quer) in [(0, (2, false)), (110_000, (2, true)), (210_000, (3, false)), (110_000, (3, true))] {
            p.leitura.store(q, Relaxed);
            espera(400);
            assert_eq!(slide(), ("7".into(), quer.0, quer.1), "em {q}");
        }
        assert!(h.erro.lock().unwrap().is_empty());
    }

    /// O token de verdade já tem as permissões novas? Não mexe na tela do Holyrics.
    #[test]
    #[ignore]
    fn permissoes_ao_vivo() {
        let c: Config = serde_json::from_slice(&std::fs::read(std::env::var("HOLY_JSON").unwrap()).unwrap()).unwrap();
        let nome = std::env::var("HOLY_LETRA").unwrap_or_default();
        let v = procura(&c, &nome).unwrap();
        for x in v.as_array().unwrap().iter().filter(|x| limpa(x["titulo"].as_str().unwrap()) == limpa(&nome)) {
            println!("achei: {}, slides: {:?}", x["titulo"], letra(&c, &texto_de(&x["id"])).map(|l| l.slides.len()));
        }
        println!("na tela: {}", chama(&c, "GetCurrentPresentation", json!({})).unwrap()["type"]);
        println!("novas: {:?}", chama(&c, "CheckPermissions", json!({"actions": NOVAS})).map(|_| "ok"));
    }

    /// Mostra a capa no Holyrics de verdade, testa a tela sem letra e fecha. Só com a tela dele vazia.
    #[test]
    #[ignore]
    fn capa_de_verdade() {
        let c: Config = serde_json::from_slice(&std::fs::read(std::env::var("HOLY_JSON").unwrap()).unwrap()).unwrap();
        let ve = || chama(&c, "GetCurrentPresentation", json!({"include_slides": true})).unwrap();
        assert!(ve().is_null(), "já tem algo na tela");
        let t = Instant::now();
        let x = poe_titulo(&c, &Titulo { texto: std::env::var("HOLY_LETRA").unwrap(), musica: String::new(), letra: String::new(), segundos: 0 }).unwrap();
        let v = ve();
        println!("capa: {}, em {} ms, slide {}: {:?}", matches!(x, NoAr::Capa(_)), t.elapsed().as_millis(), v["slide_number"], v["slides"][0]["text"]);
        std::thread::sleep(Duration::from_secs(2));
        if let NoAr::Capa(id) = &x {
            let l = letra(&c, id).unwrap();
            chama(&c, "SetF9", json!({"enable": true})).unwrap();
            println!("sem letra, indo para o slide 3: {:?}", mostra(&c, &l, Some(2)));
            chama(&c, "SetF9", json!({"enable": false})).unwrap();
            println!("slide {} da tela", ve()["slide_number"]);
            chama(&c, "ActionGoToIndex", json!({"index": 0})).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        }
        tira_titulo(&c, &x).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        println!("fechou: {}", ve().is_null());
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
            let a = mostra(&c, &l, Some(i)).unwrap();
            println!("slide {} em {} ms, {a} antes", i + 1, t.elapsed().as_millis());
            std::thread::sleep(Duration::from_millis(400));
            let v = chama(&c, "GetCurrentPresentation", json!({"include_slides": true})).unwrap();
            let n = v["slide_number"].as_u64().unwrap() as usize;
            assert_eq!(texto_de(&v["slides"][n - 1]["text"]).to_lowercase(), l.slides[i].texto.to_lowercase());
        }
    }
}
