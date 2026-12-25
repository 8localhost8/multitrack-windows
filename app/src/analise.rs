//! Completa o que a pasta da música não diz: o tom, ouvindo as faixas, e a capa, no catálogo público do iTunes.

use crate::biblioteca::{Ficha, R};
use crate::projeto::sem_acento;
use rustfft::{num_complex::Complex, FftPlanner};
use serde::Serialize;
use std::path::Path;

const NOTAS: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];
const N: usize = 8192;
/// diferença para o segundo tom mais provável; abaixo disso o app mostra "?"
const FOLGA: f64 = 0.05;

/// Quanto de cada nota soa na faixa: (tudo, só o grave). Lê do disco aos pedaços.
fn notas(p: &Path, canais: usize) -> Option<([f64; 12], [f64; 12])> {
    let arq = std::fs::File::open(p).ok()?;
    let mapa = unsafe { memmap2::Mmap::map(&arq).ok()? };
    let quadro = canais.max(1) * 2;
    // 12 kHz: média de quatro quadros
    let em = |i: usize| -> f32 {
        let a = i * 4 * quadro;
        mapa.get(a..a + 4 * quadro).map_or(0.0, |b| b.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32).sum::<f32>() / (4 * canais.max(1)) as f32 / 32768.0)
    };
    let total = mapa.len() / quadro / 4;
    let fft = FftPlanner::new().plan_fft_forward(N);
    let faixa: Vec<(usize, usize, bool)> = (1..N / 2)
        .filter_map(|k| {
            let f = k as f64 * 12000.0 / N as f64;
            (50.0..2200.0).contains(&f).then(|| (k, ((12.0 * (f / 440.0).log2()).round() as i64 + 9).rem_euclid(12) as usize, f < 260.0))
        })
        .collect();
    let (mut tudo, mut grave, mut forca) = ([0f64; 12], [0f64; 12], 0f64);
    for q in 0..total / N {
        let mut b: Vec<Complex<f32>> = (0..N).map(|i| Complex::new(em(q * N + i) * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N - 1) as f32).cos()), 0.0)).collect();
        forca += b.iter().map(|x| x.re as f64 * x.re as f64).sum::<f64>();
        fft.process(&mut b);
        for (k, nota, baixo) in &faixa {
            let (a, v, d) = (b[k - 1].norm(), b[*k].norm(), b[k + 1].norm());
            if v > a && v >= d {
                tudo[*nota] += v as f64;
                if *baixo {
                    grave[*nota] += v as f64;
                }
            }
        }
    }
    let g = forca.sqrt();
    if g < 1.0 {
        return None; // faixa vazia
    }
    // faixa baixa conta tanto quanto a alta
    Some((tudo.map(|x| x / g), grave.map(|x| x / g)))
}

/// Tom pelas notas: primeiro a escala que mais combina, depois a nota onde tudo descansa. (tom, folga)
fn escolhe(tudo: &[f64; 12], grave: &[f64; 12]) -> Option<(String, f64)> {
    let (a, b) = (tudo.iter().sum::<f64>(), grave.iter().sum::<f64>());
    if a <= 0.0 {
        return None;
    }
    let g = |i: usize| if b > 0.0 { grave[i % 12] / b } else { 0.0 };
    let x: [f64; 12] = std::array::from_fn(|i| (tudo[i] / a + g(i)) / if b > 0.0 { 2.0 } else { 1.0 });
    let mut v = vec![];
    for k in 0..12 {
        let escala: f64 = [0, 2, 4, 5, 7, 9, 11].iter().map(|i| x[(k + i) % 12]).sum();
        for (t, terca, m) in [(k, 4, ""), ((k + 9) % 12, 3, "m")] {
            v.push((2.0 * escala + x[t] + 0.5 * x[(t + 7) % 12] + 0.3 * x[(t + terca) % 12], format!("{}{m}", NOTAS[t])));
        }
    }
    v.sort_by(|p, q| q.0.total_cmp(&p.0));
    Some((v[0].1.clone(), v[0].0 - v[1].0))
}

