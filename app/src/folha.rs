//! Lê o PDF das cifras com cada acorde em cima da sílaba certa.
//! O acorde vale pelo lugar onde está desenhado na folha: conta em qual letra de baixo ele cai.
use pdf_extract::{output_doc, Document, MediaBox, Object, OutputDev, OutputError, Transform};
use std::collections::BTreeMap;
use std::path::Path;

type R<T> = Result<T, String>;

pub struct Letra {
    pub x: f64,
    pub fim: f64,
    pub y: f64,
    pub tam: f64,
    pub s: String,
}
#[derive(Default)]
struct Folhas {
    v: Vec<Vec<Letra>>,
    topo: f64,
    total: usize,
}
impl OutputDev for Folhas {
    fn begin_page(&mut self, _: u32, m: &MediaBox, _: Option<(f64, f64, f64, f64)>) -> Result<(), OutputError> {
        self.topo = m.ury;
        self.v.push(vec![]);
        Ok(())
    }
    fn end_page(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn output_character(&mut self, t: &Transform, largura: f64, _: f64, fonte: f64, c: &str) -> Result<(), OutputError> {
        let (kx, ky) = (t.m11.hypot(t.m12), t.m21.hypot(t.m22));
        // texto deitado é enfeite; espaço se descobre pela distância
        if t.m12.abs() > 0.01 * kx || c.trim().is_empty() || self.total > 4_000_000 {
            return Ok(());
        }
        let l = Letra { x: t.m31, fim: t.m31 + largura * fonte * kx, y: self.topo - t.m32, tam: fonte * ky, s: c.trim().into() };
        if [l.x, l.fim, l.y, l.tam].iter().all(|v| v.is_finite()) && l.tam > 0.0 {
            self.total += 1;
            self.v.last_mut().unwrap().push(l);
        }
        Ok(())
    }
    fn begin_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}

/// A biblioteca lê errado a largura das letras na forma "do código 3 ao 9, 500". Troca pela forma em lista.
fn larguras(f: &mut pdf_extract::Dictionary, soltos: &BTreeMap<pdf_extract::ObjectId, Object>) {
    let ve = |o: &Object| match o {
        Object::Reference(r) => soltos.get(r).cloned().unwrap_or(Object::Null),
        o => o.clone(),
    };
    let Ok(Object::Array(w)) = f.get(b"W").map(ve) else { return };
    let (mut n, mut i) = (vec![], 0);
    while i + 1 < w.len() {
        let c = ve(&w[i]);
        if let l @ Object::Array(_) = ve(&w[i + 1]) {
            n.extend([c, l]);
            i += 2;
            continue;
        }
        let (Ok(de), Ok(ate), Some(l)) = (c.as_i64(), ve(&w[i + 1]).as_i64(), w.get(i + 2)) else { break };
        if de >= 0 && (de..de + 65536).contains(&ate) && n.len() < 4096 {
            n.extend([Object::Integer(de), Object::Array(vec![ve(l); (ate - de + 1) as usize])]);
        }
        i += 3;
    }
    f.set("W", Object::Array(n));
}

struct Palavra {
    x: f64,
    fim: f64,
    /// cada letra e onde ela começa
    letras: Vec<(f64, char)>,
}
fn palavras(l: &[Letra]) -> Vec<Palavra> {
    let mut v: Vec<Palavra> = vec![];
    for g in l {
        let n = g.s.chars().count() as f64;
        let letras = g.s.chars().enumerate().map(|(i, c)| (g.x + (g.fim - g.x) * i as f64 / n, c));
        match v.last_mut() {
            Some(p) if g.x - p.fim < g.tam * 0.1 => {
                p.letras.extend(letras);
                p.fim = p.fim.max(g.fim);
            }
            _ => v.push(Palavra { x: g.x, fim: g.fim, letras: letras.collect() }),
        }
    }
    v
}

fn folha(g: Vec<Letra>) -> String {
    folha_com(g, &|_| None)
}
/// `sabe`: se a linha nessa altura é de acordes, quando quem chama já sabe.
pub fn folha_com(mut g: Vec<Letra>, sabe: &dyn Fn(f64) -> Option<bool>) -> String {
    g.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut ls: Vec<Vec<Letra>> = vec![];
    for x in g {
        match ls.last_mut() {
            Some(l) if (x.y - l[0].y).abs() < x.tam.max(l[0].tam) * 0.35 => l.push(x),
            _ => ls.push(vec![x]),
        }
    }
    for l in &mut ls {
        l.sort_by(|a, b| a.x.total_cmp(&b.x));
        // negrito feito desenhando a mesma letra duas vezes
        l.dedup_by(|b, a| a.s == b.s && (a.x - b.x).abs() < a.tam * 0.1);
    }
    let todas = || ls.iter().flatten();
    let esq = todas().map(|l| l.x).fold(f64::MAX, f64::min);
    let passo = (todas().map(|l| l.fim - l.x).sum::<f64>() / todas().count().max(1) as f64).max(0.5);
    let coluna = |d: f64| (d / passo).round().clamp(0.0, 300.0) as usize;
    let mut vaos: Vec<f64> = ls.windows(2).map(|w| w[1][0].y - w[0][0].y).collect();
    vaos.sort_by(f64::total_cmp);
    let vao = vaos.get(vaos.len().saturating_sub(1) / 2).copied().unwrap_or(0.0);
    let mut sai = vec![String::new(); ls.len()];
    // a linha de letra logo abaixo: altura, e de cada letra o começo, o fim e a coluna
    let mut baixo: Option<(f64, Vec<(f64, f64, usize)>)> = None;
    // de baixo para cima: o acorde depende da linha que vem depois dele
    for i in (0..ls.len()).rev() {
        let (ps, y, tam) = (palavras(&ls[i]), ls[i][0].y, ls[i][0].tam);
        let junta = ps.iter().map(|p| p.letras.iter().map(|x| x.1).collect::<String>()).collect::<Vec<_>>().join(" ");
        let de_acordes = sabe(y).unwrap_or_else(|| crate::cifra::e_de_acordes(&junta));
        let (mut s, mut n, mut onde) = (String::new(), 0, vec![]);
        for (k, p) in ps.iter().enumerate() {
            let quer = match &baixo {
                Some((by, v)) if de_acordes && by - y < tam * 3.0 && !v.is_empty() => {
                    let u = v.last().unwrap();
                    let c = &v[0];
                    if p.x < c.0 - tam * 0.5 {
                        // introdução, antes de a letra começar
                        ((p.x - esq) / (c.0 - esq) * c.2 as f64) as usize
                    } else if p.x >= u.1 { u.2 + 1 + coluna(p.x - u.1) } else { v.iter().min_by(|a, b| (a.0 - p.x).abs().total_cmp(&(b.0 - p.x).abs())).unwrap().2 }
                }
                _ if de_acordes || k == 0 => coluna(p.x - esq),
                // entre palavras é um espaço só, a não ser que haja um buraco de verdade
                _ => n + Some(coluna(p.x - ps[k - 1].fim)).filter(|c| *c > 3).unwrap_or(1),
            };
            let quer = if k == 0 { quer } else { quer.max(n + 1) };
            s.extend(std::iter::repeat_n(' ', quer.saturating_sub(n)));
            n = n.max(quer);
            for (j, (x, c)) in p.letras.iter().enumerate() {
                onde.push((*x, p.letras.get(j + 1).map_or(p.fim, |l| l.0), n));
                s.push(*c);
                n += 1;
            }
        }
        if i > 0 && y - ls[i - 1][0].y > vao * 1.5 {
            s.insert(0, '\n'); // estrofe nova
        }
        sai[i] = s;
        baixo = (!de_acordes).then_some((y, onde));
    }
    sai.join("\n")
}

/// O texto de todas as páginas, separadas como o `pdftotext` separa.
pub fn le(pdf: &Path) -> R<String> {
    let ruim = |_| "Não consegui ler esse PDF. Ele pode estar com defeito ou com senha.".to_string();
    // a biblioteca entra em pânico com alguns PDF tortos
    std::panic::catch_unwind(|| {
        let mut d = Document::load(pdf).map_err(|_| ())?;
        if d.is_encrypted() {
            return Err(());
        }
        let soltos = d.objects.clone();
        for o in d.objects.values_mut() {
            let Object::Dictionary(f) = o else { continue };
            larguras(f, &soltos);
            for x in f.get_mut(b"DescendantFonts").ok().and_then(|v| v.as_array_mut().ok()).into_iter().flatten() {
                if let Object::Dictionary(x) = x {
                    larguras(x, &soltos);
                }
            }
        }
        drop(soltos);
        let mut f = Folhas::default();
        output_doc(&d, &mut f).map_err(|_| ())?;
        Ok(f.v.into_iter().map(|g| folha(g) + "\n\u{c}").collect())
    }).unwrap_or(Err(())).map_err(ruim)
}

/// `multitrack --le-pdf entra.pdf sai.txt`: em outro processo, um PDF ruim não leva o programa junto.
pub fn se_pediram() {
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() == 4 && a[1] == "--le-pdf" {
        std::panic::set_hook(Box::new(|_| {})); // nada do PDF pode ir para o registro
        let ok = le(Path::new(&a[2])).is_ok_and(|t| std::fs::write(&a[3], t).is_ok());
        std::process::exit(!ok as i32);
    }
}

#[cfg(test)]
mod teste {
    use super::*;

