//! Lê a foto de uma cifra, com cada acorde em cima da sílaba certa.
//! Usa o PP-OCR (PaddlePaddle, Apache 2.0). É opcional: a pessoa manda baixar uma vez (26 MB) e depois
//! funciona sem internet. A foto não sai do computador.

use crate::biblioteca::R;
use crate::{cifra, folha, pasta};
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Maior foto que entra. A tela já manda reduzida.
pub const MAIOR: u64 = 12 << 20;
/// Maior lado de uma folha escaneada dentro de um PDF.
pub const LADO: usize = 7200;
const ACHA: (&str, &str, &str) = ("acha.onnx", "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx/resolve/e6f4fa85f00e168c862bc462aebca69eef9b3d3d/inference.onnx", "a431985659dc921974177a95adcfbb90fd9e51989a5e04d70d0b75f597b6e61d");
const LE: (&str, &str, &str) = ("le.onnx", "https://huggingface.co/PaddlePaddle/PP-OCRv6_small_rec_onnx/resolve/b8f84f0b80c529de40b4fbb3544b84fa7233a513/inference.onnx", "5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634");
const SEM_TEXTO: &str = "Não achei uma cifra nessa foto. Tire de novo mais de perto, com luz e sem tremer.";

static PASTA: OnceLock<PathBuf> = OnceLock::new();
pub fn mora_em(raiz: &Path) {
    let _ = PASTA.set(raiz.join("foto"));
}
fn mora() -> Option<PathBuf> {
    PASTA.get().cloned().or_else(|| std::env::var_os("MULTITRACK_FOTO").map(PathBuf::from))
}
pub fn tem() -> bool {
    mora().is_some_and(|p| [ACHA.0, LE.0].iter().all(|n| p.join(n).is_file()))
}
/// Baixa, confere e guarda o leitor.
pub fn instala(aviso: &dyn Fn(String)) -> R<()> {
    let e = |x: std::io::Error| x.to_string();
    let p = mora().ok_or("Sem pasta para guardar")?;
    std::fs::create_dir_all(&p).map_err(e)?;
    for (i, (nome, url, soma)) in [ACHA, LE].into_iter().enumerate() {
        aviso(format!("Baixando o leitor de fotos: parte {} de 2", i + 1));
        let b = crate::analise::baixa(url, 30 << 20, 900)?;
        if Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect::<String>() != soma {
            return Err("O arquivo baixado veio diferente do esperado e foi descartado".into());
        }
        let novo = p.join(format!("{nome}.baixando"));
        std::fs::write(&novo, b).map_err(e)?;
        std::fs::rename(novo, p.join(nome)).map_err(e)?;
    }
    Ok(())
}

// as letras do português e dos acordes, e o lugar de cada uma na resposta do modelo; 0 é "nada aqui"
const LETRAS: &str = "!\"#%&'()*+,-./:;=?@[]_|0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyzª°ºÀÁÂÃÇÉÊÍÑÓÔÕÚÜàáâãçéêíñóôõøúüΔ–—‘’“”•…♭♯ ";
const ONDE: [u16; 129] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 21, 22, 23, 25, 27, 30, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 103, 108, 118, 124, 125, 126, 127, 131, 133, 134, 137, 141, 143, 144, 145, 150, 152, 156, 157, 158, 159, 163, 165, 166, 169, 173, 175, 176, 177, 180, 182, 184, 623, 698, 699, 702, 703, 704, 705, 708, 710, 1415, 1417, 18709];
const CLASSES: usize = 18710;
const DE_ACORDE: &str = "ABCDEFGmM#b0123456789/()+-°ºajdisugn";

