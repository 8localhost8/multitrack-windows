//! Tap tempo: a pessoa bate junto com a música, e o programa cruza as batidas dela com o que já sabe:
//! os ataques da bateria, a grade que a música tem, as partes marcadas e o compasso de antes.
//! Tudo em amostras da música aberta, na velocidade em que ela toca.
use crate::biblioteca::{Ficha, R};
use crate::motor::SR;

#[derive(Debug, PartialEq)]
pub struct Achado {
    pub bpm: f64,
    pub tempos: i64,
    /// onde cai o primeiro tempo 1
    pub inicio: f64,
    /// quem confirmou: "som", "grade" (o andamento que a música já tinha) ou "batidas" (só a pessoa)
    pub certeza: &'static str,
}

/// quem bate costuma ouvir o som um pouco depois de ele sair do programa
const ATRASO: f64 = 0.015 * SR;

/// Quanto dura o tempo que a pessoa bateu. Aguenta batida perdida, batida dupla e salto na música.
fn periodo(t: &[f64]) -> R<f64> {
    const POUCAS: &str = "Bata pelo menos 6 vezes seguidas, junto com a música";
    let vale = |d: f64| d > 0.0 && d < 3.0 * SR;
    let mut iv: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).filter(|d| vale(*d)).collect();
    if iv.len() < 5 {
        return Err(POUCAS.into());
    }
    iv.sort_by(f64::total_cmp);
    let med = iv[iv.len() / 2];
    const TORTAS: &str = "As batidas ficaram irregulares. Tente de novo, no mesmo passo do começo ao fim";
    let fora = iv.iter().filter(|d| { let n = **d / med; n < 0.5 || (n - n.round()).abs() > 0.3 }).count();
    if fora * 3 > iv.len() {
        return Err(TORTAS.into());
    }
    // cada trecho sem salto tem a sua reta; a inclinação é uma só
    let mut trechos: Vec<Vec<(f64, f64)>> = vec![vec![(0.0, t[0])]];
    for &q in &t[1..] {
        let l = trechos.last_mut().unwrap();
        let (k, a) = *l.last().unwrap();
        let n = ((q - a) / med).round();
        if !vale(q - a) {
            trechos.push(vec![(0.0, q)]);
        } else if n >= 1.0 {
            l.push((k + n, q));
        }
    }
    let (mut xy, mut xx, mut d) = (0.0, 0.0, vec![]);
    for l in trechos.iter().filter(|l| l.len() > 1) {
        let n = l.len() as f64;
        let (mk, mq) = l.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0 / n, s.1 + p.1 / n));
        for (k, q) in l {
            xy += (k - mk) * (q - mq);
            xx += (k - mk).powi(2);
            d.push((k - mk, q - mq));
        }
    }
    if d.len() < 6 {
        return Err(POUCAS.into());
    }
    let p = xy / xx;
    let erro = (d.iter().map(|(k, q)| (q - p * k).powi(2)).sum::<f64>() / d.len() as f64).sqrt();
    if erro > p * 0.16 {
        return Err(TORTAS.into());
    }
    Ok(p)
}

/// A distância com sinal de `a` até `b`, numa roda de tamanho `p`.
fn volta(a: f64, b: f64, p: f64) -> f64 {
    (b - a + p / 2.0).rem_euclid(p) - p / 2.0
}

