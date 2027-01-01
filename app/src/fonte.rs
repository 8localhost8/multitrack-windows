//! De onde vem o som de cada faixa: direto do WAV da pessoa, ou de um áudio pronto que o programa fez.
//! O arquivo original nunca é copiado para a biblioteca, nem alterado. Só `sumico` apaga, quando a pessoa manda apagar tudo.

use crate::biblioteca::R;
use crate::motor::SR;
use memmap2::Mmap;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Nome que veio de um Windows antigo pode não ser texto de verdade no Linux: aí guarda os bytes dele.
mod cru {
    use super::*;
    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum C {
        Texto(String),
        Bytes(Vec<u8>),
    }
    pub fn serialize<S: serde::Serializer>(p: &Path, s: S) -> Result<S::Ok, S::Error> {
        if let Some(t) = p.to_str() {
            return s.serialize_str(t);
        }
        #[cfg(unix)]
        return C::Bytes(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()).to_vec()).serialize(s);
        #[cfg(not(unix))]
        Err(serde::ser::Error::custom("nome de arquivo inválido"))
    }
    pub fn deserialize<'d, D: serde::Deserializer<'d>>(d: D) -> Result<PathBuf, D::Error> {
        Ok(match C::deserialize(d)? {
            C::Texto(t) => t.into(),
            #[cfg(unix)]
            C::Bytes(b) => <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b).into(),
            #[cfg(not(unix))]
            C::Bytes(b) => String::from_utf8_lossy(&b).into_owned().into(),
        })
    }
}

/// O arquivo original de uma faixa.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Origem {
    #[serde(with = "cru")]
    pub arq: PathBuf,
    pub bytes: u64,
    /// `arq` é um zip, e a faixa é este arquivo dentro dele
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dentro: Option<PathBuf>,
}

impl Origem {
    pub fn nova(arq: &Path) -> R<Self> {
        if cfg!(windows) && arq.to_str().is_none() {
            return Err("o nome do arquivo tem uma letra que o programa não consegue guardar. Mude o nome dele".into());
        }
        Ok(Self { arq: arq.into(), bytes: arq.metadata().map_err(|e| e.to_string())?.len(), dentro: None })
    }
    /// Onde ele está agora: o HD pode ter voltado com outra letra.
    pub fn acha(&self) -> R<PathBuf> {
        let certo = |p: &Path| p.metadata().is_ok_and(|m| m.is_file() && m.len() == self.bytes);
        if certo(&self.arq) {
            return Ok(self.arq.clone());
        }
        let onde = self.arq.parent().unwrap_or(&self.arq).display().to_string();
        if self.arq.is_file() {
            return Err(format!("{} mudou depois que a música entrou. Importe a música de novo.", self.arq.display()));
        }
        #[cfg(target_os = "linux")]
        {
            static ANTES: Mutex<Option<Instant>> = Mutex::new(None);
            let mut g = ANTES.lock().unwrap();
            if g.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                crate::lugar::monta(&self.arq);
                *g = Some(Instant::now());
            }
            drop(g);
            if certo(&self.arq) {
                return Ok(self.arq.clone());
            }
        }
        crate::lugar::no_disco(&self.arq)
            .and_then(|r| crate::explorador::discos().into_iter().map(|d| d.caminho.join(&r)).find(|p| certo(p)))
            .ok_or(format!("{SUMIU} {onde}. Se está num HD ou pendrive, ligue e tente de novo. Se a pasta mudou de lugar, abra o lápis da música e use Procurar os áudios."))
    }
}
pub const SUMIU: &str = "Não achei os áudios desta música em";

/// Pasta que o Google Drive, o OneDrive e parecidos mandam para a internet.
pub fn na_nuvem(p: &Path) -> bool {
    p.components().any(|c| {
        let Component::Normal(n) = c else { return false };
        let n = n.to_string_lossy().to_lowercase();
        ["meu drive", "my drive", "google drive", "googledrive", "onedrive", "dropbox", "icloud", "drives compartilhados", "shared drives"].iter().any(|x| n.starts_with(x))
    })
}

