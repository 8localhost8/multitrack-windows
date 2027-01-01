use super::*;
use crate::biblioteca::{acha_click, acha_tempo, Biblioteca, Ficha, Guia, Parte};
use std::path::PathBuf;
use std::sync::OnceLock;

fn dir(s: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(s)
}

fn vozes() -> (Arc<Vec<Vec<f32>>>, Vec<String>) {
    static V: OnceLock<(Arc<Vec<Vec<f32>>>, Vec<String>)> = OnceLock::new();
    V.get_or_init(|| {
        let v = crate::vozes::carrega();
        (Arc::new(v.iter().map(|x| x.1.clone()).collect()), v.iter().map(|x| x.0.clone()).collect())
    })
    .clone()
}

type Pronta = Option<(Ficha, Arc<Vec<Faixa>>)>;
static PRONTA: std::sync::Mutex<Pronta> = std::sync::Mutex::new(None);
fn provisoria() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("multitrack-teste-{}", std::process::id()))
}
/// Roda quando os testes acabam: solta os arquivos e apaga a pasta, que tem mais de 200 MB.
extern "C" fn limpa() {
    drop(PRONTA.lock().map(|mut g| g.take()));
    let _ = std::fs::remove_dir_all(provisoria());
}
extern "C" {
    fn atexit(f: extern "C" fn()) -> i32;
}

/// Importa a música de teste uma vez, numa pasta temporária.
fn ficha() -> (Ficha, Arc<Vec<Faixa>>) {
    let mut g = PRONTA.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(|| {
        // com teste que falhou, o processo sai sem limpar: a próxima rodada limpa por ele
        for x in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
            let velha = x.metadata().ok().and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|t| t.as_secs() > 3600);
            if velha && x.file_name().to_string_lossy().starts_with("multitrack-teste-") {
                let _ = std::fs::remove_dir_all(x.path());
            }
        }
        unsafe { atexit(limpa) };
        let b = Biblioteca::nova(provisoria()).unwrap();
        let mut f = b.importa(&dir("../teste-rivais/musica-teste"), &|_| {}).unwrap().remove(0);
        // com o reconhecedor de voz instalado (MULTITRACK_FALA), a importação já acha partes sozinha
        f.partes.clear();
        for (n, c) in [("Intro", 1), ("Verso 1", 5), ("Refrão", 21), ("Verso 2", 29), ("Refrão", 45), ("Ponte", 53), ("Refrão", 69), ("Final", 85)] {
            f.partes.push(Parte { nome: n.into(), ini: (c - 1) * 96000 });
        }
        let a = b.abre(&f).unwrap();
        (f, a)
    })
    .clone()
}

struct Banco {
    m: Motor,
    tx: rtrb::Producer<Cmd>,
    _lx: rtrb::Consumer<Lixo>,
    som: Vec<f32>, // canal da esquerda no modo separado: click + guia
    direita: Vec<f32>,
}

fn banco() -> Banco {
    let (f, a) = ficha();
    banco_de(f, a)
}

fn justas(f: &Ficha) -> Arc<Vec<Vec<f32>>> {
    let (v, nomes) = vozes();
    Arc::new(crate::vozes::ajusta(&v, &crate::vozes::numeros(&nomes), f.batida(), f.tempos))
}

fn banco_de(f: Ficha, a: Arc<Vec<Faixa>>) -> Banco {
    let (v, nomes) = vozes();
    let (mut tx, rx) = rtrb::RingBuffer::new(64);
    let (lt, lx) = rtrb::RingBuffer::new(64);
    let num = crate::vozes::numeros(&nomes);
    let p = Arc::new(Painel::default());
    p.saida.store(1, Relaxed);
    let p2 = p.clone();
    let m = Motor::novo(p, v, num, rx, lt);
    let mut mus = f.monta(a, &nomes, justas(&f));
    // aqui a voz do app é que está em teste: fala em todas as partes e a guia da música não conta
    p2.fala.store(1, Relaxed);
    mus.tem_guia = false;
    tx.push(Cmd::Carrega(Arc::new(mus), false)).ok();
    let mut b = Banco { m, tx, _lx: lx, som: vec![], direita: vec![] };
    b.m.painel.calado[1].store(true, Relaxed); // guia sintetizada da música de teste
    b.anda(0.05);
    b
}

impl Banco {
    fn anda(&mut self, s: f64) {
        let mut falta = (s * SR) as usize;
        let mut buf = [0f32; 960];
        while falta > 0 {
            let n = falta.min(480);
            self.m.preenche(&mut buf[..n * 2], 2);
            for q in buf[..n * 2].chunks(2) {
                self.som.push(q[0]);
                self.direita.push(q[1]);
            }
            falta -= n;
        }
    }
    fn manda(&mut self, c: Cmd) {
        self.tx.push(c).ok().unwrap();
    }
    fn voz(&self, i: usize) -> String {
        vozes().1[i].clone()
    }
    fn falas(&self, t0: i64) -> Vec<(String, f64)> {
        self.m.diario.iter().map(|(v, t)| (self.voz(*v), ((t - t0) as f64 / 48.0).round() / 1000.0)).collect()
    }
}

fn ataques(d: &[f32], lim: f32) -> Vec<usize> {
    let (mut o, mut quieto) = (vec![], 100000);
    for (i, v) in d.iter().enumerate() {
        if v.abs() > lim {
            if quieto > 7000 {
                o.push(i)
            }
            quieto = 0
        } else {
            quieto += 1
        }
    }
    o
}

