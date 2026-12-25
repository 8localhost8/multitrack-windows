//! Voz guia gravada em português, embutida no programa.

use std::path::Path;
use std::sync::Arc;
use include_dir::{include_dir, Dir};
use symphonia::core::{io::MediaSourceStream, probe::Hint};

static PASTA: Dir = include_dir!("$CARGO_MANIFEST_DIR/vozes");

/// (nome sem número e sem extensão, som em 48 kHz mono)
pub fn carrega() -> Vec<(String, Vec<f32>)> {
    let mut a: Vec<_> = PASTA.files().collect();
    a.sort_by_key(|f| f.path().to_path_buf());
    a.iter()
        .filter_map(|f| {
            let nome = f.path().file_stem()?.to_string_lossy()[3..].to_string();
            let m = MediaSourceStream::new(Box::new(std::io::Cursor::new(f.contents())), Default::default());
            let (_, d) = crate::biblioteca::decodifica_fluxo(m, Hint::new()).ok()?;
            Some((nome, d))
        })
        .collect()
}

/// Jogo de vozes em uso: as do programa, com as de um pacote por cima.
pub struct Jogo {
    pub nomes: Vec<String>,
    pub sons: Arc<Vec<Vec<f32>>>,
    /// falas que só o pacote tem: (texto, nome)
    pub extras: Vec<(String, String)>,
}

/// Lê um pacote de guias: cada arquivo é uma fala, e o nome do arquivo diz qual.
pub fn com_pacote(base: &[(String, Vec<f32>)], pasta: Option<&Path>) -> Jogo {
    let mut v = base.to_vec();
    let mut extras = vec![];
    let nivel = |d: &[f32]| (d.iter().map(|x| x * x).sum::<f32>() / d.len().max(1) as f32).sqrt();
    let mut n: Vec<f32> = base.iter().map(|x| nivel(&x.1)).collect();
    n.sort_by(f32::total_cmp);
    let alvo = n.get(n.len() / 2).copied().unwrap_or(0.1);
    let mut do_pacote: Vec<(String, String, Vec<f32>)> = vec![];
    for a in pasta.map(crate::biblioteca::audios).unwrap_or_default() {
        let texto = a.file_stem().unwrap_or_default().to_string_lossy().trim().to_string();
        let s: String = crate::projeto::sem_acento(&texto).chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
        let s = s.split_whitespace().collect::<Vec<_>>().join("-");
        let nome = match s.as_str() {
            "4-4-slow-1" | "1" => "um",
            "4-4-slow-2" | "2" => "dois",
            "4-4-slow-3" | "3" => "tres",
            "4-4-slow-4" | "4" => "quatro",
            "6-8-slow-5" | "5" => "cinco",
            "6-8-slow-6" | "6" => "seis",
            x if x.contains("slow") || x.contains("fast") || x.contains("1234") || x.starts_with("guia") => continue,
            "soloo" => "solo",
            "sob-o-tom" => "sobe-o-tom",
            "repete" => "novamente",
            x => x,
        }
        .to_string();
        let Ok((ch, d)) = crate::biblioteca::decodifica(&a) else { continue };
        let d: Vec<f32> = d.chunks_exact(ch).map(|q| q.iter().sum::<f32>() / ch as f32).collect();
        let mx = d.iter().fold(0f32, |m, x| m.max(x.abs()));
        let (Some(i), Some(f)) = (d.iter().position(|x| x.abs() > mx * 0.03), d.iter().rposition(|x| x.abs() > mx * 0.03)) else { continue };
        if mx < 0.001 || f - i > 48000 * 6 || do_pacote.iter().any(|x| x.0 == nome) {
            continue;
        }
        let mut d = d[i.saturating_sub(480)..(f + 2400).min(d.len())].to_vec();
        some(&mut d, 1200);
        let g = (alvo / nivel(&d).max(1e-5)).min(0.95 / mx);
        d.iter_mut().for_each(|x| *x *= g);
        do_pacote.push((nome, texto, d));
    }
    // pacote que só tem "Introdução" ou só "Fim" também cobre "Intro" e "Final"
    for (de, para) in [("introducao", "intro"), ("fim", "final")] {
        if !do_pacote.iter().any(|x| x.0 == para) {
            if let Some(x) = do_pacote.iter().find(|x| x.0 == de).cloned() {
                do_pacote.push((para.into(), x.1, x.2));
            }
        }
    }
    for (nome, _, d) in &do_pacote {
        for x in v.iter_mut() {
            // "Refrão 2" sem gravação própria no pacote usa o "Refrão" dele, para não misturar vozes
            let numerada = x.0.strip_prefix(nome.as_str()).is_some_and(|r| r.len() == 2 && r.starts_with('-') && r.as_bytes()[1].is_ascii_digit());
            if x.0 == *nome || (numerada && !do_pacote.iter().any(|y| y.0 == x.0)) {
                x.1 = d.clone();
            }
        }
    }
    for (nome, texto, d) in do_pacote {
        if !v.iter().any(|x| x.0 == nome) {
            let mut c = texto.chars();
            extras.push((c.next().map(|x| x.to_uppercase().collect::<String>()).unwrap_or_default() + c.as_str(), nome.clone()));
            v.push((nome, d));
        }
    }
    let (nomes, sons) = v.into_iter().unzip();
    Jogo { nomes, sons: Arc::new(sons), extras }
}

