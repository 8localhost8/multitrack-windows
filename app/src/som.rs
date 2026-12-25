//! Saída de som: abre o aparelho, reabre se ele sumir e mantém as faixas aquecidas na memória.

use crate::motor::{Lixo, Motor, Musica, Painel};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Controle {
    /// nome do aparelho escolhido; vazio = o padrão do sistema
    pub quer: Mutex<String>,
    pub aberto: Mutex<String>,
    pub canais: std::sync::atomic::AtomicU32,
    pub erro: Mutex<String>,
    pub musica: Mutex<Option<Arc<Musica>>>,
}

pub fn aparelhos() -> Vec<String> {
    let mut v: Vec<String> = cpal::default_host().output_devices().map(|d| d.filter_map(|x| nome(&x)).collect()).unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

fn nome(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|x| x.name().to_string())
}

fn abre(d: &cpal::Device, motor: &Arc<Mutex<Motor>>, caiu: &Arc<AtomicBool>) -> Result<(cpal::Stream, u16), String> {
    let ch = d.default_output_config().map_err(|e| e.to_string())?.channels();
    let (m, c) = (motor.clone(), caiu.clone());
    let cfg = |b| cpal::StreamConfig { channels: ch, sample_rate: 48000, buffer_size: b };
    let monta = |b| {
        let (m, c) = (m.clone(), c.clone());
        d.build_output_stream(
            &cfg(b),
            move |o: &mut [f32], _: &_| match m.try_lock() {
                Ok(mut m) => m.preenche(o, ch as usize),
                Err(_) => o.fill(0.0),
            },
            move |e| {
                if !matches!(e, cpal::StreamError::BufferUnderrun) {
                    c.store(true, Relaxed)
                }
            },
            None,
        )
    };
    // 30 ms de folga: para tocar faixa pronta, segurança vale mais que resposta instantânea
    let s = monta(cpal::BufferSize::Fixed(1440)).or_else(|_| monta(cpal::BufferSize::Default)).map_err(|e| e.to_string())?;
    s.play().map_err(|e| e.to_string())?;
    Ok((s, ch))
}

pub fn vigia(motor: Motor, painel: Arc<Painel>, ctl: Arc<Controle>, mut lixo: rtrb::Consumer<Lixo>) {
    let c2 = ctl.clone();
    #[cfg(target_os = "linux")]
    let p2 = painel.clone();
    std::thread::spawn(move || {
        // não deixa o Windows dormir nem apagar a tela no meio do culto
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Power::*;
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        }
        #[cfg(target_os = "linux")]
        acordado();
        let motor = Arc::new(Mutex::new(motor));
        let host = cpal::default_host();
        let caiu = Arc::new(AtomicBool::new(false));
        let mut fluxo: Option<cpal::Stream> = None;
        #[cfg(target_os = "linux")]
        let (ini, mut visto, mut saida) = (std::time::Instant::now(), std::time::Instant::now(), saida_do_linux());
        let (mut pedido, mut em_uso) = (String::new(), String::new());
        loop {
            let quer = ctl.quer.lock().unwrap().clone();
            // no ALSA, listar os aparelhos abre cada um: com o som saindo certo, não mexe
            #[cfg(target_os = "linux")]
            if fluxo.is_some() && quer.is_empty() && !p2.tocando.load(Relaxed) && ini.elapsed() < Duration::from_secs(120) && visto.elapsed() > Duration::from_secs(5) {
                // logo depois de ligar, o servidor de som ou a mesa podem aparecer com o programa já aberto
                visto = std::time::Instant::now();
                let agora = saida_do_linux();
                if agora != saida {
                    saida = agora;
                    caiu.store(true, Relaxed);
                }
            }
            #[cfg(target_os = "linux")]
            if fluxo.is_some() && !caiu.load(Relaxed) && quer == pedido && (quer.is_empty() || quer == em_uso) {
                while lixo.pop().is_ok() {}
                std::thread::sleep(Duration::from_millis(700));
                continue;
            }
            let padrao = host.default_output_device();
            let nome_padrao = padrao.as_ref().and_then(nome).unwrap_or_default();
            // escolhido se existir; se sumiu, usa o padrão até ele voltar
            let escolhido = if quer.is_empty() { None } else { host.output_devices().ok().and_then(|mut d| d.find(|x| nome(x).as_deref() == Some(&quer))) };
            let alvo = if escolhido.is_some() { quer.clone() } else { nome_padrao };
            if caiu.swap(false, Relaxed) || fluxo.is_none() || alvo != em_uso || quer != pedido {
                drop(fluxo.take());
                pedido = quer;
                match escolhido.or(padrao).ok_or("Nenhuma saída de som encontrada".to_string()).and_then(|d| abre(&d, &motor, &caiu)) {
                    Ok((s, ch)) => {
                        fluxo = Some(s);
                        em_uso = alvo.clone();
                        ctl.canais.store(ch as u32, Relaxed);
                        *ctl.aberto.lock().unwrap() = alvo;
                        ctl.erro.lock().unwrap().clear();
                    }
                    Err(e) => {
                        em_uso.clear();
                        ctl.aberto.lock().unwrap().clear();
                        *ctl.erro.lock().unwrap() = e;
                    }
                }
            }
            while lixo.pop().is_ok() {}
            std::thread::sleep(Duration::from_millis(if fluxo.is_some() { 700 } else { 300 }));
        }
    });
    std::thread::spawn(move || loop {
        let m = c2.musica.lock().unwrap().clone();
        if let Some(m) = m {
            aquece(&m, &painel);
        }
        std::thread::sleep(Duration::from_millis(400));
    });
}