/// Está num HD externo, num pendrive, na rede ou na nuvem? Tocar dali depende de um cabo ou da internet.
pub fn longe(p: &Path) -> bool {
    #[cfg(test)]
    if p.components().any(|c| c.as_os_str() == "hd externo") {
        return true;
    }
    if na_nuvem(p) || p.to_string_lossy().starts_with("\\\\") {
        return true;
    }
    let Some(d) = disco(p) else { return true };
    static VISTOS: Mutex<Vec<(String, Instant, bool)>> = Mutex::new(vec![]);
    let mut g = VISTOS.lock().unwrap();
    g.retain(|x| x.1.elapsed() < Duration::from_secs(10));
    if let Some(x) = g.iter().find(|x| x.0 == d) {
        return x.2;
    }
    let r = externo(&d);
    g.push((d, Instant::now(), r));
    r
}
#[cfg(windows)]
fn disco(p: &Path) -> Option<String> {
    match p.components().next()? {
        Component::Prefix(x) => match x.kind() {
            std::path::Prefix::Disk(c) | std::path::Prefix::VerbatimDisk(c) => Some((c as char).to_ascii_uppercase().to_string()),
            _ => None,
        },
        _ => None,
    }
}
/// HD externo se apresenta ao Windows como disco fixo: quem conta a verdade é o tipo de ligação.
#[cfg(windows)]
fn externo(letra: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Ioctl::*;
    let w = |s: String| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // 3 = disco fixo; o resto é pendrive, rede ou CD
    if unsafe { GetDriveTypeW(w(format!("{letra}:\\")).as_ptr()) } != 3 {
        return true;
    }
    // SAFETY: textos terminados em zero, estruturas do tamanho dito, e o identificador é fechado aqui
    unsafe {
        let h = CreateFileW(w(format!("\\\\.\\{letra}:")).as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return true;
        }
        let q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
        let mut o = [0u64; 128];
        let mut n = 0u32;
        let ok = windows_sys::Win32::System::IO::DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, (&raw const q).cast(), std::mem::size_of_val(&q) as u32, o.as_mut_ptr().cast(), std::mem::size_of_val(&o) as u32, &mut n, std::ptr::null_mut());
        CloseHandle(h);
        if ok == 0 || (n as usize) < std::mem::size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
            return true; // disco de mentira, como o do Google Drive
        }
        let d = &*(o.as_ptr() as *const STORAGE_DEVICE_DESCRIPTOR);
        // FireWire, USB, cartão SD e MMC
        d.RemovableMedia || matches!(d.BusType, 4 | 7 | 12 | 13)
    }
}
#[cfg(not(windows))]
fn disco(p: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    // o arquivo pode ter sumido: vale a pasta de cima que ainda existe
    let d = p.ancestors().find_map(|a| a.metadata().ok())?.dev();
    Some(format!("{}:{}", libc::major(d), libc::minor(d)))
}
#[cfg(not(windows))]
fn externo(dev: &str) -> bool {
    if let Ok(p) = std::fs::canonicalize(format!("/sys/dev/block/{dev}")) {
        let usb = p.components().any(|c| c.as_os_str().to_string_lossy().starts_with("usb"));
        let sai = p.ancestors().take(3).any(|a| std::fs::read_to_string(a.join("removable")).is_ok_and(|t| t.trim() == "1"));
        return usb || sai;
    }
    // sem disco por trás: só os sistemas que juntam discos do próprio computador
    let t = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let tipo = t.lines().find(|l| l.split(' ').nth(2) == Some(dev)).and_then(|l| l.split(" - ").nth(1)?.split(' ').next());
    !matches!(tipo, Some("btrfs" | "zfs" | "overlay" | "ext4" | "xfs" | "bcachefs"))
}

/// O dia de hoje no relógio do computador, como 2027-01-30. Com `atras`, o dia de tantas horas antes.
pub fn dia(atras: i64) -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs() as i64) - atras * 3600;
    // SAFETY: estrutura de números, em que tudo zero é válido, e os dois ponteiros vivem até o fim da chamada
    let d = unsafe {
        let mut d: libc::tm = std::mem::zeroed();
        #[cfg(windows)]
        libc::localtime_s(&mut d, &(t as libc::time_t));
        #[cfg(not(windows))]
        libc::localtime_r(&(t as libc::time_t), &mut d);
        d
    };
    format!("{:04}-{:02}-{:02}", d.tm_year + 1900, d.tm_mon + 1, d.tm_mday)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tipo {
    I16,
    I24,
    I32,
    F32,
}
impl Tipo {
    fn bytes(self) -> usize {
        match self {
            Tipo::I16 => 2,
            Tipo::I24 => 3,
            _ => 4,
        }
    }
}