#[test]
fn importa_e_acha_andamento() {
    let (f, a) = ficha();
    assert_eq!((f.bpm, f.tempos, f.faixas.len()), (120.0, 4, 14));
    assert!(f.inicio.abs() < 100.0, "inicio {}", f.inicio);
    assert!(f.faixas[0].fones && f.faixas[1].fones && !f.faixas[1].mudo && f.faixas[1].guia == Some(true) && !f.faixas[2].fones);
    assert!(f.faixas.iter().all(|x| x.canais == 1));
    assert!((f.duracao - 180 * 48000).abs() < 480 * 100, "duracao {}", f.duracao);
    assert_eq!(a.len(), 14);
}

#[test]
fn saltos_sem_perder_o_tempo() {
    let mut b = banco();
    b.m.painel.fala.store(2, Relaxed); // só click na esquerda
    b.manda(Cmd::Toca);
    b.anda(1.3);
    for k in [5, 2, 7, 0, 3, 3, 6, 1, 4] {
        b.manda(Cmd::Pula(k, false));
        b.anda(4.7);
    }
    let on = ataques(&b.som, 0.02);
    let iv: Vec<i64> = on.windows(2).map(|w| w[1] as i64 - w[0] as i64).collect();
    assert!(iv.len() > 80, "{}", iv.len());
    assert!(iv.iter().all(|x| (x - 24000).abs() <= 48), "fora do tempo: {:?}", iv.iter().filter(|x| (**x - 24000).abs() > 48).collect::<Vec<_>>());
}

#[test]
fn guia_anuncia_um_compasso_antes() {
    let mut b = banco();
    b.manda(Cmd::Toca);
    b.anda(0.5);
    let t0 = b.m.seg_t;
    b.manda(Cmd::Pula(5, true));
    b.anda(8.0);
    assert_eq!(b.m.k, 5);
    // a troca cai na grade medida no click, que pode começar algumas amostras depois do zero
    let ini = ficha().0.inicio;
    println!("inicio medido: {ini} amostras");
    assert!(ini.abs() < 48.0 && ((b.m.seg_t - t0) as f64 - 8.0 * 48000.0 - ini).abs() <= 3.0, "{} {ini}", b.m.seg_t - t0);
    assert_eq!(b.falas(t0), vec![("ponte".into(), 6.0), ("tres".into(), 7.0), ("quatro".into(), 7.5)]);
}

#[test]
fn cancelar_salto_segue_a_musica() {
    let mut b = banco();
    b.manda(Cmd::Toca);
    b.anda(0.5);
    let t0 = b.m.seg_t;
    b.manda(Cmd::Pula(5, true));
    b.anda(6.2); // já anunciou
    b.manda(Cmd::Pula(5, true));
    b.anda(0.8);
    assert_eq!(b.m.k, 0);
    b.anda(3.0);
    assert_eq!((b.m.k, b.m.seg_t - t0), (1, 8 * 48000));
}

#[test]
fn salto_no_ultimo_compasso_ainda_vale() {
    let mut b = banco();
    b.manda(Cmd::Toca);
    b.anda(6.7); // o verso já foi anunciado para o segundo 8
    b.manda(Cmd::Pula(2, false));
    b.anda(1.6);
    assert_eq!(b.m.k, 2);
    assert_eq!(b.falas(b.m.seg_t).last().unwrap().1 < 0.0, true);
}

#[test]
fn repetir_contar_e_terminar() {
    let mut b = banco();
    b.m.painel.contar.store(1, Relaxed);
    b.m.painel.repetir.store(true, Relaxed);
    b.manda(Cmd::Toca);
    b.anda(0.01);
    let t0 = b.m.seg_t;
    let n: Vec<_> = b.falas(t0);
    assert_eq!(n, vec![("um".into(), -2.0), ("dois".into(), -1.5), ("tres".into(), -1.0), ("quatro".into(), -0.5)]);
    b.anda(11.0);
    assert_eq!((b.m.k, b.m.seg_t - t0), (0, 8 * 48000));
    b.m.painel.repetir.store(false, Relaxed);
    let fim = b.m.m.as_ref().unwrap().duracao();
    b.manda(Cmd::Vai(fim - 48000));
    b.anda(1.2);
    assert!(!b.m.tocando && b.m.posicao() == 0);
}

#[test]
fn separado_nao_vaza_click_para_a_igreja() {
    let mut b = banco();
    for c in 2..14 {
        b.m.painel.calado[c].store(true, Relaxed);
    }
    b.anda(0.2);
    b.direita.clear();
    b.manda(Cmd::Toca);
    b.anda(8.5);
    assert!(b.direita.iter().all(|v| *v == 0.0));
    assert!(b.som.iter().any(|v| v.abs() > 0.05));
}

#[test]
fn fade_some_e_pausa() {
    let mut b = banco();
    b.manda(Cmd::Toca);
    b.anda(2.0);
    b.manda(Cmd::Fade);
    b.anda(4.2);
    assert!(!b.m.tocando);
    let p = b.m.posicao();
    assert!((p - 6 * 48000).abs() < 9600, "{p}");
    b.som.clear();
    b.anda(0.5);
    assert!(b.som.iter().all(|v| *v == 0.0));
}

#[test]
fn sem_estalo_nas_emendas() {
    // com seno contínuo nas faixas, a emenda não pode criar degrau maior que o do próprio som
    let mut b = banco();
    b.m.painel.calado[0].store(true, Relaxed);
    b.m.painel.fala.store(2, Relaxed);
    for c in 2..14 {
        b.m.painel.calado[c].store(c != 10, Relaxed); // só o pad sustentado
    }
    b.manda(Cmd::Toca);
    b.anda(1.0);
    b.direita.clear();
    b.anda(0.8);
    let degrau = |d: &[f32]| d.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
    let normal = degrau(&b.direita);
    b.direita.clear();
    for k in [3, 6, 1] {
        b.manda(Cmd::Pula(k, false));
        b.anda(4.0);
    }
    assert!(degrau(&b.direita) < normal * 2.5, "{} x {}", degrau(&b.direita), normal);
}

