//! Entende a guia falada por qualquer pessoa, com o Vosk (Apache 2.0). É opcional: a pessoa manda
//! baixar uma vez (46 MB) e depois funciona sem internet. Só procura palavras de uma lista curta.

use crate::biblioteca::R;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MODELO: (&str, &str) = ("https://alphacephei.com/vosk/models/vosk-model-small-pt-0.3.zip", "6e1ce909032e1afa7a88e68a3d628ecafff302bdf195befab308826c395e93b7");
#[cfg(windows)]
const MOTOR: (&str, &str, &str) = ("https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-win64-0.3.45.zip", "f1dcc9cca460630f81ea8f71794f69c80bed6556d2a4e6237b5785e1d2dff34b", "libvosk.dll");
#[cfg(not(windows))]
const MOTOR: (&str, &str, &str) = ("https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-linux-x86_64-0.3.45.zip", "bbdc8ed85c43979f6443142889770ea95cbfbc56cffb5c5dcd73afa875c5fbb2", "libvosk.so");

/// Onde o reconhecedor fica. O app diz ao abrir; nos testes vem de MULTITRACK_FALA.
static PASTA: OnceLock<PathBuf> = OnceLock::new();
pub fn mora_em(raiz: &Path) {
    let _ = PASTA.set(raiz.join("fala"));
}
fn pasta() -> Option<PathBuf> {
    PASTA.get().cloned().or_else(|| std::env::var_os("MULTITRACK_FALA").map(PathBuf::from))
}
pub fn tem() -> bool {
    pasta().is_some_and(|p| p.join(MOTOR.2).is_file() && p.join("modelo").join("final.mdl").is_file())
}

/// Baixa, confere e guarda o reconhecedor.
pub fn instala(aviso: &(dyn Fn(String) + Sync)) -> R<()> {
    let e = |x: std::io::Error| x.to_string();
    let p = pasta().ok_or("Sem pasta para guardar")?;
    let nova = p.with_extension("baixando");
    let _ = std::fs::remove_dir_all(&nova);
    std::fs::create_dir_all(nova.join("modelo")).map_err(e)?;
    let r = (|| {
        for (i, (url, soma, destino)) in [(MODELO.0, MODELO.1, nova.join("modelo")), (MOTOR.0, MOTOR.1, nova.clone())].into_iter().enumerate() {
            aviso(format!("Baixando o reconhecedor de voz: parte {} de 2", i + 1));
            let z = crate::analise::baixa(url, 60 << 20, 900)?;
            if format!("{:x}", HexDe(&Sha256::digest(&z))) != soma {
                return Err("O arquivo baixado veio diferente do esperado e foi descartado".to_string());
            }
            abre_zip(&z, &mut |nome, dados| {
                // tira a pasta de fora do zip; o que é só para programar não precisa
                let n = nome.split_once('/').map_or(nome, |x| x.1);
                if n.is_empty() || n.ends_with('/') || n.ends_with(".lib") || n.ends_with(".h") {
                    return Ok(());
                }
                if n.contains("..") || n.contains([':', '\\']) || n.starts_with('/') {
                    return Err("Arquivo estranho no pacote".into());
                }
                let c = destino.join(n);
                std::fs::create_dir_all(c.parent().unwrap()).map_err(e)?;
                std::fs::write(c, dados).map_err(e)
            })?;
        }
        if p.exists() {
            std::fs::remove_dir_all(&p).map_err(e)?;
        }
        std::fs::rename(&nova, &p).map_err(e)
    })();
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&nova);
    }
    r
}
struct HexDe<'a>(&'a [u8]);
impl std::fmt::LowerHex for HexDe<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

