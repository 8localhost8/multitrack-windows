//! Instala o Multitrack: baixa a versão mais nova do GitHub, confere os arquivos, põe o WebView2
//! se faltar e cria os atalhos. Tudo na conta de quem usa, sem pedir senha de administrador.
//! `--desinstalar` tira tudo, menos as músicas. `--quieto` não mostra janela.
#![windows_subsystem = "windows"]

use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type R<T> = Result<T, String>;
const DE: &str = "https://github.com/8localhost8/multitrack-windows/releases/latest/download/";
const WEBVIEW: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const ARQUIVOS: [&str; 2] = ["Multitrack.exe", "WebView2Loader.dll"];
const TIRA: &str = "Desinstalar.exe";
const CHAVE: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Multitrack";
const SEM_JANELA: u32 = 0x0800_0000;

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn pasta() -> R<PathBuf> {
    if let Some(p) = std::env::var_os("MULTITRACK_INSTALA_EM") {
        return Ok(p.into());
    }
    Ok(PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Não achei a pasta de programas do Windows")?).join("Programs").join("Multitrack"))
}
/// Programa do próprio Windows, pelo caminho inteiro.
fn sistema(p: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into())).join("System32").join(p)
}

fn baixa(url: &str, para: &Path) -> R<()> {
    let s = Command::new(sistema("curl.exe"))
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--retry", "3", "--connect-timeout", "20", "-o"])
        .arg(para)
        .arg(url)
        .creation_flags(SEM_JANELA)
        .status()
        .map_err(|_| "Este Windows não tem o curl. Atualize o Windows 10 ou 11.")?;
    s.success().then_some(()).ok_or("Não consegui baixar. Confira a internet e tente de novo.".into())
}

fn tem_webview() -> bool {
    let k = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    [(HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\WOW6432Node\{k}")), (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\{k}")), (HKEY_CURRENT_USER, format!(r"Software\{k}"))].iter().any(|(raiz, c)| {
        let (mut b, mut n) = ([0u16; 64], 128u32);
        // SAFETY: os textos terminam em zero e `n` é o tamanho de `b` em bytes
        let r = unsafe { RegGetValueW(*raiz, w(c).as_ptr(), w("pv").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr().cast(), &mut n) };
        r == ERROR_SUCCESS && b[0] != 0 && !String::from_utf16_lossy(&b).starts_with("0.0.0.0")
    })
}

fn powershell(script: &str, env: &[(&str, &Path)]) -> R<()> {
    let mut c = Command::new(sistema(r"WindowsPowerShell\v1.0\powershell.exe"));
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]).creation_flags(SEM_JANELA);
    for (k, v) in env {
        c.env(k, v);
    }
    c.status().ok().filter(|s| s.success()).map(|_| ()).ok_or("Não consegui mexer nos atalhos".into())
}

fn registra(p: &Path) -> R<()> {
    let poe = |nome: &str, v: String| {
        let v = w(&v);
        // SAFETY: textos terminados em zero e tamanho em bytes
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(CHAVE).as_ptr(), w(nome).as_ptr(), REG_SZ, v.as_ptr().cast(), v.len() as u32 * 2) == ERROR_SUCCESS }
    };
    let exe = p.join(ARQUIVOS[0]).display().to_string();
    let ok = poe("DisplayName", "Multitrack".into())
        & poe("DisplayIcon", exe)
        & poe("DisplayVersion", env!("CARGO_PKG_VERSION").into())
        & poe("Publisher", "8localhost8".into())
        & poe("InstallLocation", p.display().to_string())
        & poe("URLInfoAbout", "https://github.com/8localhost8/multitrack-windows".into())
        & poe("UninstallString", format!("\"{}\" --desinstalar", p.join(TIRA).display()));
    ok.then_some(()).ok_or("Não consegui registrar o programa no Windows".into())
}