struct Foto {
    w: usize,
    h: usize,
    /// azul, verde, vermelho: a ordem que o modelo espera
    cor: Vec<u8>,
}
impl Foto {
    /// JPG, ou os pontos crus que `folha::tira_fotos` guarda: "P6 largura altura 255" e as cores.
    fn abre(b: &[u8]) -> R<Foto> {
        let f = if b.starts_with(b"P5 ") || b.starts_with(b"P6 ") { Foto::crua(b) } else { Foto::jpg(b) }?;
        if f.w < 64 || f.h < 64 {
            return Err("Essa foto é pequena demais".into());
        }
        Ok(f.reduz())
    }
    fn crua(b: &[u8]) -> R<Foto> {
        let le = || {
            let n = b.iter().position(|x| *x == b'\n')?;
            let c: Vec<usize> = std::str::from_utf8(&b[3..n]).ok()?.split(' ').map(|x| x.parse().ok()).collect::<Option<_>>()?;
            let (w, h, v) = (*c.first()?, *c.get(1)?, &b[n + 1..]);
            if w > LADO || h > LADO {
                return None;
            }
            let cor: Vec<u8> = if b[1] == b'5' { v.iter().flat_map(|x| [*x; 3]).collect() } else { v.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0]]).collect() };
            (cor.len() == w * h * 3).then_some(Foto { w, h, cor })
        };
        le().ok_or("Não consegui abrir essa foto".into())
    }
    /// Folha escaneada com pontos demais: junta de quatro em quatro. Letra com mais de 30 pontos não ajuda o leitor.
    fn reduz(self) -> Foto {
        let k = self.w.max(self.h).div_ceil(4200);
        if k < 2 {
            return self;
        }
        let (w, h) = (self.w / k, self.h / k);
        let mut cor = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                for c in 0..3 {
                    let s: usize = (0..k * k).map(|i| self.cor[((y * k + i / k) * self.w + x * k + i % k) * 3 + c] as usize).sum();
                    cor.push((s / (k * k)) as u8);
                }
            }
        }
        Foto { w, h, cor }
    }
    fn jpg(jpg: &[u8]) -> R<Foto> {
        use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let ruim = |_| "Não consegui abrir essa foto".to_string();
        let o = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB).set_max_width(LADO).set_max_height(LADO);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(jpg), o);
        let mut cor = d.decode().map_err(ruim)?;
        let (w, h) = d.dimensions().ok_or("Não consegui abrir essa foto")?;
        if cor.len() != w * h * 3 {
            return Err("Não consegui abrir essa foto".into());
        }
        cor.chunks_exact_mut(3).for_each(|p| p.swap(0, 2));
        Ok(Foto { w, h, cor })
    }
    /// Um quarto de volta para a direita.
    fn gira(&self) -> Foto {
        let (w, h) = (self.h, self.w);
        let mut cor = Vec::with_capacity(self.cor.len());
        for y in 0..h {
            for x in 0..w {
                let i = ((self.h - 1 - x) * self.w + y) * 3;
                cor.extend_from_slice(&self.cor[i..i + 3]);
            }
        }
        Foto { w, h, cor }
    }
    /// A cor num ponto qualquer, misturando os quatro vizinhos.
    fn cor_em(&self, x: f32, y: f32) -> [f32; 3] {
        let (x, y) = (x.clamp(0.0, (self.w - 1) as f32), y.clamp(0.0, (self.h - 1) as f32));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let p = |x: usize, y: usize, c: usize| self.cor[(y * self.w + x) * 3 + c] as f32;
        std::array::from_fn(|c| (p(x0, y0, c) * (1.0 - fx) + p(x1, y0, c) * fx) * (1.0 - fy) + (p(x0, y1, c) * (1.0 - fx) + p(x1, y1, c) * fx) * fy)
    }
}

/// Onde o texto passa: pontos (x, y) de cada pedaço, na medida da foto.
fn acha(m: &Model, f: &Foto) -> R<Vec<Vec<(f32, f32)>>> {
    let r = (1600.0 / f.w.max(f.h) as f32).min(1.5);
    let lado = |x: usize| (((x as f32 * r / 32.0).round() as usize) * 32).max(32);
    let (w, h) = (lado(f.w), lado(f.h));
    let (kx, ky) = (f.w as f32 / w as f32, f.h as f32 / h as f32);
    let n = kx.max(ky).ceil().max(1.0) as usize; // foto maior que a conta: média dos pontos, para letra fina não sumir
    let mut v = vec![0f32; 3 * w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = [0f32; 3];
            for a in 0..n {
                for b in 0..n {
                    let c = f.cor_em((x as f32 + (b as f32 + 0.5) / n as f32) * kx - 0.5, (y as f32 + (a as f32 + 0.5) / n as f32) * ky - 0.5);
                    (0..3).for_each(|i| s[i] += c[i]);
                }
            }
            for c in 0..3 {
                v[c * w * h + y * w + x] = (s[c] / (n * n) as f32 / 255.0 - [0.485, 0.456, 0.406][c]) / [0.229, 0.224, 0.225][c];
            }
        }
    }
    let p = roda(m, [1, 3, h, w], v)?;
    if p.len() != w * h {
        return Err("O leitor de fotos respondeu errado".into());
    }
    Ok(manchas(w, h, |i| p[i] > 0.3)
        .into_iter()
        .filter(|g| g.len() >= 12 && g.iter().map(|i| p[*i as usize]).sum::<f32>() / g.len() as f32 >= 0.5)
        .map(|g| g.into_iter().map(|i| ((i as usize % w) as f32 * kx + kx * 0.5, (i as usize / w) as f32 * ky + ky * 0.5)).collect())
        .collect())
}
fn roda(m: &Model, lados: [usize; 4], v: Vec<f32>) -> R<Vec<f32>> {
    let ruim = |_| "O leitor de fotos não funcionou neste computador".to_string();
    let r: rten_tensor::Tensor<f32> = m.run_one(NdTensor::from_data(lados, v).view().into(), None).map_err(|e| ruim(e.to_string()))?.try_into().map_err(|_| ruim(String::new()))?;
    Ok(r.iter().copied().collect())
}
/// Grupos de pontos encostados, pelos oito lados.
fn manchas(w: usize, h: usize, tem: impl Fn(usize) -> bool) -> Vec<Vec<u32>> {
    let mut livre: Vec<bool> = (0..w * h).map(tem).collect();
    let (mut r, mut pilha) = (vec![], vec![]);
    for i in 0..w * h {
        if !std::mem::take(&mut livre[i]) {
            continue;
        }
        let mut g = vec![];
        pilha.push(i);
        while let Some(i) = pilha.pop() {
            g.push(i as u32);
            let (x, y) = (i % w, i / w);
            for b in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for a in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    if std::mem::take(&mut livre[b * w + a]) {
                        pilha.push(b * w + a);
                    }
                }
            }
        }
        r.push(g);
    }
    r
}

