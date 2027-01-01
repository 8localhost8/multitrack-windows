//! A mesma tela do programa, aberta no navegador de outro aparelho da rede. Só atende a rede local.

use crate::biblioteca::R;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// O que a rede entrega para o programa.
#[derive(Clone)]
pub struct Atende {
    /// comando, dados e quem pediu
    pub chama: Arc<dyn Fn(&str, Value, &str) -> R<Value> + Send + Sync>,
    /// um arquivo em pedaços: qual envio, o nome dele e para onde vai
    pub envia: Arc<dyn Fn(&str, &mut dyn Read, &str, &str) -> R<Value> + Send + Sync>,
}

#[derive(Default)]
pub struct Rede {
    pub porta: Mutex<u16>,
    aberta: AtomicBool,
    pub erro: Mutex<String>,
}

const TELA: [(&str, &str, &[u8]); 12] = [
    ("/", "text/html; charset=utf-8", include_bytes!("../ui/index.html")),
    ("/tema.js", "text/javascript; charset=utf-8", include_bytes!("../ui/tema.js")),
    ("/mesa/index.html", "text/html; charset=utf-8", include_bytes!("../ui/mesa/index.html")),
    ("/mesa/estilo.css", "text/css; charset=utf-8", include_bytes!("../ui/mesa/estilo.css")),
    ("/mesa/mesa.js", "text/javascript; charset=utf-8", include_bytes!("../ui/mesa/mesa.js")),
    ("/mesa/tela.js", "text/javascript; charset=utf-8", include_bytes!("../ui/mesa/tela.js")),
    ("/estilo.css", "text/css; charset=utf-8", include_bytes!("../ui/estilo.css")),
    ("/tela.js", "text/javascript; charset=utf-8", include_bytes!("../ui/tela.js")),
    ("/historico.js", "text/javascript; charset=utf-8", include_bytes!("../ui/historico.js")),
    ("/drumpad.js", "text/javascript; charset=utf-8", include_bytes!("../ui/drumpad.js")),
    ("/drumpad.css", "text/css; charset=utf-8", include_bytes!("../ui/drumpad.css")),
    ("/icone.png", "image/png", include_bytes!("../icons/icon.png")),
];

/// Pasta própria: é um teste, ao lado do programa de verdade.
pub fn de_teste() -> bool {
    std::env::var_os("MULTITRACK_PASTA").is_some()
}

/// Conexões ao mesmo tempo, no total e por aparelho.
const TOTAL: usize = 64;
const POR_IP: usize = 16;

/// Rede local, este computador ou Tailscale. O resto da internet nem é atendido.
pub fn de_casa(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(x) => x.is_loopback() || x.is_private() || x.is_link_local() || (x.octets()[0] == 100 && x.octets()[1] & 0xc0 == 64),
        IpAddr::V6(x) => x.is_loopback() || x.segments()[0] & 0xfe00 == 0xfc00 || x.segments()[0] & 0xffc0 == 0xfe80,
    }
}