fn instala(diz: &dyn Fn(&str)) -> R<()> {
    let p = pasta()?;
    let tmp = std::env::temp_dir().join(format!("multitrack-instala-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let r = (|| {
        diz("Baixando o Multitrack...");
        baixa(&format!("{DE}SHA256SUMS.txt"), &tmp.join("somas"))?;
        let somas = std::fs::read_to_string(tmp.join("somas")).map_err(|e| e.to_string())?;
        for a in ARQUIVOS {
            baixa(&format!("{DE}{a}"), &tmp.join(a))?;
            let b = std::fs::read(tmp.join(a)).map_err(|e| e.to_string())?;
            let soma: String = Sha256::digest(&b).iter().map(|x| format!("{x:02x}")).collect();
            let certa = somas.lines().find_map(|l| l.split_once(char::is_whitespace).filter(|x| x.1.trim().trim_start_matches('*') == a).map(|x| x.0.to_lowercase()));
            if certa.as_deref() != Some(soma.as_str()) {
                return Err("O arquivo chegou diferente do original. Nada foi instalado. Tente de novo.".into());
            }
        }
        if !tem_webview() {
            diz("Instalando o WebView2, da Microsoft. Pode levar alguns minutos...");
            let i = tmp.join("MicrosoftEdgeWebview2Setup.exe");
            baixa(WEBVIEW, &i)?;
            let _ = Command::new(&i).args(["/silent", "/install"]).creation_flags(SEM_JANELA).status();
            if !tem_webview() {
                return Err("Não consegui instalar o WebView2. Baixe pelo site da Microsoft e abra este instalador de novo.".into());
            }
        }
        diz("Instalando...");
        std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
        for a in ARQUIVOS {
            std::fs::copy(tmp.join(a), p.join(a)).map_err(|_| "Feche o Multitrack que está aberto e tente de novo.")?;
        }
        let eu = std::env::current_exe().map_err(|e| e.to_string())?;
        if eu != p.join(TIRA) {
            std::fs::copy(eu, p.join(TIRA)).map_err(|e| e.to_string())?;
        }
        registra(&p)?;
        powershell(
            "$ErrorActionPreference='Stop';$s=New-Object -ComObject WScript.Shell;foreach($d in 'Programs','Desktop'){$l=$s.CreateShortcut((Join-Path ([Environment]::GetFolderPath($d)) 'Multitrack.lnk'));$l.TargetPath=Join-Path $env:MT_PASTA 'Multitrack.exe';$l.WorkingDirectory=$env:MT_PASTA;$l.Save()}",
            &[("MT_PASTA", &p)],
        )
    })();
    let _ = std::fs::remove_dir_all(&tmp); // pasta provisória criada aqui
    r
}

