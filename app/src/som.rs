//! Saída de som: abre o aparelho, reabre se ele sumir e mantém as faixas aquecidas na memória.

use crate::motor::{Lixo, Motor, Musica, Painel};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
pub struct Controle {
    /// nome do aparelho escolhido; vazio = o padrão do Windows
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
    std::thread::spawn(move || {
        // não deixa o Windows dormir nem apagar a tela no meio do culto
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Power::*;
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        }
        // no Linux o computador não é mexido: a energia fica com o sistema
        let motor = Arc::new(Mutex::new(motor));
        let host = cpal::default_host();
        let caiu = Arc::new(AtomicBool::new(false));
        let mut fluxo: Option<cpal::Stream> = None;
        let (mut pedido, mut em_uso) = (String::new(), String::new());
        loop {
            let quer = ctl.quer.lock().unwrap().clone();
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
            let q = painel.leitura.load(Relaxed);
            let mut s = 0u8;
            for f in m.faixas.iter() {
                let b = f.canais as i64 * 2;
                let mut aquece = |de: i64, seg: i64| {
                    let de = de - f.desl;
                    let fim = ((de + seg * 48000) * b).clamp(0, f.mapa.len() as i64) as usize;
                    let mut i = (de * b).clamp(0, f.mapa.len() as i64) as usize;
                    while i < fim {
                        s = s.wrapping_add(f.mapa[i]);
                        i += 4096;
                    }
                };
                aquece(q, 12);
                for i in &m.itens {
                    aquece(i.ini - 480, 2);
                }
            }
            std::hint::black_box(s);
        }
        std::thread::sleep(Duration::from_millis(400));
    });
}
