//! Ouve a faixa guia que vem na multitrack e descobre onde cada parte começa.
//! As guias prontas usam sempre as mesmas gravações, então basta comparar o jeito do som com um
//! pequeno dicionário (`guias.bin`): nada de internet nem de programa grande de reconhecer fala.

use crate::biblioteca::{Ficha, Parte};
use crate::motor::SR;
use rustfft::{num_complex::Complex, FftPlanner};
use std::path::Path;
use std::sync::OnceLock;

const N: usize = 12; // números por centésimo de segundo
const LIMITE: f32 = 0.55; // iguais ficam abaixo de 0,45; diferentes, acima de 0,7
type Som = Vec<[f32; N]>;

struct Modelo {
    /// nome da parte; vazio = fala conhecida que não é parte ("um", "cresce", "toda a banda")
    nome: String,
    som: Som,
}

fn modelos() -> &'static [Modelo] {
    static M: OnceLock<Vec<Modelo>> = OnceLock::new();
    M.get_or_init(|| {
        let mut b: &[u8] = include_bytes!("../guias.bin");
        let mut v = vec![];
        while b.len() > 3 {
            let n = b[0] as usize;
            let nome = String::from_utf8_lossy(&b[1..1 + n]).to_string();
            let q = u16::from_le_bytes([b[1 + n], b[2 + n]]) as usize;
            let d = &b[3 + n..3 + n + q * N];
            v.push(Modelo { nome, som: d.chunks_exact(N).map(|c| std::array::from_fn(|i| c[i] as i8 as f32 / 16.0)).collect() });
            b = &b[3 + n + q * N..];
        }
        v
    })
}

/// 48 kHz vira 16 kHz. `le` diz cada quadro já em mono: a faixa inteira não precisa estar na memória.
fn dezesseis(quadros: usize, le: impl Fn(usize) -> f32) -> Vec<f32> {
    const T: i64 = 24;
    let h: Vec<f32> = (-T..=T)
        .map(|k| {
            let x = k as f64 / 3.0 * std::f64::consts::PI * 0.92;
            let s = if k == 0 { 1.0 } else { x.sin() / x };
            (s * 0.92 / 3.0 * (0.5 + 0.5 * (std::f64::consts::PI * k as f64 / (T + 1) as f64).cos())) as f32
        })
        .collect();
    const PASSO: usize = 4096;
    let mut m = vec![0f32; PASSO * 3 + h.len()];
    let mut o = Vec::with_capacity(quadros / 3);
    while o.len() < quadros / 3 {
        let ini = o.len() as i64 * 3 - T;
        for (k, x) in m.iter_mut().enumerate() {
            *x = usize::try_from(ini + k as i64).ok().filter(|q| *q < quadros).map_or(0.0, &le);
        }
        let n = PASSO.min(quadros / 3 - o.len());
        o.extend((0..n).map(|i| h.iter().zip(&m[i * 3..]).map(|(h, x)| h * x).sum::<f32>()));
    }
    o
}

/// Trechos com fala, em centésimos de segundo.
fn trechos(d: &[f32]) -> Vec<(usize, usize)> {
    let e: Vec<f32> = d.chunks(160).map(|c| c.iter().fold(0f32, |m, x| m.max(x.abs()))).collect();
    let lim = e.iter().cloned().fold(0f32, f32::max) * 0.04;
    let (mut v, mut ini, mut ult) = (vec![], None, 0);
    for (i, x) in e.iter().chain(std::iter::repeat_n(&0f32, 20)).enumerate() {
        if *x > lim && lim > 1e-4 {
            ini.get_or_insert(i);
            ult = i;
        } else if let Some(a) = ini.filter(|_| i - ult > 18) {
            if ult - a > 8 {
                v.push((a, ult));
            }
            ini = None;
        }
    }
    v
}

/// Retrato do som a cada centésimo (cepstro em escala mel).
fn retrato(d: &[f32]) -> Som {
    static F: OnceLock<Vec<Vec<f32>>> = OnceLock::new();
    let filtros = F.get_or_init(|| {
        let mel = |f: f32| 1127.0 * (1.0 + f / 700.0).ln();
        let p: Vec<f32> = (0..28).map(|i| 700.0 * (((mel(150.0) + (mel(7000.0) - mel(150.0)) * i as f32 / 27.0) / 1127.0).exp() - 1.0) * 512.0 / 16000.0).collect();
        (0..26).map(|i| (0..257).map(|k| ((k as f32 - p[i]) / (p[i + 1] - p[i])).min((p[i + 2] - k as f32) / (p[i + 2] - p[i + 1])).max(0.0)).collect()).collect()
    });
    let fft = FftPlanner::new().plan_fft_forward(512);
    let n = d.len().saturating_sub(400) / 160 + 1;
    (0..n)
        .map(|q| {
            let mut b = vec![Complex::new(0f32, 0.0); 512];
            for i in 0..400 {
                let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / 399.0).cos();
                b[i].re = d.get(q * 160 + i).copied().unwrap_or(0.0) * 32768.0 * w;
            }
            fft.process(&mut b);
            let e: Vec<f32> = filtros.iter().map(|f| (f.iter().zip(&b).map(|(f, c)| f * c.norm_sqr()).sum::<f32>() + 100.0).ln()).collect();
            std::array::from_fn(|c| e.iter().enumerate().map(|(i, e)| e * (std::f32::consts::PI * (c + 1) as f32 * (i as f32 + 0.5) / 26.0).cos()).sum())
        })
        .collect()
}