/// Quanto as linhas da folha estão tortas em cada ponto da foto.
struct Torto {
    c: [f32; 3],
    w: f32,
    h: f32,
}
impl Torto {
    fn mede(v: &[Vec<(f32, f32)>], f: &Foto) -> Torto {
        let (w, h) = (f.w as f32, f.h as f32);
        let mut l: Vec<([f32; 3], f32, f32)> = vec![]; // (1, x, y), inclinação, peso
        for g in v {
            let (x0, x1, y0, y1) = caixa(g.iter().copied());
            if !(x1 - x0 > 5.0 * (y1 - y0) || x1 - x0 > 0.12 * w) {
                continue;
            }
            let n = g.len() as f32;
            let (mx, my) = (g.iter().map(|p| p.0).sum::<f32>() / n, g.iter().map(|p| p.1).sum::<f32>() / n);
            let k = g.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f32>() / g.iter().map(|p| (p.0 - mx).powi(2)).sum::<f32>().max(1.0);
            if k.abs() < 0.5 {
                l.push(([1.0, (mx - w / 2.0) / w, (my - h / 2.0) / h], k, x1 - x0));
            }
        }
        let mut t = Torto { c: [0.0; 3], w, h };
        if l.is_empty() {
            return t;
        }
        let mut ks: Vec<f32> = l.iter().map(|x| x.1).collect();
        ks.sort_by(f32::total_cmp);
        t.c[0] = ks[ks.len() / 2];
        for _ in 0..4 {
            let bons: Vec<_> = l.iter().filter(|(a, k, _)| (k - (0..3).map(|i| t.c[i] * a[i]).sum::<f32>()).abs() < 0.02).collect();
            if bons.len() < 6 {
                break;
            }
            let (mut m, todo) = ([[0f64; 4]; 3], l.iter().map(|x| x.2 as f64).sum::<f64>());
            for (a, k, p) in bons {
                for i in 0..3 {
                    (0..3).for_each(|j| m[i][j] += (a[i] * a[j] * p) as f64);
                    m[i][3] += (a[i] * k * p) as f64;
                }
            }
            (1..3).for_each(|i| m[i][i] += 0.02 * todo);
            let Some(c) = resolve(m) else { break };
            t.c = c;
        }
        t
    }
    fn em(&self, x: f32, y: f32) -> f32 {
        self.c[0] + self.c[1] * (x - self.w / 2.0) / self.w + self.c[2] * (y - self.h / 2.0) / self.h
    }
    /// A altura que o ponto teria com a folha reta.
    fn reto(&self, x: f32, y: f32) -> f32 {
        let dx = x - self.w / 2.0;
        y - (self.c[0] + self.c[2] * (y - self.h / 2.0) / self.h) * dx - self.c[1] * dx * dx / 2.0 / self.w
    }
}
fn resolve(mut m: [[f64; 4]; 3]) -> Option<[f32; 3]> {
    for i in 0..3 {
        let p = (i..3).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, p);
        if m[i][i].abs() < 1e-9 {
            return None;
        }
        for j in 0..3 {
            if j != i {
                let k = m[j][i] / m[i][i];
                (i..4).for_each(|c| m[j][c] -= k * m[i][c]);
            }
        }
    }
    Some(std::array::from_fn(|i| (m[i][3] / m[i][i]) as f32))
}
fn caixa(p: impl Iterator<Item = (f32, f32)>) -> (f32, f32, f32, f32) {
    p.fold((f32::MAX, f32::MIN, f32::MAX, f32::MIN), |c, p| (c.0.min(p.0), c.1.max(p.0), c.2.min(p.1), c.3.max(p.1)))
}