/// Traz do disco o que vai tocar logo, para o som nunca esperar por ele.
fn aquece(m: &Musica, painel: &Painel) {
    let q = painel.leitura.load(Relaxed);
    // no fade entre as partes, a nova começa a soar algumas batidas antes do lugar dela
    let antes = (m.batida * painel.fade_parte.load(Relaxed).min(4) as f64) as i64 + 480;
    let mut trechos = vec![(q, 12)];
    // a parte pedida e a que vem depois desta, que com a ordem mudada pode estar longe no arquivo
    for k in [painel.fila.load(Relaxed), painel.atual.load(Relaxed) + 1] {
        if let Some(i) = usize::try_from(k).ok().and_then(|k| m.itens.get(k)) {
            trechos.push((i.ini - antes, 8));
        }
    }
    // o começo de todas, para o toque que ninguém esperava
    for i in &m.itens {
        if !trechos.iter().any(|t| t.0 == i.ini - antes) {
            trechos.push((i.ini - antes, 3));
        }
    }
    let faixas = m.faixas.iter();
    let lugar = |f: &crate::motor::Faixa, (de, seg): (i64, i64)| {
        let (b, de) = (f.canais as i64 * 2, de - f.desl);
        let em = |q: i64| (q * b).clamp(0, f.mapa.len() as i64) as usize;
        (em(de), em(de + seg * 48000))
    };
    let mut s = 0u8;
    for t in trechos {
        // pede tudo de uma vez: o disco junta os pedidos em vez de ir e voltar faixa por faixa
        #[cfg(unix)]
        for f in faixas.clone() {
            let (a, z) = lugar(f, t);
            if a < z {
                let _ = f.mapa.advise_range(memmap2::Advice::WillNeed, a, z - a);
            }
        }
        for f in faixas.clone() {
            let (a, z) = lugar(f, t);
            for i in (a..z).step_by(4096) {
                s = s.wrapping_add(f.mapa[i]);
            }
        }
    }
    std::hint::black_box(s);
}

/// Não deixa o Linux dormir nem apagar a tela. O pedido acaba junto com o programa.
#[cfg(target_os = "linux")]
fn acordado() {
    use std::process::{Command, Stdio};
    let roda = |c: &str, a: &[&str]| Command::new(c).args(a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let pid = format!("--pid={}", std::process::id());
    // a tampa vai num pedido à parte: se o Linux recusar esse, o outro continua valendo
    for o in ["--what=idle:sleep", "--what=handle-lid-switch"] {
        let _ = roda("systemd-inhibit", &[o, "--who=Multitrack", "--why=Tocando ao vivo", "tail", &pid, "-f", "/dev/null"]);
    }
    // a tela é do servidor gráfico: adia o descanso dela de tempos em tempos
    let mut primeira = true;
    std::thread::spawn(move || loop {
        janela_depois_do_som();
        for a in [&["s", "reset"][..], &["dpms", "force", "on"][..]] {
            if let Ok(mut f) = roda("xset", a) {
                let _ = f.wait();
            }
        }
        std::thread::sleep(Duration::from_secs(if primeira { 5 } else { 50 }));
        primeira = false;
    });
}

/// A saída padrão do servidor de som. Vazio = ele ainda não subiu ou não existe.
#[cfg(target_os = "linux")]
fn saida_do_linux() -> String {
    std::process::Command::new("timeout").args(["2", "pactl", "get-default-sink"]).stderr(std::process::Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// A janela é desenhada por outro processo: com ele em prioridade menor, o som passa na frente.
#[cfg(target_os = "linux")]
fn janela_depois_do_som() {
    let eu = std::process::id().to_string();
    for p in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        // "pid (nome) estado pai ..."
        let Ok(s) = std::fs::read_to_string(p.path().join("stat")) else { continue };
        let Some((antes, resto)) = s.rsplit_once(") ") else { continue };
        if antes.contains("(WebKitWebProc") && resto.split(' ').nth(1) == Some(&eu) {
            let _ = std::process::Command::new("renice").args(["-n", "10", "-p", &p.file_name().to_string_lossy()]).output();
        }
    }
}