/// de 44,1 para 48 kHz: 147 amostras de lá viram 160 daqui
const L: i64 = 160;
const M: i64 = 147;
const PONTAS: usize = 32;
/// maior pedaço lido de uma vez
const PEDACO: usize = 128;
type Filtro = [[f32; PONTAS]; L as usize];

fn filtro() -> &'static Filtro {
    static F: OnceLock<Box<Filtro>> = OnceLock::new();
    F.get_or_init(|| {
        let bessel = |x: f64| (1..30).fold((1.0, 1.0), |(s, t), k| { let t = t * (x / 2.0 / k as f64).powi(2); (s + t, t) }).0;
        let (b, meio) = (7.0, PONTAS as f64 / 2.0);
        let mut f = Box::new([[0f32; PONTAS]; L as usize]);
        for (k, fase) in f.iter_mut().enumerate() {
            let v: Vec<f64> = (0..PONTAS)
                .map(|i| {
                    let x = i as f64 - (meio - 1.0) - k as f64 / L as f64;
                    let s = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                    s * bessel(b * (1.0 - (x / meio).powi(2)).max(0.0).sqrt()) / bessel(b)
                })
                .collect();
            let soma: f64 = v.iter().sum();
            for (o, x) in fase.iter_mut().zip(v) {
                *o = (x / soma) as f32;
            }
        }
        f
    })
}

/// Um áudio aberto para leitura, em qualquer ponto, sempre entregue em 48 kHz.
pub struct Som {
    mapa: Mmap,
    ini: usize,
    tipo: Tipo,
    /// canais que o arquivo tem e os que interessam (1 = só o primeiro)
    no_arq: usize,
    canais: usize,
    quadros_arq: i64,
    filtro: Option<&'static Filtro>,
    pub quadros: i64,
}