#[test]
fn click_em_tres_com_silencio_antes() {
    let mut d = vec![0f32; 48000 * 40];
    let passo = 48000.0 * 60.0 / 87.5;
    for k in 0..50 {
        let i = (30000.0 + k as f64 * passo) as usize;
        let fr = if k % 3 == 2 { 1800.0 } else { 1000.0 };
        for j in 0..1500 {
            d[i + j] = (j as f32 * fr * 6.2832 / 48000.0).cos() * (-(j as f32) / 300.0).exp() * 0.7;
        }
    }
    let c = acha_click(&d).unwrap();
    assert!((c.bpm - 87.5).abs() < 0.01, "{c:?}");
    assert_eq!(c.tempos, 3);
    assert!((c.inicio - (30000.0 + 2.0 * passo)).abs() < 50.0, "{c:?}");
}

fn com_guias(g: &[(&str, i64)]) -> Banco {
    let (mut f, a) = ficha();
    f.guias = g.iter().map(|(v, c)| Guia { voz: v.to_string(), ini: (c - 1) * 96000 }).collect();
    banco_de(f, a)
}

#[test]
fn guia_no_compasso_fala_um_antes() {
    // guitarra entra no compasso 4: no 3 a voz diz "entra guitarra, três, quatro"
    let mut b = com_guias(&[("entra-guitarra", 4)]);
    b.manda(Cmd::Toca);
    b.anda(0.1);
    let t0 = b.m.seg_t;
    b.anda(8.0);
    let f = b.falas(t0);
    println!("{f:?}");
    assert_eq!(f[0].0, "entra-guitarra");
    assert!(f[0].1 <= 4.0 && f[0].1 > 3.7, "{f:?}");
    assert_eq!(&f[1..3], &[("tres".into(), 5.0), ("quatro".into(), 5.5)]);
    assert_eq!(f[3].0, "verso"); // a parte seguinte continua sendo avisada
}

#[test]
fn guia_junto_com_a_parte_fala_as_duas() {
    let mut b = com_guias(&[("entra-guitarra", 5), ("cresce", 3), ("entra-bateria", 1)]);
    b.m.painel.contar.store(2, Relaxed);
    b.manda(Cmd::Toca);
    b.anda(0.01);
    let t0 = b.m.seg_t;
    b.anda(12.5);
    let f = b.falas(t0);
    println!("{f:?}");
    let nomes: Vec<_> = f.iter().map(|x| x.0.as_str()).collect();
    assert_eq!(nomes, ["um", "dois", "tres", "quatro", "entra-bateria", "cresce", "tres", "quatro", "verso", "entra-guitarra"]);
    assert_eq!((f[0].1, f[1].1), (-4.0, -3.0));
    let fala = |i: usize| b.m.m.as_ref().unwrap().vozes[b.m.diario[i].0].len() as f64 / 48000.0;
    // nenhuma fala atravessa a seguinte nem a entrada
    assert!(f[8].1 + fala(8) <= f[9].1 && f[9].1 + fala(9) <= 8.0, "{f:?}");
}

#[test]
fn contagem_nao_embola() {
    for bpm in [90.0, 120.0, 160.0, 190.0] {
        let (mut f, a) = ficha();
        f.bpm = bpm;
        f.partes.clear();
        let mut b = banco_de(f, a);
        b.m.painel.contar.store(1, Relaxed);
        b.manda(Cmd::Toca);
        b.anda(0.01);
        let v = &b.m.m.as_ref().unwrap().vozes;
        for w in b.m.diario.windows(2) {
            assert!(w[0].1 + (v[w[0].0].len() as i64) < w[1].1, "embolou a {bpm}");
        }
        assert_eq!(b.m.diario.len(), 4);
    }
}

#[test]
fn click_do_app_no_tempo() {
    let mut b = banco();
    b.m.painel.calado[0].store(true, Relaxed); // sem o click que veio na música
    b.m.painel.fala.store(2, Relaxed);
    b.m.painel.click.store(true, Relaxed);
    b.m.painel.click_conta.store(true, Relaxed);
    b.m.painel.contar.store(1, Relaxed);
    b.m.painel.calado[GUIA].store(true, Relaxed);
    b.anda(0.2);
    b.som.clear();
    b.manda(Cmd::Toca);
    b.anda(3.3);
    for k in [5, 2, 7, 3] {
        b.manda(Cmd::Pula(k, false));
        b.anda(4.7);
    }
    let on = ataques(&b.som, 0.05);
    assert!(on.len() > 40, "{}", on.len());
    assert!(on[0] < 700, "contagem sem click: {}", on[0]);
    assert!(on.windows(2).all(|w| (w[1] as i64 - w[0] as i64 - 24000).abs() <= 12), "{on:?}");
}