pub fn acha(nomes: &[String], n: &str) -> Option<usize> {
    nomes.iter().position(|x| x == n)
}

pub fn numeros(nomes: &[String]) -> [usize; 6] {
    ["um", "dois", "tres", "quatro", "cinco", "seis"].map(|n| acha(nomes, n).expect("faltam os números da contagem"))
}

/// "Pré-refrão 2" vira "pre-refrao-2"; sem gravação própria, fala só "pre-refrao". "Refrão final" fala "refrao"
pub fn da_parte(nomes: &[String], parte: &str) -> Option<usize> {
    let s = crate::projeto::sem_acento(parte).replace(' ', "-");
    acha(nomes, &s).or_else(|| acha(nomes, s.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('-'))).or_else(|| acha(nomes, s.strip_suffix("-final")?))
}

/// Vozes no tamanho do andamento: número cabe num tempo, aviso cabe antes do "três, quatro".
/// Encurta sem mudar o tom da voz.
pub fn ajusta(vozes: &[Vec<f32>], numeros: &[usize; 6], batida: f64, tempos: i64) -> Vec<Vec<f32>> {
    if batida <= 0.0 {
        return vozes.to_vec();
    }
    vozes
        .iter()
        .enumerate()
        .map(|(i, v)| {
            if numeros.contains(&i) {
                let v = apara(v);
                let mut o = encurta(&v, v.len() as f64 / (batida * 0.86), 1.7);
                // andamento muito rápido: nunca invade o tempo seguinte
                let teto = (batida * 0.96) as usize;
                if o.len() > teto {
                    o.truncate(teto);
                    some(&mut o, 960);
                }
                o
            } else {
                let cabe = batida * (tempos - 2).max(1) as f64 - 2400.0;
                encurta(v, v.len() as f64 / cabe.max(4800.0), 1.3)
            }
        })
        .collect()
}

fn some(o: &mut [f32], n: usize) {
    let (l, n) = (o.len(), n.min(o.len()));
    for (i, x) in o[l - n..].iter_mut().enumerate() {
        *x *= 1.0 - (i + 1) as f32 / n as f32;
    }
}

/// Tira o finalzinho quase mudo.
fn apara(v: &[f32]) -> Vec<f32> {
    let e: Vec<f32> = v.chunks(240).map(|c| c.iter().map(|x| x * x).sum::<f32>() / c.len() as f32).collect();
    let mx = e.iter().cloned().fold(0f32, f32::max);
    let ult = e.iter().rposition(|x| *x > mx * 0.0032).unwrap_or(e.len()); // 25 dB abaixo
    let mut o = v[..((ult + 3) * 240).min(v.len())].to_vec();
    some(&mut o, 720);
    o
}

/// Acelera a fala mantendo o tom: cola pedaços de 30 ms escolhendo o ponto que melhor encaixa.
fn encurta(x: &[f32], fator: f64, maximo: f64) -> Vec<f32> {
    let fator = fator.min(maximo);
    const H: usize = 720;
    if fator <= 1.02 || x.len() < 4 * H {
        return x.to_vec();
    }
    let mut o = x[..H].to_vec();
    let mut rabo = H; // continuação natural do último pedaço
    let mut k = 1;
    loop {
        let ideal = (k as f64 * H as f64 * fator) as usize;
        if ideal + 2 * H + 480 >= x.len() || rabo + H >= x.len() {
            break;
        }
        let nota = |p: usize| {
            let (mut a, mut b) = (0f32, 1e-9f32);
            for i in (0..H).step_by(3) {
                a += x[rabo + i] * x[p + i];
                b += x[p + i] * x[p + i];
            }
            a / b.sqrt()
        };
        let melhor = |it: &mut dyn Iterator<Item = usize>| it.map(|p| (nota(p), p)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
        let g = melhor(&mut (ideal.saturating_sub(480)..ideal + 480).step_by(8));
        let p = melhor(&mut (g.saturating_sub(8)..g + 9));
        for i in 0..H {
            let w = i as f32 / H as f32;
            o.push(x[rabo + i] * (1.0 - w) + x[p + i] * w);
        }
        rabo = p + H;
        k += 1;
    }
    o.extend_from_slice(&x[rabo..]);
    o
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn cabem_no_andamento() {
        let v = carrega();
        assert_eq!(v.len(), 50);
        let nomes: Vec<String> = v.iter().map(|x| x.0.clone()).collect();
        let sons: Vec<Vec<f32>> = v.into_iter().map(|x| x.1).collect();
        let num = numeros(&nomes);
        for bpm in [70.0, 90.0, 120.0, 150.0, 190.0] {
            let b = 48000.0 * 60.0 / bpm;
            let a = ajusta(&sons, &num, b, 4);
            for i in num {
                assert!((a[i].len() as f64) < b * 0.97, "{} a {bpm}", nomes[i]);
            }
            let maior = a.iter().map(|x| x.len()).max().unwrap();
            println!("{bpm} BPM: maior fala {:.2} s, tres {:.2} s", maior as f64 / 48000.0, a[num[2]].len() as f64 / 48000.0);
            assert!(a.iter().flatten().all(|x| x.is_finite() && x.abs() < 1.0));
        }
    }
}