    /// Uma linha a partir de `x`, com letra fina e letra larga, como numa folha de verdade.
    fn linha(v: &mut Vec<Letra>, x: f64, y: f64, t: &str) -> Vec<f64> {
        let mut x = x;
        t.chars().map(|c| {
            let l = match c { 'i' | 'l' | ' ' => 3.0, 'm' | 'M' => 12.0, _ => 7.0 };
            if c != ' ' {
                v.push(Letra { x, fim: x + l, y, tam: 12.0, s: c.into() });
            }
            x += l;
            x - l
        }).collect()
    }
    #[test]
    fn acorde_em_cima_da_silaba() {
        let mut v = vec![];
        let letra = "Milmil mimimim lili mama";
        let x = linha(&mut v, 20.0, 40.0, letra);
        // desenhados em cima de letras certas, e um depois do fim da linha
        for (i, a) in [(3, "G"), (8, "D/F#"), (15, "C"), (20, "Em")] {
            linha(&mut v, x[i] + 1.0, 25.0, a);
        }
        linha(&mut v, x[23] + 30.0, 25.0, "D");
        linha(&mut v, 20.0, 80.0, "G   C");
        let t = folha(v);
        let ls: Vec<&str> = t.split('\n').collect();
        assert_eq!((ls[1], ls[2], ls[3].split_whitespace().collect::<Vec<_>>()), (letra, "", vec!["G", "C"]), "{t}");
        let onde = |a: &str| ls[0].find(a).unwrap();
        assert_eq!((onde("G"), onde("D/F#"), onde("Em")), (3, 8, 20), "{t}");
        assert!(ls[0].trim_end().len() > letra.len() + 1 && onde("C") == 15, "{t}");
    }
    #[test]
    fn introducao_antes_da_letra() {
        let mut v = vec![];
        linha(&mut v, 20.0, 25.0, "E B A");
        let x = linha(&mut v, 110.0, 40.0, "Vem o rio");
        linha(&mut v, x[6], 25.0, "D");
        let t = folha(v);
        let ls: Vec<&str> = t.split('\n').collect();
        let vem = ls[1].find("Vem").unwrap();
        assert!(ls[0].starts_with("E ") && ls[0].find('A').unwrap() < vem && ls[0].find('D') == ls[1].find("rio"), "{t}");
    }
    #[test]
    fn larguras_em_faixa() {
        let n = |v: &[i64]| v.iter().map(|x| Object::Integer(*x)).collect::<Vec<_>>();
        let mut f = pdf_extract::Dictionary::new();
        let mut w = n(&[3, 5, 500]);
        w.extend([Object::Integer(9), Object::Array(n(&[250, 300]))]);
        f.set("W", Object::Array(w));
        larguras(&mut f, &BTreeMap::new());
        assert_eq!(f.get(b"W").unwrap(), &Object::Array(vec![Object::Integer(3), Object::Array(n(&[500, 500, 500])), Object::Integer(9), Object::Array(n(&[250, 300]))]));
    }
    #[test]
    fn pdf_ruim_e_so_um_erro() {
        let p = std::env::temp_dir().join(format!("multitrack-folha-{}.pdf", std::process::id()));
        let bom = crate::pasta::teste::pdf(&[&["1 - RIO (C)", "C   G", "Vem o rio"]]);
        std::fs::write(&p, &bom).unwrap();
        assert!(le(&p).unwrap().contains("Vem o rio"));
        for corte in [0, 9, bom.len() / 3, bom.len() / 2] {
            std::fs::write(&p, &bom[..corte]).unwrap();
            assert!(le(&p).map_or(true, |t| !t.contains("Vem o rio") || corte > 9));
        }
        let _ = std::fs::remove_file(p);
    }
}