/// Só o click do app, com a música em 4/4 a 120 (um tempo a cada 24000 amostras).
fn so_click(passo: f64, tempos: i64) -> Banco {
    let mut b = banco();
    b.m.painel.calado[0].store(true, Relaxed);
    b.m.painel.calado[GUIA].store(true, Relaxed);
    b.m.painel.fala.store(2, Relaxed);
    b.m.painel.click.store(true, Relaxed);
    b.m.painel.click_conta.store(true, Relaxed);
    b.m.painel.contar.store(1, Relaxed);
    let (mut f, a) = ficha();
    (f.click_passo, f.tempos) = (passo, tempos);
    let mut mus = f.monta(a, &vozes().1, justas(&f));
    mus.tem_guia = false; // para a contagem ser falada pelo app
    b.manda(Cmd::Carrega(Arc::new(mus), false));
    b.anda(0.2);
    b.som.clear();
    b.manda(Cmd::Toca);
    b
}
#[test]
fn click_mais_lento_ou_mais_rapido_sem_mexer_na_musica() {
    for (passo, cada) in [(0.5, 12000), (1.0, 24000), (2.0, 48000), (4.0, 96000)] {
        let mut b = so_click(passo, 4);
        b.anda(2.05);
        assert_eq!(b.m.k, 0);
        // salta no meio do caminho: o click continua preso ao compasso
        for k in [5, 2, 7, 3] {
            b.manda(Cmd::Pula(k, false));
            b.anda(8.0);
        }
        let on = ataques(&b.som, 0.05);
        assert!(on.len() as i64 >= 30 * 48000 / cada, "{passo}: {}", on.len());
        assert!(on.windows(2).all(|w| (w[1] as i64 - w[0] as i64 - cada).abs() <= 12), "{passo}: {on:?}");
        // a contagem termina no tempo 1 da música, e a música não mudou de velocidade
        let um = b.som.len() as i64 - (b.m.t - b.m.seg_t);
        assert!(on.iter().any(|x| (*x as i64 - um).abs() < 600), "{passo}: {um} {on:?}");
        assert_eq!(b.m.m.as_ref().unwrap().batida, 24000.0);
    }
}
#[test]
fn click_lento_conta_a_entrada_no_mesmo_passo() {
    // 12/8: seis, quatro ou três números por compasso, e a música entra logo depois do último
    for (passo, n) in [(2.0, 6), (3.0, 4), (4.0, 3)] {
        let mut b = so_click(passo, 12);
        b.anda(0.1);
        let cada = 24000 * passo as i64;
        assert!((b.m.seg_t - b.m.t + b.som.len() as i64 - n * cada).abs() < 600, "{passo}");
        assert_eq!(b.m.diario.len() as i64, n, "{passo}");
        b.anda(20.0);
        let on = ataques(&b.som, 0.05);
        assert!(on[0] < 700 && on.windows(2).all(|w| (w[1] as i64 - w[0] as i64 - cada).abs() <= 12), "{passo}: {on:?}");
    }
    // 4/4 na metade: os números de sempre, com um click a cada dois
    let mut b = so_click(2.0, 4);
    b.anda(0.1);
    assert_eq!(b.m.diario.len(), 4);
    // passo que não cabe no compasso vira o normal
    assert_eq!([(3.0, 4), (2.0, 3), (4.0, 6), (7.0, 7), (0.5, 5)].map(|(p, t)| crate::motor::passo_certo(p, t)), [1.0, 1.0, 1.0, 1.0, 0.5]);
}

#[test]
fn salto_no_fim_da_parte() {
    let mut b = banco();
    b.manda(Cmd::Toca);
    b.anda(0.5);
    let t0 = b.m.seg_t;
    b.manda(Cmd::Pula(5, true));
    b.anda(7.0);
    assert_eq!(b.m.k, 0);
    b.anda(1.0);
    assert_eq!(b.m.k, 5);
    assert!((b.m.seg_t - t0 - 8 * 48000).abs() < 4);
}

#[test]
fn andamento_pela_bateria() {
    let (f, a) = ficha();
    let ini = std::time::Instant::now();
    let c = acha_tempo(&a, &f, None).unwrap();
    println!("{c:?} em {:?}", ini.elapsed());
    assert_eq!(c.bpm, 120.0);
    assert!(c.inicio.abs() < 1.0);
}