/// O nome deste computador, como o mDNS anuncia.
fn computador() -> &'static str {
    static N: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    N.get_or_init(|| {
        let n = std::fs::read_to_string("/proc/sys/kernel/hostname").ok().or_else(|| std::env::var("COMPUTERNAME").ok()).unwrap_or_default();
        n.trim().split('.').next().unwrap_or("").to_lowercase()
    })
}
/// "notebook.local", ou "notebook-2.local" quando a rede já tinha outro igual.
fn nome_local(h: &str, eu: &str) -> bool {
    let h = h.to_lowercase();
    let Some(r) = h.strip_suffix(".local").and_then(|x| x.strip_prefix(eu)).filter(|_| !eu.is_empty()) else { return false };
    r.is_empty() || r.strip_prefix('-').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

/// `Host` com nome pode ser um site apontando para cá: só vale número de IP, localhost ou o nome deste computador.
fn host_certo(h: &str) -> bool {
    let nome = h.rsplit_once(':').filter(|x| !x.1.is_empty() && x.1.chars().all(|c| c.is_ascii_digit())).map_or(h, |x| x.0);
    h.parse::<SocketAddr>().is_ok() || nome.parse::<std::net::Ipv4Addr>().is_ok() || nome.eq_ignore_ascii_case("localhost") || nome_local(nome, computador()) || nome.strip_prefix('[').and_then(|x| x.strip_suffix(']')).is_some_and(|x| x.parse::<std::net::Ipv6Addr>().is_ok())
}

/// Conta a conexão enquanto ela existir, mesmo se quem atende cair.
struct Vaga(Arc<Mutex<HashMap<IpAddr, usize>>>, IpAddr);
impl Vaga {
    fn nova(m: &Arc<Mutex<HashMap<IpAddr, usize>>>, ip: IpAddr) -> Option<Self> {
        let mut g = m.lock().unwrap();
        if g.values().sum::<usize>() >= TOTAL || g.get(&ip).is_some_and(|n| *n >= POR_IP) {
            return None;
        }
        *g.entry(ip).or_insert(0) += 1;
        Some(Self(m.clone(), ip))
    }
}
impl Drop for Vaga {
    fn drop(&mut self) {
        let mut g = self.0.lock().unwrap();
        if let Some(n) = g.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                g.remove(&self.1);
            }
        }
    }
}

/// O Windows deixa abrir 127.0.0.1 numa porta que outro programa já atende em 0.0.0.0, e aí um rouba as conexões do outro.
fn usada(porta: u16) -> bool {
    TcpStream::connect_timeout(&([127, 0, 0, 1], porta).into(), Duration::from_millis(200)).is_ok()
}