/// Tira o jeito do microfone e o volume.
fn iguala(s: &[[f32; N]]) -> Som {
    let q = s.len().max(1) as f32;
    let me: [f32; N] = std::array::from_fn(|i| s.iter().map(|x| x[i]).sum::<f32>() / q);
    // um volume só para tudo: igualar cada número à parte daria força demais aos que são quase ruído
    let dv = (s.iter().flat_map(|x| (0..N).map(move |i| (x[i] - me[i]).powi(2))).sum::<f32>() / (q * N as f32)).sqrt() + 1e-6;
    s.iter().map(|x| std::array::from_fn(|i| ((x[i] - me[i]) / dv).clamp(-7.9, 7.9))).collect()
}

/// Diferença entre duas falas, deixando uma ser um pouco mais lenta que a outra.
fn diferenca(a: &Som, b: &Som) -> f32 {
    let r = a.len() as f32 / b.len().max(1) as f32;
    if !(0.6..1.7).contains(&r) {
        return 9.0;
    }
    let mut ant = vec![f32::INFINITY; b.len() + 1];
    ant[0] = 0.0;
    for x in a {
        let mut at = vec![f32::INFINITY; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            let d = x.iter().zip(y).map(|(p, q)| (p - q) * (p - q)).sum::<f32>().sqrt();
            at[j + 1] = d + ant[j].min(ant[j + 1]).min(at[j]);
        }
        ant = at;
    }
    ant[b.len()] / (a.len() + b.len()) as f32
}