impl Som {
    fn abre(p: &Path) -> R<Mmap> {
        let a = std::fs::File::open(p).map_err(|e| e.to_string())?;
        // SAFETY: o Windows não deixa encolher um arquivo mapeado; no Linux, o programa avisa para não mexer nele
        unsafe { Mmap::map(&a) }.map_err(|e| e.to_string())
    }
    /// Áudio pronto, feito pelo programa: 16 bits, 48 kHz.
    pub fn pcm(p: &Path, canais: usize) -> R<Som> {
        let (mapa, canais) = (Self::abre(p)?, canais.max(1));
        let quadros = (mapa.len() / 2 / canais) as i64;
        Ok(Som { mapa, ini: 0, tipo: Tipo::I16, no_arq: canais, canais, quadros_arq: quadros, filtro: None, quadros })
    }
    /// WAV sem compressão, em 44,1 ou 48 kHz. Qualquer outro devolve `None`: esse precisa ser preparado antes.
    pub fn wav(p: &Path, canais: usize) -> R<Option<Som>> {
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("wav")) {
            return Ok(None);
        }
        let mapa = Self::abre(p)?;
        let Some((tipo, no_arq, sr, ini, tam)) = cabeca(&mapa) else { return Ok(None) };
        let quadros_arq = (tam / no_arq / tipo.bytes()) as i64;
        let (filtro, quadros) = match sr {
            48000 => (None, quadros_arq),
            44100 => (Some(filtro()), (quadros_arq as f64 * SR / 44100.0).round() as i64),
            _ => return Ok(None),
        };
        Ok(Some(Som { mapa, ini, tipo, no_arq, canais: canais.clamp(1, no_arq), quadros_arq, filtro, quadros }))
    }
    /// Amostras do arquivo como estão nele, com silêncio fora das pontas.
    #[inline]
    fn cru(&self, q: i64, e: &mut [f32], d: &mut [f32]) {
        let n = e.len() as i64;
        let (a, z) = (q.clamp(0, self.quadros_arq), (q + n).clamp(0, self.quadros_arq));
        if z - a < n {
            e.fill(0.0);
            d.fill(0.0);
        }
        if a >= z {
            return;
        }
        let (i, k) = ((a - q) as usize, (z - q) as usize);
        let (e, d) = (&mut e[i..k], &mut d[i..k]);
        let passo = self.no_arq * self.tipo.bytes();
        let b = &self.mapa[self.ini + a as usize * passo..self.ini + z as usize * passo];
        let dois = self.canais > 1;
        match self.tipo {
            Tipo::I16 => separa::<2>(b, passo, dois, e, d, |x| i16::from_le_bytes(x) as f32 * (1.0 / 32768.0)),
            Tipo::I24 => separa::<3>(b, passo, dois, e, d, |x| (i32::from_le_bytes([0, x[0], x[1], x[2]]) >> 8) as f32 * (1.0 / 8388608.0)),
            Tipo::I32 => separa::<4>(b, passo, dois, e, d, |x| i32::from_le_bytes(x) as f32 * (1.0 / 2147483648.0)),
            // arquivo estragado pode trazer um número que não existe, e ele calaria a mesa inteira
            Tipo::F32 => separa::<4>(b, passo, dois, e, d, |x| { let v = f32::from_le_bytes(x); if v.is_finite() { v } else { 0.0 } }),
        }
    }
    /// Quadros seguidos a partir de `q`, em 48 kHz: esquerda e direita. Não aloca nem trava.
    #[inline]
    pub fn le(&self, q: i64, o: &mut [[f32; 2]]) {
        for (k, o) in o.chunks_mut(PEDACO).enumerate() {
            let (q, n) = (q + (k * PEDACO) as i64, o.len());
            let (mut e, mut d) = ([0f32; PEDACO + PONTAS], [0f32; PEDACO + PONTAS]);
            let Some(f) = self.filtro else {
                self.cru(q, &mut e[..n], &mut d[..n]);
                for (o, (e, d)) in o.iter_mut().zip(e.iter().zip(&d)) {
                    *o = [*e, *d];
                }
                continue;
            };
            let de = |i: usize| ((q + i as i64) * M).div_euclid(L);
            let base = de(0) - (PONTAS as i64 / 2 - 1);
            let tam = (de(n - 1) - de(0)) as usize + PONTAS;
            self.cru(base, &mut e[..tam], &mut d[..tam]);
            for (i, o) in o.iter_mut().enumerate() {
                let c = &f[((q + i as i64) * M).rem_euclid(L) as usize];
                let a = (de(i) - de(0)) as usize;
                let x = soma(c, e[a..a + PONTAS].try_into().unwrap());
                *o = [x, if self.canais > 1 { soma(c, d[a..a + PONTAS].try_into().unwrap()) } else { x }];
            }
        }
    }
    /// Pedaço do arquivo onde moram estes quadros.
    pub fn bytes(&self, q: i64, n: i64) -> (usize, usize) {
        let passo = self.no_arq * self.tipo.bytes();
        let em = |q: i64| {
            let q = if self.filtro.is_some() { q * M / L } else { q };
            self.ini + q.clamp(0, self.quadros_arq) as usize * passo
        };
        (em(q), em(q + n))
    }
    pub fn mapa(&self) -> &Mmap {
        &self.mapa
    }
}

#[inline]
fn separa<const T: usize>(b: &[u8], passo: usize, dois: bool, e: &mut [f32], d: &mut [f32], le: impl Fn([u8; T]) -> f32) {
    for ((q, e), d) in b.chunks_exact(passo).zip(e).zip(d) {
        *e = le(q[..T].try_into().unwrap());
        *d = if dois { le(q[T..T * 2].try_into().unwrap()) } else { *e };
    }
}
#[inline]
fn soma(c: &[f32; PONTAS], x: &[f32; PONTAS]) -> f32 {
    // oito somas ao mesmo tempo: o processador faz todas de uma vez
    let mut s = [0f32; 8];
    for (c, x) in c.chunks_exact(8).zip(x.chunks_exact(8)) {
        for i in 0..8 {
            s[i] += c[i] * x[i];
        }
    }
    s.iter().sum()
}

