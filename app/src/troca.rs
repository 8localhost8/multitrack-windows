//! No Windows, o programa se troca sozinho pela versão nova: baixa, confere, fecha, troca e abre de novo.
//! Quem troca é uma cópia da versão que já funcionava. Se a nova não abrir direito, ela devolve a antiga.

use crate::biblioteca::R;
use crate::{sistema, App};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Os dois do programa. O instalador entra no lugar do `Desinstalar.exe`, se ele existir.
const ARQUIVOS: [&str; 2] = ["Multitrack.exe", "WebView2Loader.dll"];
const INSTALADOR: &str = "Instalar-Multitrack.exe";
const TIRA: &str = "Desinstalar.exe";
const AJUDANTE: &str = "ajudante.exe";
const SOMAS: &str = "SHA256SUMS.txt";
/// onde a versão nova escreve a porta do painel quando a janela e a rede já respondem
const SINAL: &str = "MULTITRACK_SINAL";
const SEM_JANELA: u32 = 0x0800_0000;

/// (arquivo do programa, pasta de trabalho ao lado dele). No mesmo disco a troca é um passo só.
fn lugares() -> R<(PathBuf, PathBuf)> {
    let eu = std::env::current_exe().map_err(|e| e.to_string())?;
    let d = eu.parent().ok_or("Não achei a pasta do programa")?.join("atualizacao");
    Ok((eu, d))
}
fn soma(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}
fn esperada<'a>(somas: &'a str, nome: &str) -> Option<&'a str> {
    somas.lines().find_map(|l| {
        let (h, a) = l.trim().split_once(char::is_whitespace)?;
        (a.trim().trim_start_matches('*') == nome && h.len() == 64).then_some(h)
    })
}

/// Baixa e confere tudo antes de mexer em qualquer coisa. O erro é o código que `sistema::acabou` traduz.
pub fn prepara() -> Result<(), i32> {
    let (eu, d) = lugares().map_err(|_| 13)?;
    if d.join(AJUDANTE).exists() && std::fs::remove_file(d.join(AJUDANTE)).is_err() {
        return Err(16);
    }
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("nova")).map_err(|_| 20)?;
    let r = (|| {
        let somas = String::from_utf8(sistema::pega(SOMAS, 64 << 10, 60).map_err(|_| 11)?).map_err(|_| 12)?;
        for a in [ARQUIVOS[0], ARQUIVOS[1], INSTALADOR] {
            let b = sistema::pega(a, 250 << 20, 1800).map_err(|_| 11)?;
            if !esperada(&somas, a).is_some_and(|h| h.eq_ignore_ascii_case(&soma(&b))) {
                return Err(12);
            }
            if a == ARQUIVOS[0] && std::fs::read(&eu).is_ok_and(|x| x == b) {
                return Err(10);
            }
            poe(&d.join("nova").join(a), &b).map_err(|_| 15)?;
        }
        // a volta: o programa de agora, guardado antes de qualquer troca
        std::fs::create_dir_all(d.join("antes")).map_err(|_| 18)?;
        copia(&eu, &d.join("antes").join(ARQUIVOS[0])).map_err(|_| 18)?;
        copia(&eu, &d.join(AJUDANTE)).map_err(|_| 18)?;
        let dll = eu.with_file_name(ARQUIVOS[1]);
        copia(&dll, &d.join("antes").join(ARQUIVOS[1])).map_err(|_| 18)?;
        copia(&dll, &d.join(ARQUIVOS[1])).map_err(|_| 18)
    })();
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&d);
    }
    r
}
fn poe(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(p)?;
    f.write_all(b)?;
    f.sync_all()
}
fn copia(de: &Path, para: &Path) -> std::io::Result<()> {
    poe(para, &std::fs::read(de)?)
}

