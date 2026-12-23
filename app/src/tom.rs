//! Muda o tom e a velocidade de uma faixa já importada, um sem mexer no outro. Feito antes de tocar, nunca durante.

use std::io::{BufWriter, Write};
use std::path::Path;

extern "C" {
    fn tom_muda(entra: *const *const f32, sai: *const *mut f32, canais: i32, quadros: i32, quadros_sai: i32, semitons: f32) -> i32;
}

/// `veloc` 1.1 = 10% mais rápido.
pub fn muda(d: &[Vec<f32>], semitons: f32, veloc: f64) -> Option<Vec<Vec<f32>>> {
    let n = d.first()?.len();
    if d.iter().any(|c| c.len() != n) || n > i32::MAX as usize / 4 {
        return None;
    }
    let ns = tamanho(n as i64, veloc) as usize;
    let mut o = vec![vec![0f32; ns]; d.len()];
    let e: Vec<*const f32> = d.iter().map(|c| c.as_ptr()).collect();
    let s: Vec<*mut f32> = o.iter_mut().map(|c| c.as_mut_ptr()).collect();
    // os ponteiros valem `n` (entrada) e `ns` (saída) amostras cada e vivem até o fim da chamada
    (unsafe { tom_muda(e.as_ptr(), s.as_ptr(), d.len() as i32, n as i32, ns as i32, semitons) } != 0).then_some(o)
}

pub fn tamanho(quadros: i64, veloc: f64) -> i64 {
    (quadros as f64 / veloc).round() as i64
}

/// Click mais lento ou mais rápido: muda a distância entre as batidas, não o som delas.
fn click(d: &[Vec<f32>], veloc: f64) -> Option<Vec<Vec<f32>>> {
    let on = crate::biblioteca::ataques(&d[0])?;
    let ns = tamanho(d[0].len() as i64, veloc) as usize;
    Some(
        d.iter()
            .map(|c| {
                let mut o = vec![0f32; ns];
                for (i, &q) in on.iter().enumerate() {
                    let a = q.saturating_sub(48); // um respiro antes, para não cortar o ataque
                    let vai = tamanho(a as i64, veloc) as usize;
                    let prox = on.get(i + 1).map_or(c.len(), |x| x.saturating_sub(48));
                    let lugar = on.get(i + 1).map_or(ns, |x| tamanho(x.saturating_sub(48) as i64, veloc) as usize);
                    let n = (prox - a).min(lugar.saturating_sub(vai)).min(ns.saturating_sub(vai));
                    for k in 0..n {
                        o[vai + k] = c[a + k] * ((n - k) as f32 / 96.0).min(1.0);
                    }
                }
                o
            })
            .collect(),
    )
}

pub fn converte(de: &Path, para: &Path, canais: usize, semitons: i32, veloc: f64, e_click: bool) -> Result<(), String> {
    let e = |x: std::io::Error| x.to_string();
    let b = std::fs::read(de).map_err(e)?;
    let mut d = vec![Vec::with_capacity(b.len() / 2 / canais); canais];
    for q in b.chunks_exact(canais * 2) {
        for (c, x) in q.chunks_exact(2).enumerate() {
            d[c].push(i16::from_le_bytes([x[0], x[1]]) as f32 / 32768.0);
        }
    }
    drop(b);
    // faixa muda não precisa de conta
    let o = if d.iter().flatten().all(|x| *x == 0.0) {
        vec![vec![0.0; tamanho(d[0].len() as i64, veloc) as usize]; canais]
    } else {
        let c = if e_click && semitons == 0 { click(&d, veloc) } else { None };
        c.or_else(|| muda(&d, semitons as f32, veloc)).ok_or("não consegui converter esta faixa")?
    };
    let t = para.with_extension("novo");
    let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(&t).map_err(e)?);
    for i in 0..o[0].len() {
        for c in &o {
            w.write_all(&((c[i].clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()).map_err(e)?;
        }
    }
    w.flush().map_err(e)?;
    drop(w);
    std::fs::rename(&t, para).map_err(e)
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn sobe_a_nota_sem_sair_do_tempo() {
        const N: usize = 48000 * 4;
        // nota de 440 Hz que começa em 1 s e para em 3 s
        let s: Vec<f32> = (0..N).map(|i| if (48000..144000).contains(&i) { (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5 } else { 0.0 }).collect();
        for semi in [-5, -2, 1, 2, 6] {
            let o = muda(&[s.clone(), s.clone()], semi as f32, 1.0).unwrap();
            let c = &o[0];
            assert_eq!(c.len(), N);
            let voltas = c[72000..120000].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
            let quer = 440.0 * 2f64.powf(semi as f64 / 12.0);
            assert!((voltas - quer).abs() < 4.0, "{semi}: {voltas} Hz, queria {quer}");
            let forte = |a: usize, b: usize| (c[a..b].iter().map(|x| x * x).sum::<f32>() / (b - a) as f32).sqrt();
            assert!(forte(0, 40000) < 0.02 && forte(152000, N) < 0.02, "vazou para fora da nota");
            assert!((forte(60000, 130000) - 0.3535).abs() < 0.06, "volume mudou: {}", forte(60000, 130000));
            // começo e fim da nota no mesmo lugar (metade da força, janelas de 5 ms)
            let j: Vec<f32> = c.chunks(240).map(|x| (x.iter().map(|v| v * v).sum::<f32>() / 240.0).sqrt()).collect();
            let (a, b) = (j.iter().position(|x| *x > 0.17).unwrap() as f64 * 5.0, j.iter().rposition(|x| *x > 0.17).unwrap() as f64 * 5.0);
            println!("{semi:+}: {voltas} Hz, de {a} a {b} ms");
            assert!((a - 1000.0).abs() < 25.0 && (b - 2995.0).abs() < 25.0);
        }
    }
    #[test]
    fn velocidade_nao_muda_a_nota_e_o_click_fica_inteiro() {
        const N: usize = 48000 * 8;
        let s: Vec<f32> = (0..N).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.5).collect();
        let bip: Vec<f32> = (0..1200).map(|i| (i as f32 * 0.2).sin() * (1.0 - i as f32 / 1200.0)).collect();
        let mut c = vec![0f32; N];
        for k in 0..16 {
            c[k * 24000 + 100..k * 24000 + 1300].copy_from_slice(&bip);
        }
        for v in [0.8, 0.95, 1.1, 1.25] {
            let o = &muda(&[s.clone()], 0.0, v).unwrap()[0];
            assert_eq!(o.len(), (N as f64 / v).round() as usize);
            let voltas = o[96000..144000].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
            assert!((voltas - 440.0).abs() < 4.0, "{v}: {voltas}");
            let k = &click(&[c.clone()], v).unwrap()[0];
            let on = crate::biblioteca::ataques(k).unwrap();
            assert_eq!(on.len(), 16);
            for w in on.windows(2) {
                assert!(((w[1] - w[0]) as f64 - 24000.0 / v).abs() < 2.0);
            }
            assert!((k[on[3]..on[3] + 900].iter().map(|x| x * x).sum::<f32>() - k[on[9]..on[9] + 900].iter().map(|x| x * x).sum::<f32>()).abs() < 0.5);
        }
    }
}