/// Um pedaço de linha: a faixa inclinada onde o texto está.
struct Faixa {
    co: f32,
    si: f32,
    u0: f32,
    u1: f32,
    v0: f32,
    v1: f32,
}
impl Faixa {
    fn nova(p: &[(f32, f32)], t: &Torto) -> Faixa {
        let (x0, x1, y0, y1) = caixa(p.iter().copied());
        let k = t.em((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (co, si) = (1.0 / k.hypot(1.0), k / k.hypot(1.0));
        let (u0, u1, v0, v1) = caixa(p.iter().map(|p| (p.0 * co + p.1 * si, p.1 * co - p.0 * si)));
        let (w, h) = (u1 - u0, v1 - v0);
        let d = w * h * 0.8 / (w + h).max(1.0);
        Faixa { co, si, u0: u0 - d, u1: u1 + d, v0: v0 - d, v1: v1 + d }
    }
    fn altura(&self) -> f32 {
        self.v1 - self.v0
    }
    fn tem(&self, x: f32, y: f32) -> bool {
        let (u, v) = (x * self.co + y * self.si, y * self.co - x * self.si);
        u >= self.u0 && u <= self.u1 && v >= self.v0 && v <= self.v1
    }
}

#[derive(Clone)]
struct Sinal {
    c: char,
    /// onde fica na foto, ao longo da linha
    u: f32,
    certeza: f32,
}
/// Lê uma faixa três vezes na mesma resposta: com todas as letras, só com as de acorde e só com as notas.
fn le_faixa(m: &Model, f: &Foto, q: &Faixa) -> R<[Vec<Sinal>; 3]> {
    const H: usize = 48;
    let k = q.altura() / H as f32;
    if k * H as f32 <= 6.0 {
        return Ok([vec![], vec![], vec![]]);
    }
    let larg = (((q.u1 - q.u0) / k).ceil() as usize).clamp(8, 4800);
    let w = larg.max(64);
    let n = k.ceil().max(1.0) as usize;
    let mut v = vec![0f32; 3 * H * w];
    for y in 0..H {
        for x in 0..larg {
            let mut s = [0f32; 3];
            for a in 0..n {
                for b in 0..n {
                    let (u, t) = (q.u0 + (x as f32 + b as f32 / n as f32) * k, q.v0 + (y as f32 + a as f32 / n as f32) * k);
                    let c = f.cor_em(u * q.co - t * q.si, u * q.si + t * q.co);
                    (0..3).for_each(|i| s[i] += c[i]);
                }
            }
            (0..3).for_each(|c| v[c * H * w + y * w + x] = s[c] / (n * n) as f32 / 127.5 - 1.0);
        }
    }
    let p = roda(m, [1, 3, H, w], v)?;
    let passos = p.len() / CLASSES;
    if passos == 0 || p.len() % CLASSES != 0 {
        return Err("O leitor de fotos respondeu errado".into());
    }
    let passo = w as f32 / passos as f32 * k;
    let todas: Vec<(usize, char)> = ONDE.iter().map(|i| *i as usize).zip(LETRAS.chars()).collect();
    let acorde: Vec<(usize, char)> = todas.iter().copied().filter(|x| DE_ACORDE.contains(x.1)).collect();
    let nota: Vec<(usize, char)> = todas.iter().copied().filter(|x| ('A'..='G').contains(&x.1)).collect();
    Ok([&todas, &acorde, &nota].map(|l| {
        let mut r: Vec<(Sinal, f32)> = vec![];
        let mut era = None;
        for (t, p) in p.chunks_exact(CLASSES).enumerate() {
            let (i, c, x) = l.iter().map(|(i, c)| (*i, *c, p[*i])).fold((0, ' ', p[0]), |a, b| if b.2 > a.2 { b } else { a });
            let u = q.u0 + (t as f32 + 0.5) * passo;
            if i > 0 && era == Some(i) {
                r.last_mut().unwrap().1 = u;
            } else if i > 0 {
                r.push((Sinal { c, u, certeza: x }, u));
            }
            era = Some(i);
        }
        r.into_iter().map(|(s, fim)| Sinal { u: (s.u + fim) / 2.0, ..s }).collect()
    }))
}

/// O que está escrito na folha e o modelo não viu: quase sempre um acorde de uma letra só, longe dos outros.
fn tinta(f: &Foto, ja: &[Faixa], m: f32) -> Vec<Vec<(f32, f32)>> {
    let m = m * 0.62; // mais ou menos a altura de uma maiúscula
    let (w, h) = (f.w, f.h);
    let claro = |i: usize| f.cor[i * 3..i * 3 + 3].iter().copied().min().unwrap(); // acorde colorido fica escuro também
    let mut soma = vec![0u32; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut l = 0u32;
        for x in 0..w {
            l += claro(y * w + x) as u32;
            soma[(y + 1) * (w + 1) + x + 1] = soma[y * (w + 1) + x + 1].wrapping_add(l);
        }
    }
    let raio = ((m * 1.25) as usize).max(4);
    let escuro = |i: usize| {
        let (x, y) = (i % w, i / w);
        let (x0, x1, y0, y1) = (x.saturating_sub(raio), (x + raio + 1).min(w), y.saturating_sub(raio), (y + raio + 1).min(h));
        let s = soma[y1 * (w + 1) + x1].wrapping_sub(soma[y0 * (w + 1) + x1]).wrapping_sub(soma[y1 * (w + 1) + x0]).wrapping_add(soma[y0 * (w + 1) + x0]);
        (claro(i) as f32) < s as f32 / ((x1 - x0) * (y1 - y0)) as f32 * 0.8
    };
    let mut v: Vec<[f32; 4]> = manchas(w, h, escuro)
        .into_iter()
        .filter(|g| g.len() as f32 > 0.04 * m * m)
        .map(|g| caixa(g.iter().map(|i| ((*i as usize % w) as f32, (*i as usize / w) as f32))))
        .filter(|(x0, x1, y0, y1)| {
            let (a, b) = (x1 - x0 + 1.0, y1 - y0 + 1.0);
            b > 0.35 * m && b < 1.7 * m && a > 0.12 * m && a < 2.2 * m && !ja.iter().any(|q| q.tem((x0 + x1) / 2.0, (y0 + y1) / 2.0))
        })
        .map(|(x0, x1, y0, y1)| [x0, y0, x1 + 1.0, y1 + 1.0])
        .collect();
    v.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut r: Vec<[f32; 4]> = vec![];
    for b in v {
        match r.iter_mut().find(|q| b[0] - q[2] < 0.45 * m && b[3].min(q[3]) - b[1].max(q[1]) > 0.3 * m) {
            Some(q) => *q = [q[0].min(b[0]), q[1].min(b[1]), q[2].max(b[2]), q[3].max(b[3])],
            None => r.push(b),
        }
    }
    r.retain(|q| q[3] - q[1] > 0.6 * m && q[2] - q[0] < 6.0 * m);
    r.truncate(200); // foto de outra coisa: folha de árvore, tecido
    r.into_iter().map(|q| vec![(q[0], q[1]), (q[2], q[1]), (q[0], q[3]), (q[2], q[3])]).collect()
}

/// Uma palavra, com o lugar de cada letra.
struct Palavra {
    s: Vec<Sinal>,
    /// a mesma faixa lida só com letras de acorde, para quando a linha for de acordes
    so_acorde: Vec<Sinal>,
    y: f32,
    alt: f32,
}
fn texto(s: &[Sinal]) -> String {
    s.iter().map(|x| x.c).collect()
}
/// "DA" são dois acordes: cada maiúscula começa um, menos o baixo de "D/F#".
fn separa(s: &[Sinal]) -> Vec<Vec<Sinal>> {
    let mut r: Vec<Vec<Sinal>> = vec![];
    for (i, x) in s.iter().enumerate() {
        if r.is_empty() || (('A'..='G').contains(&x.c) && i > 0 && s[i - 1].c != '/' && s[i - 1].c != '(') {
            r.push(vec![]);
        }
        r.last_mut().unwrap().push(x.clone());
    }
    r
}
fn e_acorde(s: &[Sinal]) -> bool {
    !s.is_empty() && separa(s).iter().all(|a| cifra::acorde(&texto(a)))
}
fn em_palavras(q: &Faixa, l: [Vec<Sinal>; 3], t: &Torto) -> Vec<Palavra> {
    let [todas, acorde, nota] = l;
    let ps: Vec<Vec<Sinal>> = todas.split(|s| s.c == ' ').filter(|p| !p.is_empty()).map(<[Sinal]>::to_vec).collect();
    let meio = (q.v0 + q.v1) / 2.0;
    (0..ps.len())
        .map(|i| {
            let de = if i == 0 { f32::MIN } else { (ps[i - 1].last().unwrap().u + ps[i][0].u) / 2.0 };
            let ate = ps.get(i + 1).map_or(f32::MAX, |p| (p[0].u + ps[i].last().unwrap().u) / 2.0);
            let u = ps[i][0].u;
            let y = t.reto(u * q.co - meio * q.si, u * q.si + meio * q.co);
            let daqui = |l: &[Sinal]| l.iter().filter(|s| s.u >= de && s.u < ate).cloned().collect::<Vec<_>>();
            // "0" sozinho em cima da letra é um C ou um D mal impresso
            let so_acorde = Some(daqui(&acorde)).filter(|s| e_acorde(s) || ps[i].len() > 1).unwrap_or_else(|| daqui(&nota));
            Palavra { so_acorde, s: ps[i].clone(), y, alt: q.altura() }
        })
        .collect()
}

pub struct Lida {
    pub texto: String,
    /// palavras em que o leitor ficou em dúvida
    pub duvidas: Vec<String>,
}
/// Junta as palavras em linhas, arruma os acordes e escreve a folha.
fn monta(mut v: Vec<Palavra>) -> Lida {
    v.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut ls: Vec<(f32, f32, Vec<Palavra>)> = vec![]; // altura, tamanho, palavras
    for p in v {
        match ls.last_mut() {
            Some(l) if (p.y - l.0).abs() < 0.45 * p.alt.max(l.1) => {
                l.0 += (p.y - l.0) / (l.2.len() + 1) as f32;
                l.2.push(p);
            }
            _ => ls.push((p.y, p.alt, vec![p])),
        }
    }
    let (mut g, mut de_acordes, mut duvidas) = (vec![], vec![], vec![]);
    for (y, _, mut ps) in ls {
        ps.sort_by(|a, b| a.s[0].u.total_cmp(&b.s[0].u));
        let sao = ps.iter().filter(|p| e_acorde(&p.s)).count();
        let acordes = sao > 0 && sao as f32 >= 0.6 * ps.len() as f32;
        if acordes {
            de_acordes.push(y as f64);
        }
        for p in ps {
            let troca = acordes && !e_acorde(&p.s) && !texto(&p.s).contains(['(', ')', '*']) && e_acorde(&p.so_acorde);
            let s = if troca { p.so_acorde } else { p.s };
            let t = texto(&s);
            if troca || s.iter().any(|x| x.certeza < 0.5) || (acordes && !e_acorde(&s)) {
                duvidas.push(t);
            }
            let alt = p.alt as f64;
            for a in if acordes && e_acorde(&s) { separa(&s) } else { vec![s] } {
                let n = a.len();
                let u = |i: usize| a[i].u as f64;
                let vao = if n > 1 { (u(n - 1) - u(0)) / (n - 1) as f64 } else { alt * 0.35 };
                // o fim de uma letra é o começo da outra; a última recua, para a palavra seguinte não grudar
                let x = |i: usize| if i == 0 { u(0) - vao / 2.0 } else if i == n { u(n - 1) + vao * 0.3 } else { (u(i - 1) + u(i)) / 2.0 };
                g.extend(a.iter().enumerate().map(|(i, c)| folha::Letra { x: x(i), fim: x(i + 1), y: y as f64, tam: alt * 0.8, s: c.c.to_string() }));
            }
        }
    }
    duvidas.sort();
    duvidas.dedup();
    duvidas.truncate(12);
    Lida { texto: folha::folha_com(g, &|y| de_acordes.iter().any(|a| (a - y).abs() < 0.01).then_some(true)), duvidas }
}

/// Lê a foto inteira. `aviso` recebe quantos pedaços já foram e o total.
pub fn le(jpg: &[u8], onde: &Path, aviso: &mut dyn FnMut(usize, usize)) -> R<Lida> {
    let abre = |n: &str| Model::load_file(onde.join(n)).map_err(|_| "O leitor de fotos está com defeito. Baixe de novo.".to_string());
    let (ma, ml) = (abre(ACHA.0)?, abre(LE.0)?);
    let mut f = Foto::abre(jpg)?;
    let mut v = acha(&ma, &f)?;
    // foto deitada: as linhas aparecem em pé
    let em_pe = v.iter().map(|g| caixa(g.iter().copied())).fold(0.0, |s, (x0, x1, y0, y1)| s + (y1 - y0) - (x1 - x0));
    if em_pe > 0.0 {
        f = f.gira();
        v = acha(&ma, &f)?;
    }
    for volta in [false, true] {
        let t = Torto::mede(&v, &f);
        let faixas: Vec<Faixa> = v.iter().map(|g| Faixa::nova(g, &t)).filter(|q| q.altura() > 6.0).take(600).collect();
        if faixas.is_empty() {
            return Err(SEM_TEXTO.into());
        }
        let mut alt: Vec<f32> = faixas.iter().map(Faixa::altura).collect();
        alt.sort_by(f32::total_cmp);
        let soltas: Vec<Faixa> = tinta(&f, &faixas, alt[alt.len() / 2]).iter().map(|g| Faixa::nova(g, &t)).collect();
        // de ponta-cabeça o leitor quase não tem certeza de nada: as maiores linhas contam primeiro
        if !volta {
            let mut maiores: Vec<&Faixa> = faixas.iter().collect();
            maiores.sort_by(|a, b| (b.u1 - b.u0).total_cmp(&(a.u1 - a.u0)));
            let (mut n, mut s) = (0, 0.0);
            for q in maiores.into_iter().take(4) {
                for x in &le_faixa(&ml, &f, q)?[0] {
                    (n, s) = (n + 1, s + x.certeza);
                }
            }
            if n == 0 || s / (n as f32) < 0.75 {
                let g = f.gira().gira();
                let w = acha(&ma, &g)?;
                let t = Torto::mede(&w, &g);
                let mut maiores: Vec<Faixa> = w.iter().map(|x| Faixa::nova(x, &t)).collect();
                maiores.sort_by(|a, b| (b.u1 - b.u0).total_cmp(&(a.u1 - a.u0)));
                let (mut n2, mut s2) = (0, 0.0);
                for q in maiores.iter().take(4) {
                    for x in &le_faixa(&ml, &g, q)?[0] {
                        (n2, s2) = (n2 + 1, s2 + x.certeza);
                    }
                }
                if n2 > 0 && (n == 0 || s2 / n2 as f32 > s / n as f32) {
                    (f, v) = (g, w);
                    continue;
                }
            }
        }
        let (total, mut ps) = (faixas.len() + soltas.len(), vec![]);
        for (i, q) in faixas.iter().chain(&soltas).enumerate() {
            aviso(i, total);
            let l = le_faixa(&ml, &f, q)?;
            let solta = i >= faixas.len();
            // mancha, risco ou dedo também são escuros: solto, só entra o que for acorde
            ps.extend(em_palavras(q, l, &t).into_iter().filter(|p| !solta || (e_acorde(&p.s) && p.s.iter().all(|x| x.certeza > 0.5))));
        }
        let r = monta(ps);
        return if r.texto.trim().chars().count() < 12 { Err(SEM_TEXTO.into()) } else { Ok(r) };
    }
    Err(SEM_TEXTO.into())
}

/// `multitrack --le-foto entra.jpg leitor sai.json`: em outro processo, a memória volta toda no fim.
pub fn se_pediram() {
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() == 5 && a[1] == "--le-foto" {
        std::panic::set_hook(Box::new(|_| {})); // nada da foto pode ir para o registro
        let r = std::panic::catch_unwind(|| {
            let mut diz = |i: usize, n: usize| {
                println!("{i} {n}");
                let _ = std::io::stdout().flush();
            };
            le(&std::fs::read(&a[2]).map_err(|e| e.to_string())?, Path::new(&a[3]), &mut diz)
        });
        let v = match r {
            Ok(Ok(l)) => json!({"texto": l.texto, "duvidas": l.duvidas}),
            Ok(Err(m)) => json!({"erro": m}),
            Err(_) => json!({"erro": "Não consegui ler essa foto"}),
        };
        let ok = std::fs::write(&a[4], v.to_string()).is_ok();
        std::process::exit(!ok as i32);
    }
}

/// Guarda a foto que chegou num arquivo passageiro e lê em outra cópia do programa, em prioridade baixa.
pub fn recebe(dir: &Path, de: &mut dyn Read, aviso: &(dyn Fn(String) + Sync)) -> R<Value> {
    let onde = mora().filter(|_| tem()).ok_or("Baixe antes o leitor de fotos")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (jpg, sai) = (dir.join("foto-chegando.jpg"), dir.join("foto-lida.json"));
    let r = (|| {
        let mut f = std::fs::File::create(&jpg).map_err(|e| e.to_string())?;
        let n = std::io::copy(&mut de.take(MAIOR + 1), &mut f).map_err(|_| "O envio parou no meio. Tente de novo.")?;
        if n > MAIOR {
            return Err("Essa foto é grande demais".into());
        }
        drop(f);
        let mut comeco = [0u8; 3];
        if std::fs::File::open(&jpg).and_then(|mut f| f.read_exact(&mut comeco)).is_err() || comeco != [0xff, 0xd8, 0xff] {
            return Err("Não consegui abrir essa foto".into());
        }
        aviso("Lendo a foto...".into());
        let v = le_arquivo(&jpg, &onde, &sai, aviso)?;
        Ok(pasta::da_foto(v["texto"].as_str().unwrap_or_default(), v["duvidas"].clone()))
    })();
    // a foto não fica guardada
    let _ = std::fs::remove_file(&jpg);
    let _ = std::fs::remove_file(&sai);
    r
}
fn le_arquivo(jpg: &Path, onde: &Path, sai: &Path, aviso: &(dyn Fn(String) + Sync)) -> R<Value> {
    let _ = std::fs::remove_file(sai);
    filho(jpg, onde, sai, aviso)?;
    let v: Value = serde_json::from_slice(&std::fs::read(sai).map_err(|_| "Não consegui ler essa foto")?).map_err(|_| "Não consegui ler essa foto")?;
    match v["erro"].as_str() {
        Some(e) => Err(e.into()),
        None => Ok(v),
    }
}
/// As folhas escaneadas de um PDF, lidas uma a uma e juntadas na ordem. Folha sem cifra é pulada.
pub fn le_folhas(folhas: &[PathBuf], dir: &Path, aviso: &(dyn Fn(String) + Sync)) -> R<Value> {
    let onde = mora().filter(|_| tem()).ok_or("Baixe antes o leitor de fotos")?;
    let (mut textos, mut duvidas, mut fotos, mut erro) = (vec![], vec![], vec![], String::from(SEM_TEXTO));
    for (i, p) in folhas.iter().enumerate() {
        let diz = |m: String| aviso(if folhas.len() > 1 { format!("Folha {} de {}. {m}", i + 1, folhas.len()) } else { m });
        match le_arquivo(p, &onde, &dir.join("lida.json"), &diz) {
            Ok(v) => {
                textos.push(v["texto"].as_str().unwrap_or_default().trim_matches('\n').to_string());
                duvidas.extend(v["duvidas"].as_array().cloned().unwrap_or_default());
                // para conferir ao lado do texto
                let b = std::fs::read(p).unwrap_or_default();
                if b.starts_with(&[0xff, 0xd8]) && b.len() < 3 << 20 {
                    use base64::Engine;
                    fotos.push(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)));
                }
            }
            Err(e) => erro = e,
        }
    }
    if textos.is_empty() {
        return Err(erro);
    }
    duvidas.truncate(12);
    let mut v = pasta::da_foto(&folha::junta(textos.iter().cloned()), json!(duvidas));
    v["fotos"] = json!(fotos);
    v["puladas"] = json!(folhas.len() - textos.len());
    Ok(v)
}
fn filho(jpg: &Path, onde: &Path, sai: &Path, aviso: &(dyn Fn(String) + Sync)) -> R<()> {
    let eu = match std::env::var_os("MULTITRACK_PROGRAMA").filter(|_| cfg!(test)) {
        Some(p) => PathBuf::from(p),
        None => std::env::current_exe().map_err(|e| e.to_string())?,
    };
    #[cfg(unix)]
    let mut c = {
        // foto estragada não pode tomar a memória toda do notebook; lendo uma folha, o pico é de uns 310 MB
        let mut c = Command::new("prlimit");
        c.args(["--as=2147483648", "--fsize=20971520", "--core=0", "nice", "-n", "15"]).arg(eu);
        c
    };
    #[cfg(not(unix))]
    let mut c = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(eu);
        c.creation_flags(0x0800_4000); // sem janela preta, prioridade baixa
        c
    };
    let mut f = c.arg("--le-foto").args([jpg, onde, sai]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| "Não consegui abrir o leitor de fotos")?;
    #[cfg(windows)]
    let _cerca = crate::compacto::Cerca::nova(&mut f, 3 << 29)?;
    let diz = f.stdout.take().unwrap();
    std::thread::scope(|s| {
        s.spawn(move || {
            for l in std::io::BufReader::new(diz).lines().map_while(Result::ok) {
                if let Some((i, n)) = l.split_once(' ').and_then(|(i, n)| Some((i.parse::<usize>().ok()?, n.trim().parse::<usize>().ok()?))) {
                    aviso(format!("Lendo a foto: {}%", i * 100 / n.max(1)));
                }
            }
        });
        let fim = Instant::now() + Duration::from_secs(420);
        loop {
            if let Some(r) = f.try_wait().map_err(|e| e.to_string())? {
                return if r.success() { Ok(()) } else { Err("Não consegui ler essa foto".into()) };
            }
            if Instant::now() > fim {
                let _ = f.kill();
                let _ = f.wait();
                return Err("Essa foto demorou demais para ser lida".into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    })
}

#[cfg(test)]
mod teste {
    use super::*;

    /// Letras numa linha, com 20 pontos por letra. `_` é um vão.
    fn linha(x: f32, y: f32, t: &str) -> Vec<Palavra> {
        let s: Vec<Sinal> = t.chars().enumerate().map(|(i, c)| Sinal { c: if c == '_' { ' ' } else { c }, u: x + i as f32 * 20.0, certeza: 1.0 }).collect();
        let q = Faixa { co: 1.0, si: 0.0, u0: x, u1: x + t.len() as f32 * 20.0, v0: y - 25.0, v1: y + 25.0 };
        em_palavras(&q, [s.clone(), s, vec![]], &Torto { c: [0.0; 3], w: 2000.0, h: 2000.0 })
    }
    #[test]
    fn acordes_grudados_e_soltos() {
        let mut v = linha(100.0, 100.0, "Santo_santo_senhor");
        v.extend(linha(100.0, 50.0, "GD/F#"));
        v.extend(linha(340.0, 52.0, "Em7"));
        let t = monta(v).texto;
        let ls: Vec<&str> = t.split('\n').collect();
        assert_eq!(ls[1].trim(), "Santo santo senhor", "{t}");
        assert_eq!(ls[0].split_whitespace().collect::<Vec<_>>(), ["G", "D/F#", "Em7"], "{t}");
        assert_eq!(ls[0].find("Em7"), ls[1].find("senhor"), "{t}");
    }
    #[test]
    fn acorde_mal_lido_avisa() {
        let mut v = linha(100.0, 50.0, "G");
        v.extend(linha(200.0, 50.0, "0").into_iter().map(|p| Palavra { so_acorde: vec![Sinal { c: 'C', ..p.s[0] }], ..p }));
        v.extend(linha(300.0, 50.0, "Am"));
        v.extend(linha(100.0, 100.0, "Santo_santo_senhor"));
        let l = monta(v);
        assert_eq!((l.texto.lines().next().unwrap().split_whitespace().collect::<Vec<_>>(), l.duvidas), (vec!["G", "C", "Am"], vec!["C".to_string()]));
    }
    #[test]
    fn titulo_da_folha_nao_e_letra() {
        let le = |t: &str| {
            let v = pasta::da_foto(t, json!([]));
            (v["titulo"].as_str().unwrap_or("").to_string(), v["tom"].as_str().unwrap().to_string(), v["texto"].as_str().unwrap().to_string())
        };
        let folha = "  E        A\nA cada novo dia\n  B7       E\nUma canção";
        let (nome, tom, texto) = le(&format!("      CANÇÃO INVENTADA\n      Fulano de Tal\nTom: E\n\n{folha}"));
        assert_eq!((nome.as_str(), tom.as_str()), ("CANÇÃO INVENTADA / Fulano de Tal", "E"));
        assert!(texto.contains("A cada novo dia") && !texto.contains("INVENTADA"), "{texto}");
        // letra colada no acorde, verso falado comprido ou folha sem título ficam como estão
        for t in [folha.to_string(), format!("Um verso sem acorde\n{folha}"), format!("Um verso\nDois versos\nTrês versos\n\n\n{folha}")] {
            let (nome, _, texto) = le(&t);
            assert!(nome.is_empty() && texto.lines().filter(|l| !l.trim().is_empty()).count() == t.lines().filter(|l| !l.trim().is_empty()).count(), "{t}\n{texto}");
        }
    }
    #[test]
    fn girar_quatro_vezes_volta() {
        let f = Foto { w: 2, h: 3, cor: (0..18).collect() };
        let g = f.gira();
        assert_eq!((g.w, g.h, &g.cor[..3]), (3, 2, &f.cor[12..15]));
        assert_eq!(g.gira().gira().gira().cor, f.cor);
    }
    #[test]
    fn tabela_de_letras() {
        assert_eq!(LETRAS.chars().count(), ONDE.len());
        assert!(ONDE.iter().all(|i| *i > 0 && (*i as usize) < CLASSES) && DE_ACORDE.chars().all(|c| LETRAS.contains(c)));
    }
    #[test]
    fn foto_que_nao_e_foto() {
        assert!(Foto::abre(b"\xff\xd8\xffnada").is_err());
    }
}