/// Abre o ajudante. Ele espera este programa fechar: a entrada dele se fecha junto, seja como for que este acabe.
pub fn entrega(a: &App, versao: &str) -> Result<(), i32> {
    let (eu, d) = lugares().map_err(|_| 13)?;
    let f = Command::new(d.join(AJUDANTE)).arg("--troca").arg(&eu).arg(versao).arg(a.arq(sistema::FALHOU_AQUI)).current_dir(std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(SEM_JANELA).spawn().map_err(|_| 13)?;
    // solto de propósito: só pode fechar quando o programa sair
    std::mem::forget(f);
    Ok(())
}

/// Chamado antes de tudo em `main`: neste modo não abre janela nem som.
pub fn se_pediram() {
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() == 5 && a[1] == "--troca" {
        let _ = std::io::stdin().read_to_end(&mut vec![]);
        troca(Path::new(&a[2]), &a[3].to_string_lossy(), Path::new(&a[4]));
        std::process::exit(0);
    }
}
/// Insiste: o antivírus ou o programa que está saindo podem segurar o arquivo por uns segundos.
fn insiste(mut f: impl FnMut() -> std::io::Result<()>) -> bool {
    (0..60).any(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(500));
        }
        f().is_ok()
    })
}
/// Copia ao lado e troca num passo só: nunca fica um programa pela metade.
fn instala(de: &Path, para: &Path) -> bool {
    let lado = para.with_extension("novo");
    let ok = insiste(|| {
        copia(de, &lado)?;
        std::fs::rename(&lado, para)
    });
    if !ok {
        let _ = std::fs::remove_file(&lado);
    }
    ok
}
fn abre(eu: &Path, sinal: Option<&Path>) -> Option<Child> {
    let mut c = Command::new(eu);
    c.current_dir(eu.parent()?).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).env_remove(SINAL);
    if let Some(s) = sinal {
        c.env(SINAL, s);
    }
    let mut f = None;
    insiste(|| {
        f = Some(c.spawn()?);
        Ok(())
    });
    f
}
fn troca(eu: &Path, versao: &str, falhou: &Path) {
    let Some(pasta) = eu.parent() else { return };
    let d = pasta.join("atualizacao");
    // o programa pode ter outro nome; a biblioteca não
    let onde = |a: &str| if a == ARQUIVOS[0] { eu.to_path_buf() } else { pasta.join(a) };
    let sinal = d.join("sinal");
    let trocou = ARQUIVOS.iter().rev().all(|a| instala(&d.join("nova").join(a), &onde(a)));
    if trocou {
        if let Some(mut f) = abre(eu, Some(&sinal)) {
            if abriu(&mut f, &sinal, versao) {
                let tira = pasta.join(TIRA);
                if tira.exists() && instala(&d.join("nova").join(INSTALADOR), &tira) && !crate::rede::de_teste() {
                    registra(versao);
                }
                return;
            }
            let _ = f.kill();
            let _ = f.wait();
        }
        // só a versão que chegou a ser tentada fica marcada
        let _ = std::fs::write(falhou, versao);
    }
    for a in ARQUIVOS {
        instala(&d.join("antes").join(a), &onde(a));
    }
    abre(eu, None);
}
/// Abriu direito: a janela e o painel responderam, e continuou de pé por alguns segundos.
fn abriu(f: &mut Child, sinal: &Path, versao: &str) -> bool {
    let ini = Instant::now();
    let mut bom: Option<Instant> = None;
    while ini.elapsed() < Duration::from_secs(240) {
        if let Ok(Some(c)) = f.try_wait() {
            return bom.is_some() && c.success(); // já tinha aberto, e a pessoa fechou
        }
        match bom {
            Some(b) if b.elapsed() >= Duration::from_secs(8) => return true,
            None => {
                let porta = std::fs::read_to_string(sinal).ok().and_then(|p| p.trim().parse().ok());
                bom = porta.filter(|p| responde(*p, versao)).map(|_| Instant::now());
            }
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}
pub fn responde(porta: u16, versao: &str) -> bool {
    let pede = || -> std::io::Result<bool> {
        let mut s = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], porta).into(), Duration::from_secs(2))?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        write!(s, "GET /versao HTTP/1.1\r\nHost: 127.0.0.1:{porta}\r\n\r\n")?;
        // o painel deixa a conexão aberta: para assim que a resposta estiver completa
        let (mut t, mut b) = (vec![], [0; 1024]);
        let fim = format!("\r\n\r\n{versao}");
        while t.len() < 8192 && !t.ends_with(fim.as_bytes()) {
            match s.read(&mut b)? {
                0 => return Ok(false),
                n => t.extend_from_slice(&b[..n]),
            }
        }
        Ok(t.starts_with(b"HTTP/1.1 200") && t.ends_with(fim.as_bytes()))
    };
    pede().unwrap_or(false)
}
/// A versão que aparece em Configurações > Aplicativos. Se não der, só o número de lá fica velho.
fn registra(versao: &str) {
    let reg = std::env::var_os("SystemRoot").map_or("reg.exe".into(), |r| PathBuf::from(r).join("System32").join("reg.exe"));
    let _ = Command::new(reg).args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Multitrack", "/v", "DisplayVersion", "/t", "REG_SZ", "/d", versao, "/f"]).creation_flags(SEM_JANELA).status();
}