/// Falas da guia, em 16 kHz: (segundo em que começa, nome). `None` = não conheço essa fala.
fn falas(som: &[f32]) -> Vec<(f64, Option<String>)> {
    let quieto = som.iter().fold(0f32, |m, x| m.max(x.abs())) * 0.04;
    let mut v = vec![];
    for (a, b) in trechos(som) {
        let s = retrato(&som[a * 160..(b * 160).min(som.len())]);
        // duas falas emendadas ("Refrão, toda a banda") são comparadas uma de cada vez
        let mut p = 0;
        while p < s.len() && (p == 0 || s.len() - p > 25) {
            let resto = &s[p..];
            let inteiro = iguala(resto);
            let melhor = modelos()
                .iter()
                .map(|m| {
                    let k = m.som.len();
                    let todo = (diferenca(&inteiro, &m.som), resto.len());
                    let so_o_comeco = if resto.len() > k + 15 { (diferenca(&iguala(&resto[..k]), &m.som), k) } else { (9.0, k) };
                    let x = if todo.0 <= so_o_comeco.0 { todo } else { so_o_comeco };
                    (x.0, x.1, &m.nome)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let t = (a + p) as f64 / 100.0;
            if cfg!(test) && std::env::var("MULTITRACK_VER").is_ok() {
                println!("    {t:.2} resto {} {:?}", resto.len(), melhor);
            }
            match melhor {
                Some((d, k, nome)) if d < LIMITE => {
                    v.push((t, Some(nome.clone())));
                    p += k;
                    // pula o respiro entre as duas
                    while s.len() > p + 25 && som[(a + p) * 160..(a + p + 1) * 160].iter().all(|x| x.abs() < quieto) {
                        p += 1;
                    }
                }
                _ => {
                    // o resto de uma fala já entendida ("Refrão 2, toda a banda") não faz falta
                    if p == 0 {
                        v.push((t, None));
                    }
                    break;
                }
            }
        }
    }
    v
}
/// Junta o que o reconhecedor de fala entendeu, sem repetir o que o dicionário já sabia.
fn soma_faladas(v: &mut Vec<(f64, Option<String>)>, novas: &[(f64, String)]) {
    let sabia: Vec<(f64, bool)> = v.iter().filter_map(|(t, n)| n.as_ref().map(|n| (*t, n.is_empty()))).collect();
    let base = |n: &str| n.trim_end_matches(|c: char| c == ' ' || c.is_ascii_digit()).to_string();
    for (t, n) in novas {
        // "Verso, 1, 2, 3, 4": a parte entra depois da contagem, não depois do nome
        if let Some(x) = v.iter_mut().find(|x| (1.5..5.0).contains(&(t - x.0)) && x.1.as_ref().is_some_and(|y| base(y) == base(n))) {
            x.0 = *t;
            continue;
        }
        if !sabia.iter().any(|(s, nada)| (s - t).abs() < if *nada { 0.3 } else { 4.0 }) {
            v.retain(|(s, x)| x.is_some() || !(-0.3..2.5).contains(&(t - s)));
            v.push((*t, Some(n.clone())));
        }
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
}
/// Partes pela guia, em 16 kHz. Cada fala vem antes do compasso em que a parte entra.
fn partes(f: &Ficha, som: &[f32]) -> (Vec<Parte>, usize) {
    let (c, comp) = (f.comeco(), f.batida() * f.tempos as f64);
    let mut v: Vec<Parte> = vec![];
    let mut nao = 0;
    if comp <= 0.0 {
        return (v, 0);
    }
    let mut ditas = falas(som);
    // voz que o dicionário não conhece: o reconhecedor de fala, se foi baixado, completa
    if ditas.iter().any(|x| x.1.is_none()) && crate::fala::tem() {
        if let Ok(p) = crate::fala::palavras(som) {
            soma_faladas(&mut ditas, &crate::fala::partes(&p));
        }
    }
    for (t, nome) in ditas {
        let Some(nome) = nome else {
            nao += 1;
            continue;
        };
        let q = c + ((t * SR - c) / comp + 0.45).ceil() * comp;
        let q = if q < 4800.0 { 0 } else { q.round() as i64 };
        if !nome.is_empty() && q < f.duracao - 4800 && v.last().is_none_or(|x| q - x.ini > 4800) {
            v.push(Parte { nome, ini: q });
        }
    }
    (v, nao)
}

/// Lê a faixa guia já importada.
pub fn da_faixa(p: &Path, f: &Ficha, canais: usize) -> Option<(Vec<Parte>, usize)> {
    let arq = std::fs::File::open(p).ok()?;
    // o arquivo é nosso e ninguém escreve nele depois de importado
    let mapa = unsafe { memmap2::Mmap::map(&arq).ok()? };
    let ch = canais.max(1);
    // a guia pode ter sido movida ou cortada: ouve como ela toca na música
    let quadros = (mapa.len() / 2 / ch) as i64;
    let (desl, de, ate) = f.faixas.iter().find(|x| x.guia.unwrap_or_else(|| crate::biblioteca::e_guia(&x.nome))).map_or((0, 0, quadros), |x| x.trecho(f.veloc, quadros));
    let le = |q: usize| {
        let q = q as i64 - desl;
        if q < de || q >= ate {
            return 0.0;
        }
        let i = q as usize * ch * 2;
        mapa[i..i + ch * 2].chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).sum::<f32>() / ch as f32
    };
    Some(partes(f, &dezesseis((desl + ate).max(0) as usize, le)))
}

#[cfg(test)]
mod teste {
    use super::*;
    use crate::biblioteca::decodifica;

    fn tudo(d: &[f32], ch: usize) -> Vec<f32> {
        dezesseis(d.len() / ch, |q| d[q * ch..(q + 1) * ch].iter().sum::<f32>() / ch as f32)
    }

    /// Refaz `guias.bin`. Cada linha de MULTITRACK_FALAS: arquivo, segundo, nome (separados por tab).
    #[test]
    #[ignore]
    fn faz_dicionario() {
        let lista = std::fs::read_to_string(std::env::var("MULTITRACK_FALAS").unwrap()).unwrap();
        let mut o = vec![];
        let mut arq = (String::new(), vec![]);
        for l in lista.lines().filter(|l| !l.is_empty()) {
            let c: Vec<&str> = l.split('\t').collect();
            if arq.0 != c[0] {
                let (ch, d) = decodifica(Path::new(c[0])).unwrap();
                arq = (c[0].into(), tudo(&d, ch));
            }
            let t: f64 = c[1].parse().unwrap();
            let tr = trechos(&arq.1);
            // no pack, a fala é o arquivo inteiro
            let (a, b) = if t < 0.0 { (tr[0].0, tr.last().unwrap().1) } else { *tr.iter().min_by(|x, y| (x.0 as f64 / 100.0 - t).abs().total_cmp(&(y.0 as f64 / 100.0 - t).abs())).unwrap() };
            let s = iguala(&retrato(&arq.1[a * 160..b * 160]));
            o.push(c[2].len() as u8);
            o.extend(c[2].as_bytes());
            o.extend((s.len() as u16).to_le_bytes());
            o.extend(s.iter().flatten().map(|x| (x * 16.0).round() as i8 as u8));
        }
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/guias.bin"), o).unwrap();
    }

    /// Aos pedaços tem que dar o mesmo que a conta com tudo na memória.
    #[test]
    fn dezesseis_em_pedacos_igual_ao_inteiro() {
        for (ch, n) in [(1usize, 100_001usize), (2, 36_866), (2, 50)] {
            let d: Vec<f32> = (0..n * ch).map(|i| ((i * i) as f32 * 0.00013).sin() * 0.7).collect();
            let m: Vec<f32> = d.chunks_exact(ch).map(|q| q.iter().sum::<f32>() / ch as f32).collect();
            let h: Vec<f32> = (-24i64..=24)
                .map(|k| {
                    let x = k as f64 / 3.0 * std::f64::consts::PI * 0.92;
                    let s = if k == 0 { 1.0 } else { x.sin() / x };
                    (s * 0.92 / 3.0 * (0.5 + 0.5 * (std::f64::consts::PI * k as f64 / 25.0).cos())) as f32
                })
                .collect();
            let certo: Vec<f32> = (0..n / 3).map(|i| h.iter().enumerate().map(|(k, h)| h * m.get((i as i64 * 3 + k as i64 - 24) as usize).copied().unwrap_or(0.0)).sum()).collect();
            assert!(tudo(&d, ch) == certo, "{ch} canais, {n} quadros");
        }
    }

    #[test]
    fn fala_completa_o_dicionario() {
        let d = |t: f64, n: Option<&str>| (t, n.map(str::to_string));
        let mut v = vec![d(4.0, Some("Verso 1")), d(20.0, None), d(30.0, Some("Ponte 2"))];
        soma_faladas(&mut v, &[(8.0, "Verso".into()), (20.3, "Refrão".into()), (30.1, "Ponte".into())]);
        assert_eq!(v, vec![d(8.0, Some("Verso 1")), d(20.3, Some("Refrão")), d(30.0, Some("Ponte 2"))]);
    }

    /// Compara as partes de cada música de MULTITRACK_BIB com o que só o reconhecedor de fala entende.
    #[test]
    #[ignore]
    fn fala_de_verdade() {
        for p in std::fs::read_dir(std::env::var("MULTITRACK_BIB").unwrap()).unwrap().flatten() {
            let Ok(b) = std::fs::read(p.path().join("musica.json")) else { continue };
            let f: Ficha = serde_json::from_slice(&b).unwrap();
            if std::env::var("MULTITRACK_SO").is_ok_and(|x| !f.nome.contains(&x)) {
                continue;
            }
            let Some(g) = f.faixas.iter().find(|x| x.guia == Some(true)) else { continue };
            let b = std::fs::read(p.path().join(&g.arq)).unwrap();
            let d: Vec<f32> = b.chunks_exact(2).map(|x| i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0).collect();
            let i = std::time::Instant::now();
            let so = crate::fala::partes(&crate::fala::palavras(&tudo(&d, g.canais)).unwrap());
            let s = i.elapsed().as_secs_f64();
            let (c, comp) = (f.comeco(), f.batida() * f.tempos as f64);
            let so: Vec<(i64, String)> = so.into_iter().map(|(t, n)| (((t * SR - c) / comp + 0.45).ceil() as i64, n)).collect();
            let certo: Vec<(i64, String)> = f.partes.iter().map(|x| (((x.ini as f64 - c) / comp).round() as i64, x.nome.clone())).collect();
            let ok = certo.iter().filter(|x| so.contains(x)).count();
            println!("{} | {ok} de {} | {s:.0} s\n   faltou {:?}\n   a mais {:?}", f.nome, certo.len(), certo.iter().filter(|x| !so.contains(x)).collect::<Vec<_>>(), so.iter().filter(|x| !certo.contains(x)).collect::<Vec<_>>());
            let (v, nao) = partes(&f, &tudo(&d, g.canais));
            println!("   JUNTOS ({nao} sem entender): {:?}", v.iter().map(|x| (((x.ini as f64 - c) / comp).round() as i64, x.nome.as_str())).collect::<Vec<_>>());
        }
    }

    /// Mostra o que a escuta acha em arquivos de guia (MULTITRACK_GUIAS, separados por ;).
    #[test]
    #[ignore]
    fn mostra_falas() {
        for a in std::env::var("MULTITRACK_GUIAS").unwrap().split(';') {
            let (ch, d) = decodifica(Path::new(a)).unwrap();
            println!("{a}");
            for (t, n) in falas(&tudo(&d, ch)) {
                println!("  {t:7.2} {n:?}");
            }
        }
    }
}
