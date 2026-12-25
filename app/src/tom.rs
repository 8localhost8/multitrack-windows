//! Muda o tom e a velocidade de uma faixa já importada, um sem mexer no outro. Feito antes de tocar, nunca durante.

use std::io::{BufWriter, Write};
use std::os::raw::c_void;
use std::path::Path;

type Recebe = extern "C" fn(*mut c_void, *const f32, i32) -> i32;
extern "C" {
    fn tom_corre(entra: *const i16, canais: i32, quadros: i32, quadros_sai: i32, semitons: f32, recebe: Recebe, quem: *mut c_void) -> i32;
}

pub fn tamanho(quadros: i64, veloc: f64) -> i64 {
    (quadros as f64 / veloc).round() as i64
}

/// Quem grava a faixa nova, com o primeiro erro que aparecer.
struct Grava {
    w: BufWriter<std::fs::File>,
    erro: Option<std::io::Error>,
}
impl Grava {
    fn poe(&mut self, d: impl Iterator<Item = f32>) -> bool {
        for x in d {
            if let Err(m) = self.w.write_all(&((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()) {
                self.erro = Some(m);
                return false;
            }
        }
        true
    }
}
extern "C" fn recebe(quem: *mut c_void, d: *const f32, n: i32) -> i32 {
    // `quem` é o Grava de quem chamou `tom_corre`, e `d` vale `n` amostras durante a chamada
    let (g, d) = unsafe { (&mut *(quem as *mut Grava), std::slice::from_raw_parts(d, n as usize)) };
    g.poe(d.iter().copied()) as i32
}

/// Click mais lento ou mais rápido: muda a distância entre as batidas, não o som delas.
/// `None` = não achou as batidas, e nada foi gravado.
fn click(d: &[i16], canais: usize, veloc: f64, g: &mut Grava) -> Option<bool> {
    let on = crate::biblioteca::ataques(&d.chunks_exact(canais).map(|q| q[0] as f32 / 32768.0).collect::<Vec<_>>())?;
    let quadros = d.len() / canais;
    let ns = tamanho(quadros as i64, veloc) as usize;
    let mut foi = 0;
    for (i, &q) in on.iter().enumerate() {
        let a = q.saturating_sub(48); // um respiro antes, para não cortar o ataque
        let vai = tamanho(a as i64, veloc) as usize;
        let prox = on.get(i + 1).map_or(quadros, |x| x.saturating_sub(48));
        let lugar = on.get(i + 1).map_or(ns, |x| tamanho(x.saturating_sub(48) as i64, veloc) as usize);
        let n = (prox - a).min(lugar.saturating_sub(vai)).min(ns.saturating_sub(vai));
        let som = (0..n * canais).map(|k| d[a * canais + k] as f32 / 32768.0 * ((n - k / canais) as f32 / 96.0).min(1.0));
        if !g.poe(std::iter::repeat_n(0.0, (vai - foi) * canais).chain(som)) {
            return Some(false);
        }
        foi = vai + n;
    }
    Some(g.poe(std::iter::repeat_n(0.0, (ns - foi) * canais)))
}

/// Lê do disco e grava aos poucos: a faixa nunca fica inteira na memória.
pub fn converte(de: &Path, para: &Path, canais: usize, semitons: i32, veloc: f64, e_click: bool) -> Result<(), String> {
    let e = |x: std::io::Error| x.to_string();
    let a = std::fs::File::open(de).map_err(e)?;
    // o arquivo é nosso e ninguém escreve nele depois de importado
    let mapa = unsafe { memmap2::Mmap::map(&a) }.map_err(e)?;
    let quadros = mapa.len() / 2 / canais;
    let (antes, d, _) = unsafe { mapa[..quadros * canais * 2].align_to::<i16>() };
    let ns = tamanho(quadros as i64, veloc);
    if !antes.is_empty() || quadros.max(ns as usize) > i32::MAX as usize / 4 {
        return Err("não consegui converter esta faixa".into());
    }
    // só ganha o nome certo quando está inteira
    let t = para.with_extension("novo");
    let mut g = Grava { w: BufWriter::with_capacity(1 << 18, std::fs::File::create(&t).map_err(e)?), erro: None };
    // faixa muda não precisa de conta
    let foi = if d.iter().all(|x| *x == 0) {
        g.poe(std::iter::repeat_n(0.0, ns as usize * canais))
    } else {
        let c = if e_click && semitons == 0 { click(d, canais, veloc, &mut g) } else { None };
        c.unwrap_or_else(|| unsafe { tom_corre(d.as_ptr(), canais as i32, quadros as i32, ns as i32, semitons as f32, recebe, &mut g as *mut Grava as *mut c_void) } != 0)
    };
    let Grava { mut w, erro } = g;
    let r = match erro {
        Some(m) => Err(e(m)),
        None if !foi => Err("não consegui converter esta faixa".into()),
        None => w.flush().map_err(e),
    };
    drop(w);
    let r = r.and_then(|_| std::fs::rename(&t, para).map_err(e));
    if r.is_err() {
        let _ = std::fs::remove_file(&t);
    }
    r
}

#[cfg(test)]
mod teste {
    use super::*;
    extern "C" {
        fn tom_muda(entra: *const *const f32, sai: *const *mut f32, canais: i32, quadros: i32, quadros_sai: i32, semitons: f32) -> i32;
    }
    /// A faixa inteira de uma vez, direto pela biblioteca.
    fn muda(d: &[Vec<f32>], semitons: f32, veloc: f64) -> Option<Vec<Vec<f32>>> {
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
    fn pasta(n: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("multitrack-tom-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }
    fn grava(p: &Path, d: &[Vec<f32>]) {
        let b: Vec<u8> = (0..d[0].len()).flat_map(|i| d.iter().map(move |c| c[i])).flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()).collect();
        std::fs::write(p, b).unwrap();
    }
    fn le(p: &Path, ch: usize) -> Vec<Vec<f32>> {
        let b = std::fs::read(p).unwrap();
        (0..ch).map(|c| b.chunks_exact(ch * 2).map(|q| i16::from_le_bytes([q[c * 2], q[c * 2 + 1]]) as f32 / 32768.0).collect()).collect()
    }
    /// Aos poucos tem que dar o mesmo arquivo que com tudo na memória, do começo ao fim.
    #[test]
    fn aos_poucos_igual_ao_inteiro() {
        let p = pasta("igual");
        let (de, para, certo) = (p.join("01.pcm"), p.join("01.tom.pcm"), p.join("certo"));
        for (ch, n) in [(1usize, 70_001usize), (2, 96_000)] {
            let d: Vec<Vec<f32>> = (0..ch).map(|c| (0..n).map(|i| (i as f32 * 0.03 * (c + 1) as f32).sin() * 0.6 + ((i * i) as f32 * 0.00013).sin() * 0.45).collect()).collect();
            grava(&de, &d);
            let d = le(&de, ch);
            for (semi, v) in [(-6, 1.0), (1, 1.0), (6, 1.0), (0, 0.6), (0, 1.5), (3, 0.93)] {
                converte(&de, &para, ch, semi, v, false).unwrap();
                grava(&certo, &muda(&d, semi as f32, v).unwrap());
                assert!(std::fs::read(&para).unwrap() == std::fs::read(&certo).unwrap(), "{ch} canais, tom {semi}, velocidade {v}");
            }
        }
        std::fs::remove_dir_all(p).unwrap();
    }
    #[test]
    fn erro_nao_deixa_resto() {
        let p = pasta("erro");
        let (de, para) = (p.join("01.pcm"), p.join("01.tom.pcm"));
        std::fs::write(&de, [1u8; 400]).unwrap(); // curta demais para converter
        assert!(converte(&de, &para, 1, 2, 1.0, false).is_err());
        assert_eq!(std::fs::read_dir(&p).unwrap().count(), 1);
        // faixa muda e faixa vazia passam direto
        std::fs::write(&de, [0u8; 400]).unwrap();
        converte(&de, &para, 2, 2, 0.8, false).unwrap();
        assert!(std::fs::read(&para).unwrap() == vec![0u8; 500]);
        std::fs::write(&de, []).unwrap();
        converte(&de, &para, 1, 2, 1.0, false).unwrap();
        assert!(std::fs::read(&para).unwrap().is_empty());
        std::fs::remove_dir_all(p).unwrap();
    }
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
        let p = pasta("click");
        let (de, para) = (p.join("01.pcm"), p.join("01.tom.pcm"));
        for v in [0.8, 0.95, 1.1, 1.25] {
            let o = &muda(&[s.clone()], 0.0, v).unwrap()[0];
            assert_eq!(o.len(), (N as f64 / v).round() as usize);
            let voltas = o[96000..144000].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f64;
            assert!((voltas - 440.0).abs() < 4.0, "{v}: {voltas}");
            grava(&de, &[c.clone()]);
            converte(&de, &para, 1, 0, v, true).unwrap();
            let k = &le(&para, 1)[0];
            let on = crate::biblioteca::ataques(k).unwrap();
            assert_eq!(on.len(), 16);
            for w in on.windows(2) {
                assert!(((w[1] - w[0]) as f64 - 24000.0 / v).abs() < 2.0);
            }
            assert!((k[on[3]..on[3] + 900].iter().map(|x| x * x).sum::<f32>() - k[on[9]..on[9] + 900].iter().map(|x| x * x).sum::<f32>()).abs() < 0.5);
        }
        std::fs::remove_dir_all(p).unwrap();
    }
}