/// Na versão que acabou de abrir: avisa o ajudante que está tudo de pé e, quando ele terminar, limpa a pasta.
pub fn avisa(a: std::sync::Arc<App>) {
    let sinal = std::env::var_os(SINAL).map(PathBuf::from);
    std::env::remove_var(SINAL); // não vai para quem este programa abrir
    std::thread::spawn(move || {
        if let Some(s) = sinal {
            while !a.rede.on() {
                std::thread::sleep(Duration::from_millis(200));
            }
            let porta = *a.rede.porta.lock().unwrap();
            // escrito pela janela: prova que ela também responde
            if let Some(j) = a.janela.get() {
                let _ = j.run_on_main_thread(move || drop(std::fs::write(s, porta.to_string())));
            }
        }
        let Ok((_, d)) = lugares() else { return };
        for _ in 0..60 {
            {
                // com a trava na mão, uma atualização nova não começa no meio da limpeza
                let g = a.atualizacao.lock().unwrap();
                if !d.exists() || matches!(g.fase, "baixando" | "instalando") {
                    return;
                }
                let aj = d.join(AJUDANTE);
                if (!aj.exists() || std::fs::remove_file(&aj).is_ok()) && std::fs::remove_dir_all(&d).is_ok() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

#[cfg(test)]
mod teste {
    use super::*;

    #[test]
    fn acha_a_soma_certa() {
        let h = soma(b"abc");
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let t = format!("{h}  Multitrack.exe\n{h} *WebView2Loader.dll\ncurto  Outro.exe\n");
        assert!(ARQUIVOS.iter().all(|a| esperada(&t, a) == Some(&h[..])));
        assert_eq!((esperada(&t, "Outro.exe"), esperada(&t, INSTALADOR)), (None, None));
    }
    #[test]
    fn troca_num_passo_so() {
        let (c, _) = crate::explorador::teste::casa("troca");
        let (de, para) = (c.0.join("nova.exe"), c.0.join("Multitrack.exe"));
        std::fs::write(&de, "nova").unwrap();
        std::fs::write(&para, "antiga").unwrap();
        assert!(instala(&de, &para));
        assert_eq!(std::fs::read(&para).unwrap(), b"nova");
        assert!(de.exists() && !c.0.join("Multitrack.novo").exists());
    }
    /// Usa a internet: confere que o GitHub entrega e que as somas batem.
    #[test]
    #[ignore]
    fn baixa_do_github() {
        let somas = String::from_utf8(sistema::pega(SOMAS, 64 << 10, 60).unwrap()).unwrap();
        for a in [ARQUIVOS[0], ARQUIVOS[1], INSTALADOR] {
            assert_eq!(esperada(&somas, a).unwrap(), soma(&sistema::pega(a, 250 << 20, 600).unwrap()), "{a}");
        }
    }
}