fn desinstala(diz: &dyn Fn(&str)) -> R<()> {
    diz("Tirando o Multitrack...");
    let p = pasta()?;
    for a in ARQUIVOS {
        if p.join(a).exists() {
            std::fs::remove_file(p.join(a)).map_err(|_| "Feche o Multitrack que está aberto e tente de novo.")?;
        }
    }
    // só tira atalhos que apontam para esta instalação
    let _ = powershell(
        "$s=New-Object -ComObject WScript.Shell;foreach($d in 'Programs','Desktop'){$f=Join-Path ([Environment]::GetFolderPath($d)) 'Multitrack.lnk';if((Test-Path -LiteralPath $f) -and $s.CreateShortcut($f).TargetPath -eq (Join-Path $env:MT_PASTA 'Multitrack.exe')){Remove-Item -LiteralPath $f}}",
        &[("MT_PASTA", &p)],
    );
    // SAFETY: texto terminado em zero
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w(CHAVE).as_ptr()) };
    // o Windows não deixa apagar um programa aberto: outro apaga assim que este fechar
    let _ = Command::new(sistema(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", "Start-Sleep 3;Remove-Item -LiteralPath $env:MT_TIRA;if(-not (Get-ChildItem -LiteralPath $env:MT_PASTA -Force)){Remove-Item -LiteralPath $env:MT_PASTA}"])
        .env("MT_TIRA", p.join(TIRA))
        .env("MT_PASTA", &p)
        .current_dir(std::env::temp_dir())
        .creation_flags(SEM_JANELA)
        .spawn();
    Ok(())
}

// ---------- janela
static JANELA: AtomicIsize = AtomicIsize::new(0);
static TIRANDO: AtomicBool = AtomicBool::new(false);
static ANDANDO: AtomicBool = AtomicBool::new(false);
static FIM: Mutex<Option<R<()>>> = Mutex::new(None);
const FAZ: i32 = 100;

fn manda(msg: i32, a: WPARAM, b: LPARAM) {
    // SAFETY: a janela existe enquanto a tarefa anda, porque ela não fecha antes do fim
    unsafe { SendMessageW(JANELA.load(SeqCst) as HWND, msg as u32, a, b) };
}
fn escreve(t: &str) {
    let t = w(t);
    manda(TDM_SET_ELEMENT_TEXT, TDE_CONTENT as usize, t.as_ptr() as isize);
}

unsafe extern "system" fn ouve(j: HWND, aviso: u32, a: WPARAM, _: LPARAM, _: isize) -> i32 {
    if aviso == TDN_CREATED as u32 {
        JANELA.store(j as isize, SeqCst);
    }
    if aviso == TDN_BUTTON_CLICKED as u32 {
        if ANDANDO.load(SeqCst) {
            return 1; // no meio não fecha
        }
        if a as i32 == FAZ {
            ANDANDO.store(true, SeqCst);
            manda(TDM_ENABLE_BUTTON, FAZ as usize, 0);
            manda(TDM_ENABLE_BUTTON, IDCANCEL as usize, 0);
            manda(TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0);
            std::thread::spawn(|| {
                let r = if TIRANDO.load(SeqCst) { desinstala(&escreve) } else { instala(&escreve) };
                *FIM.lock().unwrap() = Some(r);
                ANDANDO.store(false, SeqCst);
                manda(TDM_CLICK_BUTTON, IDCANCEL as usize, 0);
            });
            return 1;
        }
    }
    0
}

fn janela(titulo: &str, texto: &str, botao: Option<&str>) -> i32 {
    let (cab, titulo, texto, botao) = (w("Multitrack"), w(titulo), w(texto), botao.map(w));
    let b = botao.as_ref().map(|b| TASKDIALOG_BUTTON { nButtonID: FAZ, pszButtonText: b.as_ptr() });
    let mut saiu = 0;
    // SAFETY: os textos vivem até a janela fechar; campos zerados valem "nada"
    unsafe {
        let mut c: TASKDIALOGCONFIG = std::mem::zeroed();
        c.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        c.hInstance = GetModuleHandleW(std::ptr::null());
        c.pszWindowTitle = cab.as_ptr();
        c.pszMainInstruction = titulo.as_ptr();
        c.pszContent = texto.as_ptr();
        c.Anonymous1.pszMainIcon = 1 as *const u16; // ícone do programa
        c.dwCommonButtons = TDCBF_CLOSE_BUTTON;
        if let Some(b) = &b {
            c.dwCommonButtons = TDCBF_CANCEL_BUTTON;
            (c.cButtons, c.pButtons, c.nDefaultButton) = (1, b, FAZ);
            if ABRE.load(SeqCst) {
                c.dwCommonButtons = TDCBF_CLOSE_BUTTON;
            } else {
                c.dwFlags = TDF_SHOW_MARQUEE_PROGRESS_BAR;
                c.pfCallback = Some(ouve);
            }
        }
        TaskDialogIndirect(&c, &mut saiu, std::ptr::null_mut(), std::ptr::null_mut());
    }
    saiu
}
static ABRE: AtomicBool = AtomicBool::new(false);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tira = args.iter().any(|a| a == "--desinstalar");
    TIRANDO.store(tira, SeqCst);
    if args.iter().any(|a| a == "--quieto") {
        let r = if tira { desinstala(&|_| {}) } else { instala(&|_| {}) };
        if let Err(m) = &r {
            let _ = std::fs::write(std::env::temp_dir().join("multitrack-instala.txt"), m);
        }
        std::process::exit(r.is_err() as i32);
    }
    if tira {
        janela("Desinstalar o Multitrack?", "Suas músicas em Documentos\\Multitrack não são apagadas.", Some("Desinstalar"));
    } else {
        janela("Instalar o Multitrack", "Vou baixar a versão mais nova do GitHub e o que mais faltar no seu Windows. Não precisa de senha de administrador.", Some("Instalar"));
    }
    let Some(r) = FIM.lock().unwrap().take() else { return };
    match r {
        Err(m) => {
            janela("Não deu certo", &m, None);
        }
        Ok(()) if tira => {
            janela("Multitrack desinstalado", "Suas músicas continuam em Documentos\\Multitrack.", None);
        }
        Ok(()) => {
            ABRE.store(true, SeqCst);
            if janela("Multitrack instalado", "Ele está no menu Iniciar e na área de trabalho.", Some("Abrir agora")) == FAZ {
                if let Ok(p) = pasta() {
                    let _ = Command::new(p.join(ARQUIVOS[0])).current_dir(&p).spawn();
                }
            }
        }
    }
}