/// (tipo, canais, taxa, onde o som começa, bytes de som)
fn cabeca(b: &[u8]) -> Option<(Tipo, usize, u32, usize, usize)> {
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" {
        return None;
    }
    let n16 = |i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes(x.try_into().unwrap()));
    let n32 = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    let (mut i, mut fmt) = (12usize, None);
    loop {
        let (nome, tam) = (b.get(i..i + 4)?, n32(i + 4)? as usize);
        i += 8;
        if nome == b"fmt " {
            let (mut f, ch, sr, bloco, bits) = (n16(i)?, n16(i + 2)? as usize, n32(i + 4)?, n16(i + 12)? as usize, n16(i + 14)?);
            if f == 0xfffe {
                // os bits de verdade podem ser menos que os guardados
                if tam < 40 || n16(i + 18)? != bits {
                    return None;
                }
                f = n16(i + 24)?;
            }
            let t = match (f, bits) {
                (1, 16) => Tipo::I16,
                (1, 24) => Tipo::I24,
                (1, 32) => Tipo::I32,
                (3, 32) => Tipo::F32,
                _ => return None,
            };
            if ch == 0 || ch > 8 || bloco != ch * t.bytes() {
                return None;
            }
            fmt = Some((t, ch, sr));
        } else if nome == b"data" {
            let (t, ch, sr) = fmt?;
            // gravador que caiu no meio deixa o tamanho em branco
            if tam == 0 || i + tam > b.len() {
                return None;
            }
            return Some((t, ch, sr, i, tam));
        }
        i = i.checked_add(tam)?.checked_add(tam & 1)?;
    }
}

