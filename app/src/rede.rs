//! A mesma tela do programa, aberta no navegador de outro aparelho da rede. Só funciona com o PIN.

use crate::biblioteca::R;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Chama = Arc<dyn Fn(&str, Value, &str) -> R<Value> + Send + Sync>;

#[derive(Default)]
pub struct Rede {
    pub pin: Mutex<String>,
    pub porta: Mutex<u16>,
    ligada: Mutex<Option<Arc<AtomicBool>>>,
}

const TELA: [(&str, &str, &[u8]); 4] = [
    ("/", "text/html; charset=utf-8", include_bytes!("../ui/index.html")),
    ("/estilo.css", "text/css; charset=utf-8", include_bytes!("../ui/estilo.css")),
    ("/tela.js", "text/javascript; charset=utf-8", include_bytes!("../ui/tela.js")),
    ("/icone.png", "image/png", include_bytes!("../icons/icon.png")),
];

/// Seis números sorteados pelo sistema.
pub fn novo_pin() -> String {
    use std::hash::{BuildHasher, Hasher};
    // as chaves do RandomState vêm do gerador seguro do Windows
    let n = std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:06}", n % 1_000_000)
}

impl Rede {
    pub fn on(&self) -> bool {
        self.ligada.lock().unwrap().is_some()
    }
    pub fn desliga(&self) {
        if let Some(v) = self.ligada.lock().unwrap().take() {
            v.store(false, Relaxed);
            let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], *self.porta.lock().unwrap()).into(), Duration::from_millis(300)); // acorda quem espera
        }
    }
    pub fn liga(self: &Arc<Self>, chama: Chama) -> R<()> {
        if self.on() {
            return Ok(());
        }
        // biblioteca de teste não se mostra na rede
        let casa = if std::env::var_os("MULTITRACK_PASTA").is_some() { "127.0.0.1" } else { "0.0.0.0" };
        let ouve = (7373..7383).find_map(|p| TcpListener::bind((casa, p)).ok()).ok_or("Não consegui abrir uma porta na rede")?;
        *self.porta.lock().unwrap() = ouve.local_addr().map_err(|e| e.to_string())?.port();
        let vivo = Arc::new(AtomicBool::new(true));
        *self.ligada.lock().unwrap() = Some(vivo.clone());
        let eu = self.clone();
        let erros: Arc<Mutex<HashMap<IpAddr, (u32, Instant)>>> = Default::default();
        let abertas = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for s in ouve.incoming() {
                if !vivo.load(Relaxed) {
                    break;
                }
                let Ok(s) = s else { continue };
                if abertas.load(Relaxed) >= 64 {
                    continue;
                }
                abertas.fetch_add(1, Relaxed);
                let (eu, c, v, er, ab) = (eu.clone(), chama.clone(), vivo.clone(), erros.clone(), abertas.clone());
                std::thread::spawn(move || {
                    let _ = eu.atende(s, &c, &v, &er);
                    ab.fetch_sub(1, Relaxed);
                });
            }
        });
        Ok(())
    }

    fn atende(&self, s: TcpStream, chama: &Chama, vivo: &AtomicBool, erros: &Mutex<HashMap<IpAddr, (u32, Instant)>>) -> std::io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(20)))?;
        s.set_write_timeout(Some(Duration::from_secs(10)))?;
        s.set_nodelay(true)?;
        let ip = s.peer_addr()?.ip();
        let mut le = BufReader::new(s.try_clone()?);
        let mut s = s;
        while vivo.load(Relaxed) {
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
            let tam: usize = acha("content-length").parse().unwrap_or(0);
            if tam > 2 << 20 {
                return Ok(());
            }
            let mut corpo = vec![0; tam];
            le.read_exact(&mut corpo)?;
            if !vivo.load(Relaxed) {
                return Ok(()); // desligaram enquanto esta conexão esperava
            }
            let (cod, tipo, resp): (&str, &str, Vec<u8>) = if metodo == "GET" {
                match TELA.iter().find(|t| t.0 == caminho) {
                    Some(t) => ("200 OK", t.1, t.2.into()),
                    None => ("404 Not Found", "text/plain", vec![]),
                }
            } else if let (true, Some(cmd)) = (metodo == "POST", caminho.strip_prefix("/api/")) {
                let agora = Instant::now();
                let preso = erros.lock().unwrap().get(&ip).is_some_and(|e| e.0 >= 8 && agora < e.1 + Duration::from_secs(60));
                if preso {
                    ("429 Too Many Requests", "text/plain; charset=utf-8", "Muitos PINs errados. Espere um minuto.".into())
                } else if acha("x-pin") != *self.pin.lock().unwrap() {
                    let mut g = erros.lock().unwrap();
                    let x = g.entry(ip).or_insert((0, agora));
                    if agora > x.1 + Duration::from_secs(60) {
                        x.0 = 0;
                    }
                    *x = (x.0 + 1, agora);
                    ("401 Unauthorized", "text/plain; charset=utf-8", "PIN errado".into())
                } else {
                    erros.lock().unwrap().remove(&ip);
                    let a = serde_json::from_slice(&corpo).unwrap_or(json!({}));
                    match chama(cmd, a, &acha("x-eu")) {
                        Ok(v) => ("200 OK", "application/json", v.to_string().into_bytes()),
                        Err(m) => ("400 Bad Request", "text/plain; charset=utf-8", m.into_bytes()),
                    }
                }
            } else {
                ("405 Method Not Allowed", "text/plain", vec![])
            };
            let mut o = format!("HTTP/1.1 {cod}\r\nContent-Type: {tipo}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:\r\n\r\n", resp.len()).into_bytes();
            o.extend(resp);
            s.write_all(&o)?;
        }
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
    pub fn qr(&self, url: &str) -> String {
        qrcode::QrCode::new(url).map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(200, 200).build()).unwrap_or_default()
    }
}