/// Tom da música pelo som das faixas afinadas. O segundo valor diz se ficou em dúvida.
pub fn tom(pasta: &Path, f: &Ficha) -> Option<(String, bool)> {
    let (mut tudo, mut grave) = ([0f64; 12], [0f64; 12]);
    for x in f.faixas.iter().filter(|x| !x.fones && !crate::biblioteca::sem_nota(&x.nome) && !["loop", "fx"].iter().any(|r| x.nome.to_lowercase().contains(r))) {
        if let Some((t, g)) = notas(&pasta.join(&x.arq), x.canais) {
            for i in 0..12 {
                tudo[i] += t[i];
                grave[i] += g[i];
            }
        }
    }
    if cfg!(test) && std::env::var_os("MULTITRACK_VER").is_some() {
        println!("NOTAS {:?} {tudo:?} {grave:?}", f.nome);
    }
    escolhe(&tudo, &grave).map(|(t, folga)| (t, folga < FOLGA))
}

#[derive(Serialize, Debug, Clone, Default)]
pub struct Disco {
    pub artista: String,
    pub nome: String,
    pub album: String,
    pub segundos: f64,
    pub url: String,
}

/// Baixa pelo curl, que já vem no Windows e no Linux: o app não carrega um programa de rede só para isto.
pub fn baixa(url: &str, max: usize, segundos: u32) -> R<Vec<u8>> {
    #[cfg(windows)]
    let curl = std::env::var_os("SystemRoot").map_or("curl.exe".into(), |r| std::path::PathBuf::from(r).join("System32").join("curl.exe"));
    #[cfg(not(windows))]
    let curl = "curl";
    let mut c = std::process::Command::new(curl);
    c.args(["-sSfL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "10", "--max-time", &segundos.to_string(), "--max-filesize", &max.to_string(), "--", url]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // sem janela preta
    }
    let r = c.output().map_err(|_| "Não consegui usar a internet neste computador")?;
    if !r.status.success() || r.stdout.is_empty() || r.stdout.len() > max { Err("Sem resposta da internet. Confira a conexão.".into()) } else { Ok(r.stdout) }
}

/// O nome da música sem o que não ajuda a procurar.
pub fn busca(nome: &str) -> String {
    let limpo: String = nome.chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    limpo
        .split_whitespace()
        .filter(|p| {
            let p = sem_acento(p);
            !matches!(p.as_str(), "multitrack" | "multitracks" | "vs" | "stems" | "playback" | "bpm" | "tom") && !p.trim_start_matches("bpm").trim_end_matches("bpm").chars().all(|c| c.is_ascii_digit())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn procura(texto: &str) -> R<Vec<Disco>> {
    let t: String = texto.trim().chars().take(120).collect::<String>().bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    if t.is_empty() {
        return Err("Escreva o nome da música".into());
    }
    let b = baixa(&format!("https://itunes.apple.com/search?country=BR&media=music&entity=song&limit=25&term={t}"), 2 << 20, 12)?;
    let v: serde_json::Value = serde_json::from_slice(&b).map_err(|_| "A busca de capas respondeu algo estranho")?;
    let s = |x: &serde_json::Value, k: &str| x[k].as_str().unwrap_or_default().to_string();
    Ok(v["results"].as_array().into_iter().flatten().map(|x| Disco { artista: s(x, "artistName"), nome: s(x, "trackName"), album: s(x, "collectionName"), segundos: x["trackTimeMillis"].as_f64().unwrap_or(0.0) / 1000.0, url: s(x, "artworkUrl100") }).filter(|d| endereco(&d.url)).collect())
}

fn endereco(u: &str) -> bool {
    u.strip_prefix("https://").and_then(|x| x.split('/').next()).is_some_and(|h| h.ends_with(".mzstatic.com")) && u.ends_with("100x100bb.jpg")
}

/// Imagem da capa no tamanho pedido.
pub fn imagem(url: &str, lado: u32) -> R<Vec<u8>> {
    if !endereco(url) {
        return Err("Capa inválida".into());
    }
    let b = baixa(&url.replace("100x100bb.jpg", &format!("{lado}x{lado}bb.jpg")), 3 << 20, 12)?;
    if b.starts_with(&[0xff, 0xd8]) { Ok(b) } else { Err("A capa veio com defeito".into()) }
}

/// O disco que com certeza é o desta música. Na dúvida, nenhum: capa errada é pior que sem capa.
pub fn certo<'a>(nome: &str, segundos: f64, v: &'a [Disco]) -> Option<&'a Disco> {
    let palavras = |s: &str| -> Vec<String> { sem_acento(&busca(s)).split_whitespace().map(String::from).collect() };
    let meu = palavras(nome);
    // "the" serve para "theo": pasta escrita às pressas
    let tem = |p: &String| meu.iter().any(|m| m == p || (m.len() > 2 && p.len() <= m.len() + 1 && p.starts_with(m.as_str())));
    v.iter()
        .filter_map(|d| {
            let titulo = palavras(d.nome.split(['(', '[', '/', '\\']).next().unwrap_or(""));
            let artista = palavras(d.artista.split(['&', ',']).next().unwrap_or(""));
            if titulo.is_empty() || artista.is_empty() {
                return None;
            }
            let quem = artista.iter().all(tem);
            // o nome do artista não conta como título
            let n = titulo.iter().filter(|p| tem(p) && !artista.contains(p)).count();
            let longe = (d.segundos / segundos.max(1.0) - 1.0).abs();
            let serve = if quem { n == titulo.len() || (n > 0 && longe < 0.015) } else { n == titulo.len() && n > 1 && longe < 0.015 };
            serve.then_some((longe, d))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|x| x.1)
}

#[cfg(test)]
mod teste {
    use super::*;
    fn d(artista: &str, nome: &str, segundos: f64) -> Disco {
        Disco { artista: artista.into(), nome: nome.into(), segundos, ..Default::default() }
    }
    #[test]
    fn capa_so_com_certeza() {
        let v = [d("Theo Rubia", "Pode Morar Aqui", 566.0), d("Gui Brazil", "Pode Morar Aqui (Remix)", 186.0)];
        assert_eq!(certo("the rubia - pode", 571.0, &v).unwrap().segundos, 566.0);
        let v = [d("Jefferson & Suellen", "Cordeiro e Leão (Ao Vivo)", 590.0), d("Novo Canto", "Cordeiro e Leão", 255.0)];
        assert!(certo("Cordeiro e Leão", 272.0, &v).is_none(), "sem artista e com outra duração não dá para saber");
        assert_eq!(certo("Cordeiro e Leão - Novo Canto", 272.0, &v).unwrap().artista, "Novo Canto");
        let v = [d("Fernandinho", "Moisés\\Cântico à Moisés (Live)", 302.0), d("Fernandinho", "Formoso És", 274.0)];
        assert_eq!(certo("Fernandinho - Moisés bpm138", 274.0, &v).unwrap().segundos, 302.0);
        let v = [d("MORADA", "Emaus (Acústico)", 352.0), d("MORADA", "Emaús (feat. Poiema Music) [Ao Vivo]", 387.0)];
        assert_eq!(certo("Emaús - Morada - MultiTrack", 387.0, &v).unwrap().segundos, 387.0);
        assert_eq!(busca("Fernandinho - Moisés bpm138"), "Fernandinho Moisés");
        assert!(endereco("https://is1-ssl.mzstatic.com/a/100x100bb.jpg") && !endereco("https://mal.com/.mzstatic.com/100x100bb.jpg"));
    }
    #[test]
    fn tom_pelas_notas() {
        // Eb e Bb só diferem em uma nota: o Ab decide
        let mut t = [0.0; 12];
        for (n, v) in [("Bb", 18.0), ("Eb", 18.0), ("G", 11.0), ("F", 11.0), ("C", 10.0), ("D", 7.0), ("Ab", 9.0), ("A", 2.0)] {
            t[NOTAS.iter().position(|x| *x == n).unwrap()] = v;
        }
        assert_eq!(escolhe(&t, &[0.0; 12]).unwrap().0, "Eb");
        assert!(escolhe(&[0.0; 12], &[0.0; 12]).is_none());
    }
    /// Tom achado pelo som em cada música de uma biblioteca (MULTITRACK_BIB), só leitura.
    #[test]
    #[ignore]
    fn tom_de_verdade() {
        for p in std::fs::read_dir(std::env::var("MULTITRACK_BIB").unwrap()).unwrap().flatten() {
            let Ok(b) = std::fs::read(p.path().join("musica.json")) else { continue };
            let f: Ficha = serde_json::from_slice(&b).unwrap();
            let i = std::time::Instant::now();
            let t = tom(&p.path(), &f);
            println!("{} | ficha {:?} | som {t:?} | {:.1} s", f.nome, f.tom, i.elapsed().as_secs_f64());
            if std::env::var_os("MULTITRACK_REDE").is_some() {
                let v = procura(&busca(&f.nome)).unwrap();
                println!("    capa {:?}", certo(&f.nome, f.duracao as f64 / 48000.0, &v).map(|d| (&d.artista, &d.nome, d.segundos, imagem(&d.url, 600).map(|b| b.len()))));
            }
        }
    }
}