impl Rede {
    pub fn on(&self) -> bool {
        self.aberta.load(Relaxed)
    }
    /// Liga e não desiste: a porta pode estar presa por quem acabou de fechar, ou a rede ainda não ter subido.
    pub fn insiste(self: &Arc<Self>, atende: Atende) {
        let eu = self.clone();
        std::thread::spawn(move || {
            let ini = Instant::now();
            loop {
                // os celulares guardaram o endereço com 7373: só muda de porta depois de insistir nela
                let portas = if ini.elapsed() < Duration::from_secs(30) && !de_teste() { 7373..7374 } else { 7373..7383 };
                match eu.liga(atende.clone(), portas) {
                    Ok(()) => return,
                    Err(e) => *eu.erro.lock().unwrap() = e,
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
    pub fn liga(self: &Arc<Self>, atende_: Atende, mut portas: std::ops::Range<u16>) -> R<()> {
        // biblioteca de teste não se mostra na rede
        let casa = if cfg!(test) || de_teste() { "127.0.0.1" } else { "0.0.0.0" };
        let ouve = portas.find_map(|p| (casa == "0.0.0.0" || !usada(p)).then(|| TcpListener::bind((casa, p)).ok()).flatten()).ok_or("A porta 7373 está ocupada por outro programa. Tentando de novo.")?;
        *self.porta.lock().unwrap() = ouve.local_addr().map_err(|e| e.to_string())?.port();
        self.erro.lock().unwrap().clear();
        self.aberta.store(true, Relaxed);
        let abertas: Arc<Mutex<HashMap<IpAddr, usize>>> = Default::default();
        std::thread::spawn(move || {
            for s in ouve.incoming() {
                let Ok(s) = s else {
                    // sem descritores livres o erro volta na hora: respira em vez de gastar um núcleo
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                let Some(vaga) = s.peer_addr().ok().map(|a| a.ip().to_canonical()).filter(|ip| de_casa(*ip)).and_then(|ip| Vaga::nova(&abertas, ip)) else { continue };
                let a = atende_.clone();
                std::thread::spawn(move || {
                    let _vaga = vaga;
                    let _ = atende(s, &a);
                });
            }
        });
        Ok(())
    }

    /// Endereços deste computador na rede, o mais provável primeiro.
    pub fn enderecos(&self) -> Vec<String> {
        let p = *self.porta.lock().unwrap();
        // "ligar" um UDP não manda nada: só mostra por qual rede sairia
        let certo = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr())).ok().map(|a| a.ip());
        let mut v: Vec<IpAddr> = if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter(|i| !i.is_loopback()).map(|i| i.ip()).filter(|i| matches!(i, IpAddr::V4(x) if x.is_private())).collect();
        v.sort_by_key(|i| Some(*i) != certo);
        v.dedup();
        v.iter().map(|i| format!("http://{i}:{p}/")).collect()
    }
    /// Endereço extra, para quando o número muda. Nem todo celular entende.
    pub fn nome(&self) -> String {
        let n = computador();
        // nome com acento vira outra coisa no caminho: aí só o número serve
        if n.is_empty() || !n.is_ascii() { String::new() } else { format!("http://{n}.local:{}/", *self.porta.lock().unwrap()) }
    }
    pub fn qr(&self, url: &str) -> String {
        qrcode::QrCode::new(url).map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).build()).unwrap_or_default()
    }
}

fn responde(s: &mut TcpStream, cod: &str, tipo: &str, resp: &[u8], fecha: bool) -> std::io::Result<()> {
    let mut o = format!("HTTP/1.1 {cod}\r\nContent-Type: {tipo}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:\r\n{}\r\n", resp.len(), if fecha { "Connection: close\r\n" } else { "" }).into_bytes();
    o.extend(resp);
    s.write_all(&o)
}

const TEXTO: &str = "text/plain; charset=utf-8";

/// Recusa sem ler o corpo. Escoa o que ainda vinha, para a resposta chegar antes de a conexão cair.
fn recusa(s: &mut TcpStream, le: &mut impl Read, cod: &str, m: &str) -> std::io::Result<()> {
    responde(s, cod, TEXTO, m.as_bytes(), true)?;
    encerra(s, le)
}
/// Fecha sem derrubar a conexão antes de o aparelho ler a resposta.
fn encerra(s: &mut TcpStream, le: &mut impl Read) -> std::io::Result<()> {
    s.shutdown(std::net::Shutdown::Write)?;
    s.set_read_timeout(Some(Duration::from_millis(300)))?;
    let (ini, mut b) = (Instant::now(), [0; 16384]);
    while ini.elapsed() < Duration::from_secs(10) && le.read(&mut b).is_ok_and(|n| n > 0) {}
    Ok(())
}

/// "Pasta%20Louvor.pdf" vira "Pasta Louvor.pdf".
fn sem_porcento(s: &str) -> String {
    let b = s.as_bytes();
    let (mut o, mut i) = (vec![], 0);
    while i < b.len() {
        match (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|x| u8::from_str_radix(x, 16).ok())).flatten() {
            Some(c) => {
                o.push(c);
                i += 3;
            }
            None => {
                o.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// O corpo do pedido. Se a conexão cair antes da hora, é erro: metade de um PDF não pode passar por um inteiro.
struct Inteiro<'a> {
    de: &'a mut dyn Read,
    falta: u64,
}
impl Read for Inteiro<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let quer = (b.len() as u64).min(self.falta) as usize;
        if quer == 0 {
            return Ok(0);
        }
        let n = self.de.read(&mut b[..quer])?;
        self.falta -= n as u64;
        if n == 0 { Err(std::io::ErrorKind::UnexpectedEof.into()) } else { Ok(n) }
    }
}

fn atende(mut s: TcpStream, a: &Atende) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    s.set_write_timeout(Some(Duration::from_secs(10)))?;
    s.set_nodelay(true)?;
    let mut le = BufReader::new(s.try_clone()?);
    loop {
        let mut cab = vec![];
        loop {
            let mut l = String::new();
            if (&mut le).take(8192).read_line(&mut l)? == 0 {
                return Ok(());
            }
            let l = l.trim_end().to_string();
            if l.is_empty() {
                break;
            }
            cab.push(l);
            if cab.len() > 80 {
                return Ok(());
            }
        }
        let Some(l) = cab.first() else { return Ok(()) };
        let mut p = l.split(' ');
        let (metodo, caminho) = (p.next().unwrap_or(""), p.next().unwrap_or("").split('?').next().unwrap_or(""));
        let acha = |n: &str| cab.iter().skip(1).find_map(|l| l.split_once(':').filter(|x| x.0.eq_ignore_ascii_case(n)).map(|x| x.1.trim().to_string())).unwrap_or_default();
        let (host, origem, eu) = (acha("host"), acha("origin"), acha("x-eu"));
        let tam: u64 = acha("content-length").parse().unwrap_or(0);
        let max = match caminho {
            "/api/cifras_envia" if metodo == "POST" => crate::pasta::MAIOR,
            "/api/dp_envia" if metodo == "POST" => crate::drumpad::ENVIO,
            "/api/cifra_pdf_envia" if metodo == "POST" => crate::pasta::MAIOR,
            "/api/foto_envia" if metodo == "POST" => crate::foto::MAIOR,
            _ => 0,
        };
        let envio = max > 0;
        // tudo isto antes de ler o corpo: site de fora não consegue nem mandar
        let nao = if !host_certo(&host) {
            Some(("403 Forbidden", "Abra pelo endereço que aparece em Ajustes"))
        } else if !origem.is_empty() && !origem.eq_ignore_ascii_case(&format!("http://{host}")) {
            Some(("403 Forbidden", "Pedido de outro site"))
        } else if caminho.starts_with("/api/") && eu.is_empty() {
            Some(("403 Forbidden", "tela sem nome"))
        } else if tam > if envio { max } else { 2 << 20 } || !acha("transfer-encoding").is_empty() {
            Some(("413 Payload Too Large", if envio { if max < crate::pasta::MAIOR { "Esse arquivo é grande demais" } else { "Esse arquivo é grande demais. O limite é 40 MB." } } else { "Isso é grande demais" }))
        } else {
            None
        };
        if let Some((cod, m)) = nao {
            return recusa(&mut s, &mut le, cod, m);
        }
        if envio {
            // direto da rede para o disco: 40 MB não cabem com folga na memória do notebook
            let mut corpo = Inteiro { de: &mut le, falta: tam };
            let r = (a.envia)(&caminho[5..], &mut corpo, &sem_porcento(&acha("x-nome")), &acha("x-onde"));
            match r {
                Ok(v) => responde(&mut s, "200 OK", "application/json", v.to_string().as_bytes(), true).and_then(|_| encerra(&mut s, &mut le))?,
                Err(m) => recusa(&mut s, &mut le, "400 Bad Request", &m)?,
            }
            return Ok(());
        }
        let mut corpo = vec![0; tam as usize];
        le.read_exact(&mut corpo)?;
        if metodo == "GET" {
            // quem confere a atualização precisa saber que esta versão está mesmo atendendo
            if caminho == "/versao" {
                match (a.chama)("estado", json!({}), "vigia") {
                    Ok(_) => responde(&mut s, "200 OK", TEXTO, env!("CARGO_PKG_VERSION").as_bytes(), false)?,
                    Err(_) => responde(&mut s, "503 Service Unavailable", TEXTO, b"", false)?,
                }
                continue;
            }
            match TELA.iter().find(|t| t.0 == caminho) {
                Some(t) => responde(&mut s, "200 OK", t.1, t.2, false)?,
                None => responde(&mut s, "404 Not Found", TEXTO, b"", false)?,
            }
        } else if let (true, Some(cmd)) = (metodo == "POST", caminho.strip_prefix("/api/")) {
            match (a.chama)(cmd, serde_json::from_slice(&corpo).unwrap_or(json!({})), &eu) {
                Ok(v) => responde(&mut s, "200 OK", "application/json", v.to_string().as_bytes(), false)?,
                Err(m) => responde(&mut s, "400 Bad Request", TEXTO, m.as_bytes(), false)?,
            }
        } else {
            responde(&mut s, "405 Method Not Allowed", TEXTO, b"", false)?;
        }
    }
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn cada_tema_tem_tudo_que_a_pagina_pede() {
        for (pagina, base) in [("/", "/"), ("/mesa/index.html", "/mesa/")] {
            let html = std::str::from_utf8(TELA.iter().find(|t| t.0 == pagina).unwrap().2).unwrap();
            let pede: Vec<String> = ["src=\"", "href=\""].iter().flat_map(|m| html.split(m).skip(1)).map(|x| x.split('"').next().unwrap()).map(|x| x.strip_prefix("../").map_or(format!("{base}{x}"), |y| format!("/{y}"))).collect();
            assert!(pede.len() >= 5, "{pagina}: {pede:?}");
            for p in pede {
                assert!(TELA.iter().any(|t| t.0 == p), "{pagina} pede {p}, que não é servido");
            }
        }
    }

    fn pede(porta: u16, linha: &str, cab: &[(&str, &str)], corpo: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", porta)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut t = format!("{linha} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", corpo.len());
        cab.iter().for_each(|(a, b)| t += &format!("{a}: {b}\r\n"));
        s.write_all(format!("{t}\r\n{corpo}").as_bytes()).unwrap();
        let _ = s.shutdown(std::net::Shutdown::Write);
        let mut o = String::new();
        let _ = s.read_to_string(&mut o);
        o
    }

    #[test]
    fn so_atende_quem_e_de_casa() {
        for x in ["127.0.0.1", "192.168.0.7", "10.1.1.1", "172.16.3.4", "169.254.1.1", "100.64.0.1", "100.127.9.9", "::1", "fe80::1", "fd00::1", "::ffff:192.168.0.7"] {
            assert!(de_casa(x.parse().unwrap()), "{x}");
        }
        for x in ["8.8.8.8", "172.32.0.1", "100.128.0.1", "100.63.0.1", "0.0.0.0", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!de_casa(x.parse().unwrap()), "{x}");
        }
        for x in ["192.168.0.7:7373", "127.0.0.1", "localhost:7373", "LOCALHOST", "[::1]:7373", "[::1]"] {
            assert!(host_certo(x), "{x}");
        }
        assert!(["note.local", "NOTE.local", "note-2.local"].iter().all(|x| nome_local(x, "note")));
        assert!(["note", "note-.local", "note-a.local", "notex.local", "outro.local", "note.local.site.com"].iter().all(|x| !nome_local(x, "note")) && !nome_local(".local", ""));
        assert_eq!(sem_porcento("Pasta%20do%20louvor%C3%A7%.pdf"), "Pasta do louvorç%.pdf");
        for x in ["", "site.com", "site.com:7373", "192.168.0.7.site.com", "localhost.site.com:80", "x:y"] {
            assert!(!host_certo(x), "{x}");
        }
    }
    #[test]
    fn vagas_por_aparelho() {
        let m = Default::default();
        let (a, b): (IpAddr, IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let v: Vec<_> = (0..POR_IP).map(|_| Vaga::nova(&m, a).unwrap()).collect();
        assert!(Vaga::nova(&m, a).is_none() && Vaga::nova(&m, b).is_some());
        drop(v);
        assert!(m.lock().unwrap().is_empty() && Vaga::nova(&m, a).is_some());
    }
    #[test]
    fn rede_de_verdade() {
        let r = Arc::new(Rede::default());
        let a = Atende {
            chama: Arc::new(|c, v, eu| if c == "erra" { Err("não deu".into()) } else { Ok(json!({"c": c, "v": v, "eu": eu})) }),
            envia: Arc::new(|_, de, nome, _| {
                if nome == "não" {
                    return Err("agora não".into());
                }
                Ok(json!([nome, std::io::copy(de, &mut std::io::sink()).map_err(|e| e.to_string())?]))
            }),
        };
        r.liga(a, 7373..7473).unwrap();
        let p = *r.porta.lock().unwrap();
        let casa = format!("127.0.0.1:{p}");
        #[cfg(windows)]
        {
            // quem confere a atualização não pode ficar esperando o painel desligar
            let ini = std::time::Instant::now();
            assert!(crate::troca::responde(p, env!("CARGO_PKG_VERSION")) && ini.elapsed() < Duration::from_secs(3));
            assert!(!crate::troca::responde(1, "1.0.0"));
        }
        let (h, eu) = (("Host", casa.as_str()), ("X-Eu", "abc"));
        let t = pede(p, "GET /", &[h], "");
        assert!(t.starts_with("HTTP/1.1 200") && t.contains("<html") && !t.to_lowercase().contains("access-control"), "{t}");
        let t = pede(p, "POST /api/oi", &[h, eu], r#"{"a":1}"#);
        assert!(t.starts_with("HTTP/1.1 200") && t.ends_with(r#"{"c":"oi","eu":"abc","v":{"a":1}}"#), "{t}");
        assert!(pede(p, "POST /api/oi", &[h, eu, ("Origin", &format!("http://{casa}"))], "{}").starts_with("HTTP/1.1 200"));
        assert!(pede(p, "POST /api/erra", &[h, eu], "{}").starts_with("HTTP/1.1 400"));
        for (cab, porque) in [
            (vec![h], "sem x-eu"),
            (vec![eu], "sem Host"),
            (vec![("Host", "site.com"), eu], "Host com nome"),
            (vec![h, eu, ("Origin", "http://site.com")], "outro site"),
            (vec![h, eu, ("Origin", "null")], "origem escondida"),
        ] {
            assert!(pede(p, "POST /api/oi", &cab, "{}").starts_with("HTTP/1.1 403"), "{porque}");
        }
        assert!(pede(p, "GET /", &[("Host", "site.com")], "").starts_with("HTTP/1.1 403"));
        // preflight de outro site: sem permissão nenhuma na resposta
        let t = pede(p, "OPTIONS /api/oi", &[h, ("Origin", "http://site.com")], "");
        assert!(t.starts_with("HTTP/1.1 403") && !t.to_lowercase().contains("access-control"), "{t}");
        // sem x-eu a recusa vem antes do corpo: este nunca é mandado
        let mut s = TcpStream::connect(("127.0.0.1", p)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(format!("POST /api/oi HTTP/1.1\r\nHost: {casa}\r\nContent-Length: 1000000\r\n\r\n").as_bytes()).unwrap();
        let mut o = [0; 12];
        s.read_exact(&mut o).unwrap();
        assert_eq!(&o, b"HTTP/1.1 403");
        assert!(!r.enderecos().iter().any(|e| e.contains('#')));
        let t = pede(p, "GET /versao", &[h], "");
        assert!(t.starts_with("HTTP/1.1 200") && t.ends_with(&format!("\r\n\r\n{}", env!("CARGO_PKG_VERSION"))), "{t}");
        // o PDF passa do limite dos outros comandos e não vai para a memória
        let grande = "x".repeat(5 << 20);
        let t = pede(p, "POST /api/cifras_envia", &[h, eu, ("X-Nome", "Louvor%20A.pdf")], &grande);
        assert!(t.ends_with(r#"["Louvor A.pdf",5242880]"#), "{t}");
        assert!(pede(p, "POST /api/oi", &[h, eu], &grande).starts_with("HTTP/1.1 413"));
        assert!(pede(p, "POST /api/cifras_envia", &[h, eu, ("X-Nome", "n%C3%A3o")], &grande).ends_with("agora não"));
        assert!(pede(p, "POST /api/cifras_envia", &[h], &grande).starts_with("HTTP/1.1 403"));
        assert!(r.on());
    }
}