/// `som`: ataques da música, (amostra, força). `partes`: onde cada parte começa.
pub fn cruza(t: &[f64], som: &[(f64, f64)], f: &Ficha, partes: &[i64]) -> R<Achado> {
    let batido = SR * 60.0 / periodo(t)?;
    if !(20.0..=400.0).contains(&batido) {
        return Err("Esse tempo ficou fora do que o app aceita, de 20 a 400 BPM".into());
    }
    // os ataques mais fortes bastam, e a conta fica leve em computador fraco
    let mut som = som.to_vec();
    som.sort_by(|a, b| b.1.total_cmp(&a.1));
    som.truncate(6000);
    let soma: f64 = som.iter().map(|p| p.1).sum();
    let roda = |bpm: f64| {
        let w = -std::f64::consts::TAU * bpm / (SR * 60.0);
        let (re, im) = som.iter().fold((0.0, 0.0), |a, p| (a.0 + p.1 * (w * p.0).cos(), a.1 + p.1 * (w * p.0).sin()));
        (re.hypot(im) / soma.max(1e-9), im.atan2(re))
    };
    let forca = |b: f64| roda(b).0;
    // o tempo certo aparece na batida ou na divisão dela, em duas ou em três
    let nota = |b: f64| forca(b) + forca(b * 2.0) + 0.7 * forca(b * 3.0);

    // 1. o que o som diz perto do que a pessoa bateu
    let tem_som = som.len() >= 32;
    let mut pelo_som = None;
    if tem_som {
        let fim = som.iter().map(|p| p.0).fold(0.0, f64::max);
        let passo = 0.1 / (fim / (SR * 60.0)).max(0.25);
        let n = (batido * 0.06 / passo).ceil() as i64;
        let v: Vec<(f64, f64)> = (-n..=n).map(|k| batido + k as f64 * passo).map(|b| (nota(b), b)).collect();
        let media = v.iter().map(|x| x.0).sum::<f64>() / v.len() as f64;
        // entre dois picos parecidos, vale o mais perto da mão
        let perto = |x: &(f64, f64)| x.0 * (1.0 - 2.0 * (x.1 / batido - 1.0).abs());
        let (_, b0) = *v.iter().max_by(|a, b| perto(a).total_cmp(&perto(b))).unwrap();
        let (m, b) = (-20..=20).map(|k| b0 + k as f64 * passo / 20.0).map(|b| (nota(b), b)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        // música gravada com click é inteira
        let b = if (b - b.round()).abs() < 0.08 && nota(b.round()) > m * 0.9 { b.round() } else { (b * 100.0).round() / 100.0 };
        if m > media * 2.5 && m > 0.25 {
            pelo_som = Some((nota(b), b));
        }
    }
    // 2. o que a grade da música diz: a batida dela, ou tantas delas juntas
    let pela_grade = (f.bpm > 0.0)
        .then(|| [1.0, 2.0, 3.0, 4.0, 6.0, 0.5, 1.0 / 3.0].into_iter().map(|n| (f.bpm / n, n)).min_by(|a, b| (a.0 / batido).ln().abs().total_cmp(&(b.0 / batido).ln().abs())))
        .flatten()
        .filter(|(b, _)| (b / batido - 1.0).abs() < 0.04 && (20.0..=400.0).contains(b));
    let (bpm, grade, certeza) = match (pela_grade, pelo_som) {
        (Some((b, n)), Some((m, _))) if nota(b) >= m * 0.6 => (b, Some(n), "som"),
        (_, Some((_, b))) => (b, None, "som"),
        (Some((b, n)), None) => (b, Some(n), "grade"),
        (None, None) => (batido.round(), None, "batidas"),
    };
    let p = SR * 60.0 / bpm;

    // 3. onde o tempo cai: dos lugares possíveis, o que junta a mão da pessoa e os ataques fortes
    let w = std::f64::consts::TAU / p;
    // com batidas de sobra, só as 32 últimas: a mão já pegou o passo
    let mao = &t[t.len().saturating_sub(32)..];
    let (re, im) = mao.iter().fold((0.0, 0.0), |a, q| (a.0 + (w * q).cos(), a.1 + (w * q).sin()));
    let mao = im.atan2(re) / w - ATRASO;
    let peso = |fase: f64, p: f64| som.iter().filter(|x| volta(fase, x.0, p).abs() < 1440.0).map(|x| x.1).sum::<f64>();
    let lugares: Vec<f64> = match (grade, certeza) {
        (Some(n), _) => (0..(n.round() as i64).max(1)).map(|j| f.comeco() + j as f64 * f.batida()).collect(),
        (None, "som") => {
            let (_, ang, s) = [2.0, 3.0].map(|s| { let r = roda(bpm * s); (r.0, r.1, s) }).into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let x = (-ang / std::f64::consts::TAU).rem_euclid(1.0) * p / s;
            // quem exporta as faixas do estúdio começa no compasso 1
            let x = if volta(0.0, x, p / s).abs() < 0.03 * SR { 0.0 } else { x };
            (0..s as i64).map(|j| x + j as f64 * p / s).collect()
        }
        _ => vec![mao],
    };
    let mx = lugares.iter().map(|x| peso(*x, p)).fold(1e-9, f64::max);
    let junto = |x: f64| (-(volta(x, mao, p) / (0.07 * SR)).powi(2) / 2.0).exp() + 0.5 * peso(x, p) / mx;
    let fase = lugares.into_iter().max_by(|a, b| junto(*a).total_cmp(&junto(*b))).unwrap().rem_euclid(p);

    // 4. quantos tempos no compasso e qual deles é o 1
    let conta = |q: f64| ((q - fase) / p).round();
    let no_tempo = |q: f64| volta(fase, q, p).abs() < p * 0.15;
    let marcas: Vec<Option<i64>> = partes.iter().filter(|q| **q > 4800).map(|q| no_tempo(*q as f64).then(|| conta(*q as f64) as i64)).collect();
    let primeira = conta(t[0] - ATRASO) as i64;
    let (comp, comeco) = (f.batida() * f.tempos as f64, f.comeco());
    let mut melhor = (f64::MIN, 4i64, 0i64);
    // 4 tempos é de longe o mais comum; 2 por compasso quase sempre é um 4 contado pela metade
    for (k, comum, vale) in [(4i64, 0.25, 1.0), (3, 0.1, 1.0), (2, 0.0, 0.5)] {
        let todos = (0..k).map(|j| peso(fase + j as f64 * p, p * k as f64)).sum::<f64>() / k as f64;
        for j in 0..k {
            let um = fase + j as f64 * p;
            let mut s = comum;
            if !marcas.is_empty() {
                let cabe = marcas.iter().flatten().filter(|n| (**n - j).rem_euclid(k) == 0).count() as f64 / marcas.len() as f64;
                let acaso = 1.0 / k as f64;
                s += vale * (marcas.len() as f64 / 4.0).min(1.0) * (cabe - acaso) / (1.0 - acaso);
            }
            // o compasso de antes cabe no novo, ou o novo no de antes, e os dois começam juntos
            let novo = p * k as f64;
            let vezes = (comp / novo).max(novo / comp.max(1.0));
            if comp > 0.0 && (vezes - vezes.round()).abs() < 0.005 * vezes && volta(um, comeco, comp.min(novo)).abs() < p * 0.1 {
                s += if k == 2 { 0.2 } else if vezes.round() == 1.0 { 0.8 } else { 0.4 };
            }
            if (primeira - j).rem_euclid(k) == 0 {
                s += 0.25;
            }
            if todos > 0.0 {
                s += 0.25 * (peso(um, p * k as f64) / todos - 1.0).clamp(0.0, 1.0);
            }
            if s > melhor.0 + 1e-9 {
                melhor = (s, k, j);
            }
        }
    }
    let (_, tempos, j) = melhor;
    let inicio = (fase + j as f64 * p).rem_euclid(p * tempos as f64);
    Ok(Achado { bpm, tempos, inicio: if p * tempos as f64 - inicio < 1.0 { 0.0 } else { inicio }, certeza })
}

#[cfg(test)]
mod teste {
    use super::*;

    fn ficha(bpm: f64, tempos: i64, den: i64) -> Ficha {
        serde_json::from_value(serde_json::json!({"nome": "x", "tom": "G", "bpm": bpm, "tempos": tempos, "den": den, "inicio": 0.0, "duracao": 200 * 48000, "faixas": [], "partes": [], "picos": []})).unwrap()
    }
    /// Mão de gente: erra até 30 ms para cada lado e vem uns 20 ms atrasada.
    fn bate(bpm: f64, de: f64, n: usize, semente: u64) -> Vec<f64> {
        let mut s = semente * 7919 + 17;
        (0..n).map(|k| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let erro = ((s >> 33) % 2881) as f64 - 1440.0;
            de + k as f64 * SR * 60.0 / bpm + erro + 960.0
        }).collect()
    }
    /// Bateria em colcheias de três em três: forte no tempo, fraca no meio.
    fn ternaria(bpm: f64, de: f64) -> Vec<(f64, f64)> {
        let c = SR * 20.0 / bpm;
        (0..900).map(|k| (de + k as f64 * c, if k % 12 == 0 { 2.0 } else if k % 3 == 0 { 1.4 } else { 0.6 })).collect()
    }

    #[test]
    fn doze_por_oito_vira_quatro_por_quatro() {
        let f = ficha(348.0, 12, 8);
        let colcheia = f.batida();
        let partes: Vec<i64> = (0..10).map(|k| ((24 + 96 * k) as f64 * colcheia) as i64).collect();
        for s in 0..40 {
            // começando em qualquer tempo, sem ser no 1
            let de = (30 + s as i64 % 4 * 3) as f64 * colcheia;
            let r = cruza(&bate(116.0, de, 8, s), &ternaria(116.0, 0.0), &f, &partes).unwrap();
            assert_eq!(r, Achado { bpm: 116.0, tempos: 4, inicio: 0.0, certeza: "som" }, "{s}");
            // no passo que a pessoa quiser
            assert_eq!(cruza(&bate(174.0, 24.0 * colcheia, 12, s), &ternaria(116.0, 0.0), &f, &partes).unwrap().bpm, 174.0, "{s}");
            assert_eq!(cruza(&bate(87.0, 24.0 * colcheia, 8, s), &ternaria(116.0, 0.0), &f, &partes).unwrap().bpm, 87.0, "{s}");
        }
    }

    #[test]
    fn metade_e_dobro_comecam_com_o_compasso() {
        let f = ficha(120.0, 4, 4);
        for s in 0..40 {
            // a pessoa começa fora do tempo 1, no tempo 3 da música
            let r = cruza(&bate(60.0, 48000.0, 8, s), &[], &f, &[]).unwrap();
            assert!(r.bpm == 60.0 && r.tempos == 4 && r.inicio % 96000.0 == 0.0, "{s} {r:?}");
            let r = cruza(&bate(240.0, 12000.0, 16, s), &[], &f, &[]).unwrap();
            assert_eq!((r.bpm, r.tempos, r.inicio), (240.0, 4, 0.0), "{s}");
        }
    }

    #[test]
    fn andamento_errado_e_corrigido_pelo_som() {
        // o app achava 97,5; a música está em 130 e começa fora do zero
        let (f, de) = (ficha(97.5, 4, 4), 9000.0);
        let c = SR * 30.0 / 130.0;
        let som: Vec<(f64, f64)> = (0..500).map(|k| (de + k as f64 * c, [2.0, 0.7, 1.3, 0.7, 1.3, 0.7, 1.3, 0.7][k % 8])).collect();
        for s in 0..40 {
            let r = cruza(&bate(130.0, de + 16.0 * c, 8, s), &som, &f, &[]).unwrap();
            assert!(r.bpm == 130.0 && r.tempos == 4 && r.certeza == "som" && (r.inicio - de).abs() < 300.0, "{s} {r:?}");
        }
    }

    #[test]
    fn sem_bateria_vale_a_grade_e_sem_nada_vale_a_mao() {
        for s in 0..40 {
            let t = bate(72.0, 48000.0, 10, s);
            let r = cruza(&t, &[], &ficha(72.0, 4, 4), &[]).unwrap();
            assert_eq!((r.bpm, r.tempos, r.inicio, r.certeza), (72.0, 4, 0.0, "grade"), "{s}");
            let r = cruza(&t, &[], &ficha(0.0, 4, 4), &[]).unwrap();
            assert!((r.bpm - 72.0).abs() <= 2.0 && r.tempos == 4 && r.certeza == "batidas", "{s} {r:?}");
            // a primeira batida é o tempo 1
            assert!(volta(r.inicio, t[0], SR * 240.0 / r.bpm).abs() < 4800.0, "{s} {r:?}");
        }
    }

    #[test]
    fn batida_perdida_dupla_e_salto_na_musica() {
        let mut t = bate(100.0, 0.0, 16, 3);
        t.remove(5);
        t.insert(9, t[8] + 2000.0);
        // a música voltou no meio: as posições andam para trás
        for q in &mut t[10..] {
            *q -= 7.0 * SR;
        }
        assert!((SR * 60.0 / periodo(&t).unwrap() - 100.0).abs() < 2.0);
        assert!(periodo(&t[..4]).is_err());
        let torto: Vec<f64> = [0.0, 0.5, 0.9, 1.9, 2.2, 3.1, 3.3, 4.4, 4.7].iter().map(|x| x * SR).collect();
        assert!(periodo(&torto).is_err());
    }
}