#[cfg(test)]
pub mod teste {
    use super::*;
    pub fn wav(p: &Path, sr: u32, ch: u16, bits: u16, d: &[f32]) {
        let mut s: Vec<u8> = vec![];
        for v in d {
            match bits {
                16 => s.extend(((v * 32767.0).round() as i16).to_le_bytes()),
                24 => s.extend(&((v * 8388607.0).round() as i32).to_le_bytes()[..3]),
                _ => s.extend(v.to_le_bytes()),
            }
        }
        let bl = ch * bits / 8;
        let f: u16 = if bits == 32 { 3 } else { 1 };
        let mut b = [b"RIFF".as_slice(), &(44 + s.len() as u32).to_le_bytes(), b"WAVEJUNK", &3u32.to_le_bytes(), b"abc\0fmt ", &16u32.to_le_bytes(), &f.to_le_bytes(), &ch.to_le_bytes(), &sr.to_le_bytes(), &(sr * bl as u32).to_le_bytes(), &bl.to_le_bytes(), &bits.to_le_bytes(), b"data", &(s.len() as u32).to_le_bytes()].concat();
        b.extend(s);
        std::fs::write(p, b).unwrap();
    }
    fn arq(n: &str) -> PathBuf {
        std::env::temp_dir().join(format!("multitrack-fonte-{}-{n}.wav", std::process::id()))
    }
    /// Tocar direto do original tem que soar como o áudio convertido.
    #[test]
    fn direto_igual_ao_convertido() {
        for (sr, ch, bits) in [(48000u32, 1u16, 16u16), (48000, 2, 24), (44100, 2, 16), (44100, 1, 24), (44100, 2, 32), (48000, 2, 32)] {
            let p = arq(&format!("{sr}-{ch}-{bits}"));
            let n = sr as usize * 2 + 77;
            let onda = |i: f64, sr: f64, c: usize| {
                let t = i / sr * std::f64::consts::TAU;
                (0.3 * (t * 440.0 * (c + 1) as f64).sin() + 0.2 * (t * 9000.0).sin() + 0.1 * (t * 60.0).cos()) as f32
            };
            let d: Vec<f32> = (0..n).flat_map(|i| (0..ch as usize).map(move |c| onda(i as f64, sr as f64, c))).collect();
            wav(&p, sr, ch, bits, &d);
            let (c, certo) = crate::biblioteca::decodifica(&p).unwrap();
            let s = Som::wav(&p, ch as usize).unwrap().expect("devia tocar direto");
            assert_eq!((c, s.quadros as usize), (ch as usize, certo.len() / c), "{sr} {ch} {bits}");
            let mut o = vec![[0f32; 2]; s.quadros as usize];
            s.le(0, &mut o);
            // nas pontas cada filtro completa do seu jeito
            let meio = 400..o.len() - 400;
            let pior = meio.clone().map(|i| (o[i][0] - onda(i as f64, SR, 0)).abs().max((o[i][1] - onda(i as f64, SR, c - 1)).abs())).fold(0f32, f32::max);
            // o convertido pode ficar menos de uma amostra para o lado: ninguém ouve, mas mais que isso desalinha a banda
            let lado = |d: f64| meio.clone().map(|i| (certo[i * c] - onda(i as f64 + d, SR, 0)).abs()).fold(0f32, f32::max);
            let (torto, em) = (-20..=20).map(|k| (lado(k as f64 / 20.0), k)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            println!("{sr} {ch} {bits}: direto {pior}, convertido {torto} a {em}/20 de amostra");
            assert!(torto < 0.02, "{sr}: {torto}");
            assert!(pior < 0.002, "{sr} {ch} {bits}: {pior}");
            // qualquer ponto, em qualquer tamanho, dá a mesma coisa
            let mut um = [[0f32; 2]; 333];
            s.le(5001, &mut um);
            assert!(um[..] == o[5001..5334]);
            let mut fora = [[1f32; 2]; 300];
            s.le(-5000, &mut fora);
            assert!(fora.iter().all(|x| *x == [0.0; 2]));
            s.le(s.quadros + 100, &mut fora);
            assert!(fora.iter().all(|x| *x == [0.0; 2]));
            drop(s);
            std::fs::remove_file(p).unwrap();
        }
    }
    #[test]
    #[cfg(unix)]
    fn nome_de_windows_antigo_vai_e_volta() {
        let p: PathBuf = <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"/m/Cora\xe7\xe3o/a.wav".to_vec()).into();
        for p in [p, "/m/Coração/a.wav".into()] {
            let o = Origem { arq: p, bytes: 3, dentro: None };
            let t = serde_json::to_string(&o).unwrap();
            assert_eq!(serde_json::from_str::<Origem>(&t).unwrap(), o, "{t}");
        }
    }
    #[test]
    fn wav_estranho_nao_toca_direto() {
        let p = arq("estranho");
        wav(&p, 96000, 1, 16, &[0.1; 500]);
        assert!(Som::wav(&p, 1).unwrap().is_none());
        for b in [&b"RIFF\0\0\0\0WAVE"[..], b"nada", b"", b"RIFF\0\0\0\0WAVEfmt \xff\xff\xff\xff"] {
            assert!(cabeca(b).is_none());
        }
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn dia_e_nuvem() {
        assert!(dia(0).len() == 10 && dia(24) < dia(0));
        assert!(na_nuvem(Path::new("G:/Meu Drive/Igreja")) && !na_nuvem(Path::new("/media/x/HD")));
        assert!(longe(Path::new("G:/Meu Drive/a.wav")) && !longe(&std::env::temp_dir()), "o disco deste computador não é externo");
    }
    /// Quanto custa tocar 28 faixas estéreo de 44,1 kHz direto do arquivo.
    #[test]
    #[ignore]
    fn custo() {
        let p = arq("custo");
        wav(&p, 44100, 2, 16, &(0..44100 * 20).map(|i| (i as f32 * 0.01).sin() * 0.3).collect::<Vec<_>>());
        let s = Som::wav(&p, 2).unwrap().unwrap();
        let (t, mut o) = (Instant::now(), [[0f32; 2]; 128]);
        for _ in 0..28 {
            for q in (0..s.quadros).step_by(128) {
                s.le(q, &mut o);
                std::hint::black_box(&o);
            }
        }
        println!("28 faixas: {:.2}% de um núcleo", t.elapsed().as_secs_f64() / (s.quadros as f64 / SR) * 100.0);
        drop(s);
        std::fs::remove_file(p).unwrap();
    }
}