/// Zip comum, lido pelo índice do fim do arquivo.
fn abre_zip(z: &[u8], sai: &mut dyn FnMut(&str, &[u8]) -> R<()>) -> R<()> {
    let ruim = || "Pacote com defeito".to_string();
    let n16 = |i: usize| z.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(ruim);
    let n32 = |i: usize| z.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(ruim);
    let fim = z.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or_else(ruim)?;
    let mut p = n32(fim + 16)?;
    for _ in 0..n16(fim + 10)? {
        let (tipo, preso, solto, nome, extra, nota, onde) = (n16(p + 10)?, n32(p + 20)?, n32(p + 24)?, n16(p + 28)?, n16(p + 30)?, n16(p + 32)?, n32(p + 42)?);
        let n = String::from_utf8_lossy(z.get(p + 46..p + 46 + nome).ok_or_else(ruim)?).to_string();
        let a = onde + 30 + n16(onde + 26)? + n16(onde + 28)?;
        let d = z.get(a..a + preso).ok_or_else(ruim)?;
        if tipo == 0 {
            sai(&n, d)?;
        } else {
            let mut o = Vec::with_capacity(solto.min(64 << 20));
            flate2::read::DeflateDecoder::new(d).take(64 << 20).read_to_end(&mut o).map_err(|_| ruim())?;
            if o.len() != solto {
                return Err(ruim());
            }
            sai(&n, &o)?;
        }
        p += 46 + nome + extra + nota;
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Palavra {
    pub ini: f64,
    pub fim: f64,
    pub certeza: f64,
    pub texto: String,
}

const LISTA: &str = r#"["verso","estrofe","pré","pré refrão","refrão","coro","ponte","especial","introdução","interlúdio","instrumental","solo","final","fim","espontâneo","um","dois","três","quatro","cinco","seis","toda a banda","banda","bateria","guitarra","baixo","teclado","cresce","repete","recomeça","segura","entra","cantor","frase","ataque","prepara","volta","só","voz","[unk]"]"#;

/// Caminho que o Vosk consegue abrir: no Windows ele se perde com acento no nome da pasta.
fn simples(p: &Path) -> PathBuf {
    #[cfg(windows)]
    if !p.to_string_lossy().is_ascii() {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let mut b = [0u16; 1024];
        let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(w.as_ptr(), b.as_mut_ptr(), b.len() as u32) } as usize;
        if n > 0 && n < b.len() {
            return std::ffi::OsString::from_wide(&b[..n]).into();
        }
    }
    p.into()
}

/// Palavras da lista faladas em `som` (16 kHz, mono).
pub fn palavras(som: &[f32]) -> R<Vec<Palavra>> {
    if !tem() {
        return Err("O reconhecedor de voz não foi baixado".into());
    }
    let p = pasta().unwrap();
    let mx = som.iter().fold(1e-6f32, |m, x| m.max(x.abs()));
    let som: Vec<i16> = som.iter().map(|x| (x / mx * 28000.0) as i16).collect();
    let modelo = CString::new(simples(&p.join("modelo")).to_string_lossy().as_bytes()).map_err(|x| x.to_string())?;
    let lista = CString::new(LISTA).unwrap();
    let mut v = vec![];
    // SAFETY: assinaturas de vosk_api.h 0.3.45; a biblioteca foi conferida pelo SHA-256 ao baixar
    unsafe {
        #[cfg(windows)]
        let l: libloading::Library = libloading::os::windows::Library::load_with_flags(p.join(MOTOR.2), libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH).map_err(|x| x.to_string())?.into();
        #[cfg(not(windows))]
        let l = libloading::Library::new(p.join(MOTOR.2)).map_err(|x| x.to_string())?;
        macro_rules! f {
            ($n:literal, $t:ty) => {
                *l.get::<$t>($n).map_err(|x| x.to_string())?
            };
        }
        type P = *mut c_void;
        let quieto = f!(b"vosk_set_log_level\0", unsafe extern "C" fn(c_int));
        let abre = f!(b"vosk_model_new\0", unsafe extern "C" fn(*const c_char) -> P);
        let fecha = f!(b"vosk_model_free\0", unsafe extern "C" fn(P));
        let novo = f!(b"vosk_recognizer_new_grm\0", unsafe extern "C" fn(P, f32, *const c_char) -> P);
        let solta = f!(b"vosk_recognizer_free\0", unsafe extern "C" fn(P));
        let tempos = f!(b"vosk_recognizer_set_words\0", unsafe extern "C" fn(P, c_int));
        let ouve = f!(b"vosk_recognizer_accept_waveform_s\0", unsafe extern "C" fn(P, *const i16, c_int) -> c_int);
        let diz = f!(b"vosk_recognizer_result\0", unsafe extern "C" fn(P) -> *const c_char);
        let acaba = f!(b"vosk_recognizer_final_result\0", unsafe extern "C" fn(P) -> *const c_char);
        quieto(-1);
        let m = abre(modelo.as_ptr());
        if m.is_null() {
            return Err("O reconhecedor de voz não abriu. Baixe de novo.".into());
        }
        let r = novo(m, 16000.0, lista.as_ptr());
        if r.is_null() {
            fecha(m);
            return Err("O reconhecedor de voz não abriu. Baixe de novo.".into());
        }
        tempos(r, 1);
        let mut junta = |t: *const c_char| {
            let j: Value = serde_json::from_slice(CStr::from_ptr(t).to_bytes()).unwrap_or_default();
            for w in j["result"].as_array().into_iter().flatten() {
                let n = |k: &str| w[k].as_f64().unwrap_or(0.0);
                v.push(Palavra { ini: n("start"), fim: n("end"), certeza: n("conf"), texto: w["word"].as_str().unwrap_or_default().into() });
            }
        };
        for b in som.chunks(4000) {
            if ouve(r, b.as_ptr(), b.len() as c_int) == 1 {
                junta(diz(r));
            }
        }
        junta(acaba(r));
        solta(r);
        fecha(m);
        std::mem::forget(l); // descarregar no meio do programa não é seguro para ela
    }
    Ok(v)
}

fn numero(t: &str) -> Option<usize> {
    ["um", "dois", "três", "quatro", "cinco", "seis"].iter().position(|x| *x == t).map(|i| i + 1)
}

/// Partes ditas: (segundo, nome). Palavra que o Vosk não ouviu bem fica de fora.
pub fn partes(p: &[Palavra]) -> Vec<(f64, String)> {
    let mut v: Vec<(f64, String)> = vec![];
    let perto = |i: usize, j: usize, s: f64| p.get(j).filter(|b| b.ini - p[i].fim < s);
    for (i, a) in p.iter().enumerate() {
        let antes = i.checked_sub(1).map(|k| &p[k]).filter(|b| a.ini - b.fim < 1.2).map_or("", |b| b.texto.as_str());
        let mut k = i;
        let base = match a.texto.as_str() {
            "verso" | "estrofe" => "Verso",
            "pré" => {
                k += perto(i, i + 1, 0.6).is_some_and(|b| b.texto == "refrão") as usize;
                "Pré-refrão"
            }
            "refrão" if antes != "pré" => "Refrão",
            "coro" => "Refrão",
            "ponte" | "especial" => "Ponte",
            "introdução" => "Intro",
            "interlúdio" => "Interlúdio",
            "instrumental" => "Instrumental",
            "solo" => "Solo",
            "final" if antes != "ataque" => "Final",
            "fim" => "Final",
            "espontâneo" => "Espontâneo",
            // guia de ensaio, falada por gente: "entra cantor", "recomeça toda a música"
            "cantor" if antes == "entra" && perto(i, i + 1, 1.2).is_none_or(|b| b.texto != "especial") => "Verso",
            "recomeça" => "Verso",
            _ => continue,
        };
        if a.certeza < 0.8 {
            continue;
        }
        // "Verso 2" tem número; "Verso, 1, 2, 3, 4" é contagem
        let conta = |j: usize| p.get(j).and_then(|b| numero(&b.texto));
        let n = perto(k, k + 1, 0.5).filter(|b| b.certeza > 0.55).and_then(|b| numero(&b.texto)).filter(|_| perto(k + 1, k + 2, 0.9).is_none_or(|b| numero(&b.texto).is_none()));
        // depois de uma contagem, a parte só entra quando ela acaba
        let mut t = a.ini;
        let mut j = k + 1 + (n.is_some() as usize);
        while p.get(j).is_some_and(|b| numero(&b.texto).is_none() && b.ini - a.fim < 1.6) {
            j += 1;
        }
        if p.get(j).is_some_and(|b| b.ini - a.fim < 3.6) && conta(j).is_some() {
            let ini = j;
            while conta(j + 1) > conta(j) && p[j + 1].ini - p[j].fim < 1.5 {
                j += 1;
            }
            if j - ini >= 2 {
                t = p[j].ini;
            }
        }
        let nome = match n {
            Some(n) if matches!(base, "Verso" | "Pré-refrão" | "Refrão" | "Ponte") => format!("{base} {n}"),
            _ => base.into(),
        };
        if v.last().is_none_or(|x| t - x.0 > 1.0) {
            v.push((t, nome));
        }
    }
    v
}

#[cfg(test)]
mod teste {
    use super::*;
    fn diz(s: &[(f64, &str)]) -> Vec<(f64, String)> {
        partes(&s.iter().map(|(t, x)| Palavra { ini: *t, fim: t + 0.4, certeza: 1.0, texto: x.to_string() }).collect::<Vec<_>>())
    }
    #[test]
    fn nomes_numeros_e_contagem() {
        let n = |v: &[(f64, &str)]| v.iter().map(|(t, x)| (*t, x.to_string())).collect::<Vec<_>>();
        assert_eq!(diz(&[(9.0, "verso"), (9.5, "dois"), (20.0, "pré"), (20.5, "refrão"), (21.0, "um")]), n(&[(9.0, "Verso 2"), (20.0, "Pré-refrão 1")]));
        assert_eq!(diz(&[(4.0, "verso"), (5.0, "um"), (6.0, "dois"), (7.0, "três"), (8.0, "quatro")]), n(&[(8.0, "Verso")]));
        assert_eq!(diz(&[(1.0, "entra"), (1.5, "cantor"), (2.2, "especial")]), n(&[(2.2, "Ponte")]));
        assert_eq!(diz(&[(1.0, "ataque"), (1.5, "final")]), n(&[]));
    }
    #[test]
    fn zip_com_defeito_nao_derruba() {
        assert!(abre_zip(b"nada", &mut |_, _| Ok(())).is_err());
        assert!(abre_zip(b"PK\x05\x06\0\0\0\0\x05\0\x05\0\xff\xff\xff\xff\xff\xff\xff\x7f\0\0", &mut |_, _| Ok(())).is_err());
    }
    /// Baixa de verdade para MULTITRACK_FALA.
    #[test]
    #[ignore]
    fn instala_de_verdade() {
        instala(&|m| println!("{m}")).unwrap();
        assert!(tem());
    }
}