/// Uma hora de culto com 28 faixas, o mais rápido que der. `cargo test --release -- --ignored`
#[test]
#[ignore]
fn uma_hora_sem_falha() {
    let (f, _) = ficha();
    let raiz = std::env::temp_dir().join(format!("multitrack-teste-{}", std::process::id()));
    let bib = Biblioteca::nova(raiz).unwrap();
    let mut dobro = f.clone();
    dobro.faixas.extend(f.faixas.clone());
    let a = bib.abre(&dobro).unwrap();
    let mut b = banco();
    let (_, nomes) = vozes();
    b.manda(Cmd::Carrega(Arc::new(dobro.monta(a, &nomes, justas(&dobro))), false));
    b.m.painel.repetir.store(true, Relaxed);
    b.manda(Cmd::Toca);
    let ini = std::time::Instant::now();
    let (mut pior, mut buf) = (0u128, [0f32; 960]);
    for i in 0..3600 * 100 {
        if i % 1300 == 0 {
            b.manda(Cmd::Pula((i / 1300) % 8, false));
        }
        let t = std::time::Instant::now();
        b.m.preenche(&mut buf, 2);
        pior = pior.max(t.elapsed().as_micros());
        assert!(buf.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        assert!(b.m.tocando);
    }
    println!("1 h com 28 faixas em {:.1} s; pior bloco de 10 ms: {} us", ini.elapsed().as_secs_f64(), pior);
}

/// Multitrack comprada de verdade: só roda onde a pasta existe.
#[test]
#[ignore]
fn multitrack_de_verdade() {
    let p = dir("../../Multitracks e guias/Multitracks/Melhor Lugar - Eb - 74 BPM");
    if !p.exists() {
        return;
    }
    let raiz = std::env::temp_dir().join(format!("multitrack-real-{}", std::process::id()));
    let b = Biblioteca::nova(raiz.clone()).unwrap();
    let t = std::time::Instant::now();
    let v = b.importa(&p, &|_| {}).unwrap();
    println!("importou em {:?}", t.elapsed());
    assert_eq!(v.len(), 1);
    let mut f = v[0].clone();
    assert_eq!((f.nome.as_str(), f.tom.as_str(), f.bpm, f.tempos, f.den), ("Melhor Lugar", "Eb", 148.0, 6, 8));
    for x in &f.partes {
        println!("{:>7.2} s  compasso {:.2}  {}", x.ini as f64 / SR, (x.ini as f64 - f.comeco()) / f.batida() / 6.0 + 1.0, x.nome);
    }
    assert_eq!(f.partes.len(), 19);
    // o andamento do projeto tem que bater com a faixa de click
    let i = f.faixas.iter().position(|x| x.nome.contains("Click")).unwrap();
    let a = b.abre(&f).unwrap();
    let click: Vec<f32> = (0..a[i].quadros.min(48000 * 320)).map(|q| a[i].ler(q).0).collect();
    let c = acha_click(&click).unwrap();
    println!("click: {c:?}");
    assert!((c.bpm - f.bpm).abs() < 0.05);
    let d = (c.inicio - f.comeco()).rem_euclid(f.batida());
    println!("fase: {:.1} ms", d.min(f.batida() - d) / 48.0);
    assert!(d.min(f.batida() - d) < 480.0);
    drop(a);
    f.semis = -2;
    let t = std::time::Instant::now();
    b.prepara_tom(&f, &|_| {}).unwrap();
    println!("tom em {:?}; ficam: {:?}", t.elapsed(), f.faixas.iter().filter(|x| x.fica()).map(|x| &x.nome).collect::<Vec<_>>());
    let a = b.abre(&f).unwrap();
    assert!(a.iter().zip(&f.faixas).all(|(x, y)| x.quadros == y.quadros));
    let _ = (std::mem::drop(a), std::fs::remove_dir_all(raiz));
}

/// Como fica para a pessoa: `guia` = a multitrack traz a própria voz guia.
fn banco_saltos(guia: bool) -> Banco {
    let mut b = banco();
    let (f, a) = ficha();
    let mut m = f.monta(a, &vozes().1, justas(&f));
    assert!(m.tem_guia, "a música de teste tem faixa guia");
    m.tem_guia = guia;
    b.m.painel.fala.store(0, Relaxed);
    b.m.painel.calado[1].store(!guia, Relaxed);
    b.manda(Cmd::Carrega(Arc::new(m), false));
    b
}

#[test]
fn voz_do_app_so_no_salto() {
    for guia in [true, false] {
        let mut b = banco_saltos(guia);
        b.manda(Cmd::Toca);
        b.anda(0.5);
        let t0 = b.m.seg_t;
        b.anda(9.0); // passa da Intro para o Verso 1 sozinha
        assert_eq!(b.m.k, 1);
        assert!(b.m.diario.is_empty(), "falou sem salto: {:?}", b.falas(t0));
        b.manda(Cmd::Pula(5, false));
        b.anda(4.0);
        assert_eq!(b.m.k, 5);
        let n: Vec<_> = b.falas(t0).into_iter().map(|x| x.0).collect();
        assert_eq!(n, ["ponte", "tres", "quatro"]);
        // repetir a parte também é salto
        b.m.diario.clear();
        b.m.painel.repetir.store(true, Relaxed);
        b.anda(33.0);
        assert_eq!((b.m.k, b.falas(t0)[0].0.as_str()), (5, "ponte"));
        // e dá para desligar
        b.m.painel.repetir.store(false, Relaxed);
        b.m.painel.fala.store(2, Relaxed);
        b.m.diario.clear();
        b.manda(Cmd::Pula(2, false));
        b.anda(4.5);
        assert!(b.m.k == 2 && b.m.diario.is_empty());
    }
}

#[test]
fn guia_do_app_fala_todas_as_partes() {
    // a multitrack traz guia, mas a pessoa ligou a do app nesta música
    let (mut f, a) = ficha();
    f.guia_app = true;
    let m = f.monta(a, &vozes().1, justas(&f));
    assert!(m.guia_app && !m.tem_guia);
    // nem "Só quando a música salta" nem "Nunca" calam a que foi escolhida
    for fala in [0, 2] {
        let mut b = banco();
        b.m.painel.fala.store(fala, Relaxed);
        b.m.painel.contar.store(1, Relaxed);
        let (mut f, a) = ficha();
        f.guia_app = true;
        b.manda(Cmd::Carrega(Arc::new(f.monta(a, &vozes().1, justas(&f))), false));
        b.manda(Cmd::Toca);
        b.anda(0.1);
        assert_eq!(b.m.diario.len(), 4, "a contagem é do app");
        let t0 = b.m.seg_t;
        b.m.diario.clear();
        b.anda(11.0);
        assert_eq!(b.m.k, 1);
        assert_eq!(b.falas(t0)[0].0, "verso");
    }
}

#[test]
fn contagem_nao_fala_por_cima_da_guia_da_faixa() {
    for (guia, falas) in [(true, 0), (false, 4)] {
        let mut b = banco_saltos(guia);
        b.m.painel.contar.store(1, Relaxed);
        b.manda(Cmd::Toca);
        b.anda(0.1);
        assert_eq!(b.m.diario.len(), falas);
    }
}

#[test]
fn guia_da_faixa_quieta_durante_o_aviso() {
    // só a guia da faixa soando: some do aviso até a troca e volta depois
    let mut b = banco_saltos(true);
    b.m.painel.calado[0].store(true, Relaxed);
    b.m.painel.calado[GUIA].store(true, Relaxed);
    b.manda(Cmd::Vai(6 * 96000 - 24000));
    b.anda(0.1);
    b.manda(Cmd::Toca);
    b.anda(0.2);
    b.manda(Cmd::Pula(5, false));
    b.anda(3.0);
    let (de, ate) = b.m.abafa;
    assert!(ate - de > 48000 && b.m.k == 5, "{de} {ate}");
    let base = b.m.t - b.som.len() as i64;
    let trecho = |a: i64, z: i64| b.som[(a - base) as usize..(z - base) as usize].iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(trecho(de + 1000, ate - 10) < 1e-6);
}

#[test]
fn musica_do_zero_recebe_e_perde_faixas() {
    let raiz = std::env::temp_dir().join(format!("multitrack-zero-{}", std::process::id()));
    let b = Biblioteca::nova(raiz.clone()).unwrap();
    assert!(b.cria(" ", "", 100.0, 4, 4, 8).is_err() && b.cria("x", "", 5.0, 4, 4, 8).is_err());
    let f = b.cria("Nova", "G", 120.0, 4, 4, 100).unwrap();
    assert_eq!(b.cria("Nova", "", 90.0, 3, 4, 8).unwrap().id, "Nova 2");
    assert_eq!((f.duracao, f.faixas.len()), (100 * 96000, 0));
    // vazia já toca: contagem e click do app
    let a = b.abre(&f).unwrap();
    let mut z = banco_de(f.clone(), a);
    z.m.painel.click.store(true, Relaxed);
    z.manda(Cmd::Toca);
    z.anda(2.0);
    assert!(z.m.tocando && ataques(&z.som, 0.05).len() >= 4);
    // entram duas faixas, e a música continua com o tamanho escolhido
    let mut arqs = crate::biblioteca::audios(&dir("../teste-rivais/musica-teste"));
    arqs.truncate(4);
    let mut f = b.ficha("Nova").unwrap();
    b.soma(&mut f, &arqs, &|_| {}).unwrap();
    b.prepara_tom(&f, &|_| {}).unwrap();
    b.salva(&f).unwrap();
    assert_eq!((f.faixas.len(), f.duracao), (4, 100 * 96000));
    assert_eq!(b.abre(&f).unwrap().len(), 4);
    assert!(f.picos.iter().any(|v| *v > 100));
    // mais lenta: o tamanho acompanha, não encolhe para o das faixas
    let mut g = f.clone();
    g.acelera(100.0).unwrap();
    assert!((g.duracao - 100 * 4 * 28800).abs() < 100); // a velocidade é arredondada
    // sai uma, e o arquivo dela some; a próxima não toma o lugar de ninguém
    let fora = f.faixas[1].arq.clone();
    b.tira(&mut f, &fora).unwrap();
    b.prepara_tom(&f, &|_| {}).unwrap();
    assert!(!raiz.join("musicas/Nova").join(&fora).exists());
    b.soma(&mut f, &arqs[..1], &|_| {}).unwrap();
    let mut n: Vec<_> = f.faixas.iter().map(|x| x.arq.clone()).collect();
    n.sort();
    n.dedup();
    assert_eq!(n.len(), 4);
    b.abre(&f).unwrap();
    let _ = std::fs::remove_dir_all(raiz);
}

#[test]
fn guia_antiga_deixa_de_vir_muda() {
    let raiz = std::env::temp_dir().join(format!("multitrack-antiga-{}", std::process::id()));
    let b = Biblioteca::nova(raiz.clone()).unwrap();
    let mut f = b.cria("Velha", "", 120.0, 4, 4, 8).unwrap();
    let mut x = ficha().0.faixas[0].clone();
    (x.nome, x.fones, x.mudo, x.guia) = ("Guia da faixa".into(), true, true, None);
    f.faixas.push(x);
    b.salva(&f).unwrap();
    let mut g = b.ficha("Velha").unwrap();
    assert_eq!((g.faixas[0].nome.as_str(), g.faixas[0].mudo, g.faixas[0].guia), ("Guia", false, Some(true)));
    // depois disso, calar a guia é escolha da pessoa e fica
    g.faixas[0].mudo = true;
    b.salva(&g).unwrap();
    assert!(b.ficha("Velha").unwrap().faixas[0].mudo);
    let _ = std::fs::remove_dir_all(raiz);
}

#[test]
fn faixa_movida_e_cortada() {
    use crate::biblioteca::Corte;
    let (mut f, a) = ficha();
    let (d0, s) = (f.duracao, 48000i64);
    let (x, q) = (f.faixas[3].arq.clone(), f.faixas[3].quadros);
    let inteira = f.monta(a.clone(), &[], Arc::new(vec![]));
    // toca só do segundo 10 ao 20 do arquivo, começando no segundo 30 da música
    f.corta(&[(x.clone(), Corte { desl: 20 * s, de: 10 * s, ate: 20 * s })]);
    assert_eq!(f.duracao, d0);
    let m = f.monta(a.clone(), &[], Arc::new(vec![]));
    let (n, o) = (&m.faixas[3], &inteira.faixas[3]);
    for p in [0, 10 * s, 30 * s - 1, 40 * s, 50 * s] {
        assert_eq!(n.ler(p), (0.0, 0.0), "devia estar quieta em {p}");
    }
    assert!((30 * s + 240..40 * s - 240).step_by(7).all(|p| n.ler(p) == o.ler(p - 20 * s)));
    assert!((30 * s..40 * s).any(|p| n.ler(p).0.abs() > 0.01));
    // o corte entra e sai sem estalo
    assert!(n.ler(30 * s).0 == 0.0 && n.ler(40 * s - 1).0.abs() < 0.01);
    // as outras não mudam
    assert!((0..60 * s).step_by(997).all(|p| m.faixas[4].ler(p) == inteira.faixas[4].ler(p)));
    // mais lenta: o corte acompanha a música
    let mut g = f.clone();
    g.acelera(100.0).unwrap();
    let t = g.faixas[3].trecho(g.veloc, (q as f64 / g.veloc) as i64);
    assert!((t.0 - 24 * s).abs() < 50 && (t.1 - 12 * s).abs() < 50 && (t.2 - 24 * s).abs() < 50, "{t:?}");
    // valor absurdo é acertado, e voltar ao original não deixa rastro
    f.corta(&[(x.clone(), Corte { desl: -99 * s, de: -5, ate: 0 })]);
    assert_eq!(f.faixas[3].corte, Some(Corte { desl: 0, de: 0, ate: 4800 }));
    f.corta(&[(x, Corte { desl: 0, de: 0, ate: q })]);
    assert!(f.faixas[3].corte.is_none() && f.duracao == d0);
    // empurrar para depois do fim aumenta a música; trazer de volta devolve o tamanho
    let x = f.faixas.iter().max_by_key(|x| x.quadros).unwrap().clone();
    f.corta(&[(x.arq.clone(), Corte { desl: 5 * s, de: 0, ate: x.quadros })]);
    assert_eq!(f.duracao, x.quadros + 5 * s);
    f.corta(&[(x.arq.clone(), Corte { desl: 0, de: 0, ate: x.quadros })]);
    assert_eq!(f.duracao, d0);
}

#[test]
fn andamento_segue_a_bateria_movida() {
    use crate::biblioteca::Corte;
    let (mut f, a) = ficha();
    let v: Vec<_> = f.faixas.iter().map(|x| (x.arq.clone(), Corte { desl: 6000, de: 0, ate: x.quadros })).collect();
    f.corta(&v);
    let c = acha_tempo(&a, &f, Some(120.0)).unwrap();
    // com BPM fixo, os tempos caem um quarto de batida depois
    assert!(((c.inicio - 6000.0).rem_euclid(12000.0) + 600.0) % 12000.0 < 1200.0, "{c:?}");
}

#[test]
fn um_clique_espera_dois_saltam_ja() {
    let mut b = banco();
    b.manda(Cmd::Toca);
    b.anda(0.5);
    let t0 = b.m.seg_t;
    // dois cliques: o segundo troca "no fim da parte" por "no próximo compasso"
    b.manda(Cmd::Pula(5, true));
    b.anda(0.2);
    b.manda(Cmd::Pula(5, false));
    b.anda(1.5);
    assert_eq!((b.m.k, (b.m.seg_t - t0) / 48000), (5, 2));
    // a voz ainda avisa, no tempo que sobrou
    let f = b.falas(t0);
    println!("{f:?}");
    assert!(f.iter().any(|x| x.0 == "ponte" && x.1 >= 0.7 && x.1 < 1.6), "{f:?}");
    // tocar de novo na parte que espera desiste dela
    b.manda(Cmd::Pula(2, true));
    b.anda(0.5);
    b.manda(Cmd::Pula(2, true));
    b.anda(0.1);
    assert_eq!(b.m.fila, None);
}

#[test]
fn passagem_entre_partes_com_fade() {
    for (batidas, dura) in [(0, EMENDA), (1, 24000), (2, 48000)] {
        let mut b = banco();
        b.m.painel.fade_parte.store(batidas, Relaxed);
        b.manda(Cmd::Toca);
        b.anda(0.5);
        b.manda(Cmd::Pula(5, false));
        b.anda(0.05);
        let p = b.m.troca.unwrap();
        assert!((p.t - p.de - dura).abs() <= 1, "{batidas}: {}", p.t - p.de);
        let v: Vec<Cabeca> = b.m.cabecas.iter().flatten().copied().collect();
        assert_eq!(v.len(), 2);
        // a soma das duas é sempre inteira, e o tempo 1 é só da nova
        for t in [p.de, p.de + dura / 3, p.t - 10, p.t] {
            for seco in [false, true] {
                let s: f32 = v.iter().map(|c| c.ganho(t, seco)).sum();
                assert!((s - 1.0).abs() < 0.01, "{batidas} {seco} {}: {s}", t - p.de);
            }
        }
        assert!(v[0].ganho(p.t, false) < 0.01 && v[1].ganho(p.t, false) > 0.99);
    }
}

#[test]
fn stop_e_ajuste_no_meio_da_passagem() {
    let mut b = banco();
    b.m.painel.fade_parte.store(2, Relaxed);
    b.manda(Cmd::Toca);
    b.anda(0.5);
    b.manda(Cmd::Pula(5, false));
    b.anda(1.0); // a passagem vai do segundo 1 ao 2
    // desistir agora não vale mais: ela termina
    b.manda(Cmd::Pula(5, true));
    // e a ficha recarregada no meio (volume, nome) não para a música
    let m = b.m.m.clone().unwrap();
    b.manda(Cmd::Carrega(m, true));
    b.anda(0.8);
    assert!(b.m.tocando);
    assert_eq!(b.m.k, 5);
    b.manda(Cmd::Pula(1, false));
    b.anda(1.2); // de novo no meio
    assert!(b.m.cabecas.iter().flatten().count() == 2);
    b.manda(Cmd::Para);
    b.anda(0.05);
    b.direita.clear();
    b.anda(0.5);
    assert!(b.direita.iter().all(|v| *v == 0.0), "o stop tem que calar na hora");
}

#[test]
fn volume_cheio_nao_estoura() {
    let mut b = banco();
    b.m.painel.saida.store(0, Relaxed);
    let forca = |b: &mut Banco, v: f32| {
        b.m.painel.mestre.store(v.to_bits(), Relaxed);
        b.manda(Cmd::Vai(20 * 48000));
        b.manda(Cmd::Toca);
        b.anda(0.5);
        b.som.clear();
        b.anda(6.0);
        b.manda(Cmd::Para);
        // parte do tempo em que a onda sai achatada
        let raspa = b.som.iter().filter(|x| x.abs() > 0.93).count() as f32 / b.som.len() as f32;
        ((b.som.iter().map(|x| x * x).sum::<f32>() / b.som.len() as f32).sqrt(), raspa)
    };
    let (a, _) = forca(&mut b, 0.4);
    let (c, raspa) = forca(&mut b, 1.0);
    println!("40%: {a}, 100%: {c}, no teto {raspa}");
    assert!(c > a * 2.0 && raspa < 0.0005, "{a} {c} {raspa}");
}

#[test]
fn ganho_aumenta_a_faixa() {
    let mut b = banco();
    let forca = |b: &mut Banco, g: f32| {
        for x in &b.m.painel.ganho {
            x.store(g.to_bits(), Relaxed);
        }
        b.m.painel.mestre.store(0.1f32.to_bits(), Relaxed);
        b.m.painel.saida.store(0, Relaxed);
        b.manda(Cmd::Vai(20 * 48000));
        b.manda(Cmd::Toca);
        b.anda(0.5);
        b.som.clear();
        b.anda(3.0);
        b.manda(Cmd::Para);
        (b.som.iter().map(|x| x * x).sum::<f32>() / b.som.len() as f32).sqrt()
    };
    let (a, c) = (forca(&mut b, 1.0), forca(&mut b, 10f32.powf(0.5)));
    let db = 20.0 * (c / a).log10();
    assert!((db - 10.0).abs() < 0.3, "{db} dB");
}

fn kit(sons: &[(usize, usize, crate::drumpad::Pad)]) -> Arc<Kit> {
    let mut k = Kit { sons: vec![None; crate::drumpad::TODOS], jeitos: (0..crate::drumpad::TODOS).map(|_| Default::default()).collect() };
    for (n, quadros, p) in sons {
        k.sons[*n] = Some(Arc::new(Amostra { canais: 1, d: vec![8000; *quadros] }));
        k.jeitos[*n].poe(p);
    }
    Arc::new(k)
}

#[test]
fn drum_pad_toca_repete_segura_e_corta() {
    use crate::drumpad::Pad;
    let mut b = banco();
    b.m.painel.saida.store(0, Relaxed);
    let p = |modo, corta| Pad { vol: 0.8, modo, corta, ..Default::default() };
    // 0: uma vez, 0,2 s; 1: repete; 2: segura; 3: corta o grupo; 9: outro grupo
    b.manda(Cmd::Kit(kit(&[(0, 9600, p(0, false)), (1, 4800, p(1, false)), (2, 96000, p(2, false)), (3, 9600, p(0, true)), (9, 480000, p(0, false))])));
    let anda = |b: &mut Banco, s: f64| {
        b.som.clear();
        b.anda(s);
        // o que sai no fim do trecho
        b.som[b.som.len() - 200..].iter().fold(0f32, |a, v| a.max(v.abs()))
    };
    let bits = |b: &Banco| b.m.painel.batendo[0].load(Relaxed);
    assert!(anda(&mut b, 0.1) == 0.0);
    b.manda(Cmd::Bate(0, true));
    assert!(anda(&mut b, 0.1) > 0.1, "não tocou");
    b.manda(Cmd::Bate(0, false));
    assert!(anda(&mut b, 0.05) > 0.1, "uma vez vai até o fim, mesmo sem o dedo");
    assert!(anda(&mut b, 0.2) == 0.0, "não acabou");
    // repete até o segundo toque
    b.manda(Cmd::Bate(1, true));
    b.manda(Cmd::Bate(1, false));
    assert!(anda(&mut b, 1.0) > 0.1 && bits(&b) == 2);
    b.manda(Cmd::Bate(1, true));
    assert!(anda(&mut b, 0.1) == 0.0 && bits(&b) == 0);
    // só enquanto segura
    b.manda(Cmd::Bate(2, true));
    assert!(anda(&mut b, 0.5) > 0.1);
    b.manda(Cmd::Bate(2, false));
    assert!(anda(&mut b, 0.1) == 0.0);
    // corta o grupo dele, não o outro
    b.manda(Cmd::Bate(1, true));
    b.manda(Cmd::Bate(9, true));
    anda(&mut b, 0.1);
    b.manda(Cmd::Bate(3, true));
    assert!(anda(&mut b, 0.4) > 0.1 && bits(&b) == 0, "o outro grupo parou");
    b.manda(Cmd::Cala);
    assert!(anda(&mut b, 0.1) == 0.0);
    // pad vazio, número absurdo e uma chuva de toques não derrubam o som
    for i in 0..400 {
        b.manda(Cmd::Bate(if i % 7 == 0 { 9999 } else { i % 90 }, true));
        if i % 50 == 0 { b.anda(0.002) }
    }
    b.anda(0.1);
    b.manda(Cmd::Cala);
    // trocar o kit com um pad repetindo cala o que não existe mais
    b.manda(Cmd::Bate(1, true));
    b.anda(0.1);
    b.manda(Cmd::Kit(kit(&[])));
    assert!(anda(&mut b, 0.1) == 0.0 && bits(&b) == 0);
}
