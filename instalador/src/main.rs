//! Instala ou desinstala o Multitrack na conta de quem usa, sem pedir senha de administrador.
//! Baixa a versão mais nova do GitHub, confere os arquivos, instala o WebView2 se faltar e cria os atalhos.
//! Quando aberto como `Desinstalar*.exe` ou com `--desinstalar`, tira só o aplicativo (preserva `Documentos\Multitrack` e o WebView2).
//! `--quieto` não mostra janela.
#![windows_subsystem = "windows"]

use sha2::{Digest, Sha256};
use std::ffi::{c_void, OsString};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, INVALID_HANDLE_VALUE, LPARAM, S_FALSE, S_OK, WPARAM};
use windows_sys::Win32::Networking::WinInet::*;
use windows_sys::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows_sys::Win32::Security::WinTrust::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Programs, SHGetKnownFolderPath};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

type R<T> = Result<T, String>;

const DE_PADRAO: &str = "https://github.com/8localhost8/multitrack-windows/releases/latest/download/";
const WEBVIEW: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const ARQUIVOS: [&str; 2] = ["Multitrack.exe", "WebView2Loader.dll"];
const TIRA: &str = "Desinstalar.exe";
const CHAVE_PADRAO: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Multitrack";
#[cfg(not(feature = "teste_local"))]
const CACHE_TAURI: &str = "br.multitrack.app";
const MAX_BYTES_SOMAS: u64 = 64 * 1024;
const MAX_BYTES_BINARIO: u64 = 250 * 1024 * 1024;
const ICONE_PRINCIPAL: *const u16 = 32512 as *const u16;

#[derive(Clone, Debug)]
enum Desfecho {
    Instalado,
    Desinstalado(PathBuf),
    JaNaoEstavaInstalado,
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn w_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

fn eh_https(url: &str) -> bool {
    url.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

fn nome_eh_desinstalador() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .is_some_and(|n| n.starts_with("desinstalar"))
}

fn url_base() -> String {
    #[cfg(feature = "teste_local")]
    if let Ok(mut b) = std::env::var("MULTITRACK_URL_BASE") {
        if !b.ends_with('/') {
            b.push('/');
        }
        return b;
    }
    DE_PADRAO.into()
}

fn chave_registro() -> String {
    #[cfg(feature = "teste_local")]
    if let Ok(c) = std::env::var("MULTITRACK_CHAVE_REGISTRO") {
        return c;
    }
    CHAVE_PADRAO.into()
}

fn pasta() -> R<PathBuf> {
    #[cfg(feature = "teste_local")]
    if let Some(p) = std::env::var_os("MULTITRACK_INSTALA_EM") {
        return Ok(p.into());
    }
    let local = std::env::var_os("LOCALAPPDATA").ok_or("Não achei a pasta de programas do Windows.")?;
    Ok(PathBuf::from(local).join("Programs").join("Multitrack"))
}

fn pasta_cache_app() -> Option<PathBuf> {
    #[cfg(feature = "teste_local")]
    {
        return std::env::var_os("MULTITRACK_CACHE_EM").map(PathBuf::from);
    }
    #[cfg(not(feature = "teste_local"))]
    {
        std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join(CACHE_TAURI))
    }
}

/// Remove sobras antigas `multitrack-uninst-*.exe` em `%TEMP%` que já não estejam abertas.
fn limpa_sobras_temp() {
    let Ok(entradas) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for item in entradas.flatten() {
        let nome = item.file_name();
        let s = nome.to_string_lossy();
        if s.starts_with("multitrack-uninst-") && s.ends_with(".exe") {
            let _ = std::fs::remove_file(item.path());
        }
    }
}

/// Cria uma pasta temporária nova e exclusiva com `create_dir` para evitar colisão ou symlink prévio.
fn cria_pasta_temp_exclusiva() -> R<PathBuf> {
    let base = std::env::temp_dir();
    let pid = std::process::id();
    for tentativa in 0..64u32 {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let candidato = base.join(format!("multitrack-instala-{pid}-{nanos}-{tentativa}"));
        match std::fs::create_dir(&candidato) {
            Ok(()) => return Ok(candidato),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Não consegui criar pasta temporária: {e}")),
        }
    }
    Err("Não consegui reservar uma pasta temporária exclusiva.".into())
}

struct FechaInternet(*mut c_void);
impl Drop for FechaInternet {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: handle válido retornado pelo WinINet
            unsafe {
                InternetCloseHandle(self.0);
            }
        }
    }
}

fn url_efetiva(req: *mut c_void) -> Option<String> {
    let mut bytes: u32 = 0;
    // SAFETY: primeira chamada descobre o tamanho em bytes da URL final após redirecionamentos
    unsafe {
        InternetQueryOptionW(req, INTERNET_OPTION_URL, std::ptr::null_mut(), &mut bytes);
    }
    if bytes == 0 || bytes > 32 * 1024 {
        return None;
    }
    let mut buf = vec![0u16; (bytes as usize / 2) + 2];
    let mut tam = (buf.len() * 2) as u32;
    // SAFETY: buffer UTF-16 dimensionado para `tam` bytes
    let ok = unsafe { InternetQueryOptionW(req, INTERNET_OPTION_URL, buf.as_mut_ptr().cast(), &mut tam) != 0 };
    if !ok {
        return None;
    }
    let fim = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..fim]))
}

/// Baixa um arquivo usando a pilha nativa do Windows (WinINet + Schannel),
/// valida protocolo HTTPS, limite de tamanho e devolve o SHA-256 calculado em stream.
fn baixa_e_soma(url: &str, para: &Path, max_bytes: u64, progresso: &dyn Fn(u64, Option<u64>)) -> R<String> {
    #[cfg(not(feature = "teste_local"))]
    if !eh_https(url) {
        return Err("Endereço de download inseguro recusado.".into());
    }

    let agente = w(concat!("Multitrack-Instalador/", env!("CARGO_PKG_VERSION")));
    // SAFETY: ponteiro UTF-16 terminado em zero
    let sessao = FechaInternet(unsafe { InternetOpenW(agente.as_ptr(), INTERNET_OPEN_TYPE_PRECONFIG, std::ptr::null(), std::ptr::null(), 0) });
    if sessao.0.is_null() {
        return Err("Não consegui iniciar a conexão de rede do Windows.".into());
    }

    let timeout_ms: u32 = 30_000;
    // SAFETY: opção DWORD válida no handle da sessão
    unsafe {
        let p = (&timeout_ms as *const u32).cast();
        let tam = std::mem::size_of::<u32>() as u32;
        InternetSetOptionW(sessao.0, INTERNET_OPTION_CONNECT_TIMEOUT, p, tam);
        InternetSetOptionW(sessao.0, INTERNET_OPTION_SEND_TIMEOUT, p, tam);
        InternetSetOptionW(sessao.0, INTERNET_OPTION_RECEIVE_TIMEOUT, p, tam);
    }

    let mut flags = INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE;
    if eh_https(url) {
        flags |= INTERNET_FLAG_SECURE;
    }
    let url_w = w(url);
    // SAFETY: handle de sessão aberto e URL terminada em zero
    let req = FechaInternet(unsafe { InternetOpenUrlW(sessao.0, url_w.as_ptr(), std::ptr::null(), 0, flags, 0) });
    if req.0.is_null() {
        return Err("Não consegui baixar. Confira a internet e tente de novo.".into());
    }

    #[cfg(not(feature = "teste_local"))]
    if !url_efetiva(req.0).is_some_and(|u| eh_https(&u)) {
        return Err("O redirecionamento saiu de HTTPS e foi recusado por segurança.".into());
    }
    #[cfg(feature = "teste_local")]
    let _ = url_efetiva(req.0);

    let mut status: u32 = 0;
    let mut tam = std::mem::size_of::<u32>() as u32;
    let mut idx: u32 = 0;
    // SAFETY: buffer u32 alinhado para HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER
    let ok_status = unsafe {
        HttpQueryInfoW(
            req.0,
            HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER,
            (&mut status as *mut u32).cast(),
            &mut tam,
            &mut idx,
        ) != 0
    };
    if !ok_status || !(200..300).contains(&status) {
        return Err(format!("O servidor respondeu com erro ({status}). Tente de novo em alguns minutos."));
    }

    let mut texto_tam = [0u16; 32];
    let mut bytes_tam = (texto_tam.len() * 2) as u32;
    let mut idx_tam: u32 = 0;
    // SAFETY: buffer UTF-16 com tamanho em bytes informado em `bytes_tam`
    let total = unsafe {
        if HttpQueryInfoW(req.0, HTTP_QUERY_CONTENT_LENGTH, texto_tam.as_mut_ptr().cast(), &mut bytes_tam, &mut idx_tam) != 0 {
            let fim = texto_tam.iter().position(|&c| c == 0).unwrap_or(texto_tam.len());
            String::from_utf16_lossy(&texto_tam[..fim]).trim().parse::<u64>().ok().filter(|&n| n > 0)
        } else {
            None
        }
    };
    if total.is_some_and(|t| t > max_bytes) {
        return Err("O arquivo anunciado pelo servidor excede o tamanho permitido.".into());
    }

    let mut arq = File::create(para).map_err(|_| "Não consegui gravar o arquivo temporário.".to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut baixado: u64 = 0;
    let mut ultimo_aviso = Instant::now() - Duration::from_secs(1);

    loop {
        let mut lidos: u32 = 0;
        // SAFETY: buffer válido de `buf.len()` bytes e ponteiro `lidos`
        let ok = unsafe { InternetReadFile(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut lidos) != 0 };
        if !ok {
            return Err("A conexão caiu no meio do download. Tente de novo.".into());
        }
        if lidos == 0 {
            break;
        }
        baixado += lidos as u64;
        if baixado > max_bytes {
            return Err("O arquivo baixado excedeu o tamanho máximo esperado.".into());
        }
        let fatia = &buf[..lidos as usize];
        arq.write_all(fatia).map_err(|_| "Faltou espaço para salvar o download.".to_string())?;
        hasher.update(fatia);
        if ultimo_aviso.elapsed() >= Duration::from_millis(60) {
            progresso(baixado, total);
            ultimo_aviso = Instant::now();
        }
    }
    arq.flush().map_err(|_| "Não consegui finalizar o arquivo baixado.".to_string())?;
    progresso(baixado, total);
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Confere assinatura Authenticode válida, cadeia não revogada e titular "Microsoft Corporation".
fn assinatura_valida(caminho: &Path) -> bool {
    let arq_w = w_path(caminho);
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: arq_w.as_ptr(),
        hFile: std::ptr::null_mut(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut dados = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut acao = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: verifica assinatura + cadeia completa, inspeciona o certificado folha e fecha o estado com WTD_STATEACTION_CLOSE
    unsafe {
        let r = WinVerifyTrust(INVALID_HANDLE_VALUE as HWND, &mut acao, (&mut dados as *mut WINTRUST_DATA).cast());
        let mut eh_microsoft = false;
        if r == 0 && !dados.hWVTStateData.is_null() {
            let prov = WTHelperProvDataFromStateData(dados.hWVTStateData);
            if !prov.is_null() {
                let signer = WTHelperGetProvSignerFromChain(prov, 0, 0, 0);
                if !signer.is_null() && (*signer).csCertChain > 0 && !(*signer).pasCertChain.is_null() {
                    let cert = (*(*signer).pasCertChain).pCert;
                    if !cert.is_null() {
                        let mut nome = [0u16; 256];
                        let n = CertGetNameStringW(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, std::ptr::null(), nome.as_mut_ptr(), nome.len() as u32);
                        if n > 1 {
                            let texto = String::from_utf16_lossy(&nome[..(n as usize - 1)]);
                            eh_microsoft = texto.contains("Microsoft Corporation");
                        }
                    }
                }
            }
        }
        dados.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(INVALID_HANDLE_VALUE as HWND, &mut acao, (&mut dados as *mut WINTRUST_DATA).cast());
        r == 0 && eh_microsoft
    }
}

fn tem_webview() -> bool {
    let k = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    [
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\WOW6432Node\{k}")),
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\{k}")),
        (HKEY_CURRENT_USER, format!(r"Software\{k}")),
    ]
    .iter()
    .any(|(raiz, c)| {
        let (mut b, mut n) = ([0u16; 64], 128u32);
        // SAFETY: textos terminados em zero e `n` é o tamanho de `b` em bytes
        let r = unsafe { RegGetValueW(*raiz, w(c).as_ptr(), w("pv").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr().cast(), &mut n) };
        r == ERROR_SUCCESS && b[0] != 0 && !String::from_utf16_lossy(&b).starts_with("0.0.0.0")
    })
}

// ---------- atalhos .lnk via COM nativo (IShellLinkW + IPersistFile)

const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const IID_ISHELL_LINK_W: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_IPERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

#[repr(C)]
struct IUnknownVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct IShellLinkWVtbl {
    base: IUnknownVtbl,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
    get_id_list: usize,
    set_id_list: usize,
    get_description: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    set_description: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_working_directory: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    set_working_directory: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_arguments: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> i32,
    set_arguments: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_hotkey: unsafe extern "system" fn(*mut c_void, *mut u16) -> i32,
    set_hotkey: unsafe extern "system" fn(*mut c_void, u16) -> i32,
    get_show_cmd: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
    set_show_cmd: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    get_icon_location: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut i32) -> i32,
    set_icon_location: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
    set_relative_path: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
    resolve: unsafe extern "system" fn(*mut c_void, HWND, u32) -> i32,
    set_path: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
}

#[repr(C)]
struct IPersistFileVtbl {
    base: IUnknownVtbl,
    get_class_id: unsafe extern "system" fn(*mut c_void, *mut GUID) -> i32,
    is_dirty: unsafe extern "system" fn(*mut c_void) -> i32,
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
    save: unsafe extern "system" fn(*mut c_void, *const u16, i32) -> i32,
    save_completed: unsafe extern "system" fn(*mut c_void, *const u16) -> i32,
    get_cur_file: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32,
}

struct ComGuard(bool);
impl ComGuard {
    fn novo() -> R<Self> {
        // SAFETY: inicializa COM na thread atual
        let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self(true))
        } else {
            Err("Não consegui iniciar os serviços do Windows para criar os atalhos.".into())
        }
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balanceia CoInitializeEx bem-sucedido
            unsafe { CoUninitialize() };
        }
    }
}

struct ComPtr(*mut c_void);
impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: ponteiro de interface COM válido com IUnknown no topo da vtable
            unsafe {
                let vtbl = *(self.0 as *mut *const IUnknownVtbl);
                ((*vtbl).release)(self.0);
            }
        }
    }
}

struct CoMemGuard(*mut u16);
impl Drop for CoMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: libera memória alocada por CoTaskMemAlloc/SHGetKnownFolderPath em qualquer saída
            unsafe {
                CoTaskMemFree(self.0.cast());
            }
        }
    }
}

fn pasta_conhecida(id: &GUID) -> R<PathBuf> {
    let mut cru: *mut u16 = std::ptr::null_mut();
    // SAFETY: `SHGetKnownFolderPath` escreve ponteiro liberado pelo `CoMemGuard`
    let hr = unsafe { SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut cru) };
    let guard = CoMemGuard(cru);
    if hr < 0 || guard.0.is_null() {
        return Err("Não achei a pasta de atalhos do Windows.".into());
    }
    // SAFETY: `guard.0` aponta para string UTF-16 terminada em zero alocada pelo Shell
    let os = unsafe {
        let mut tam = 0usize;
        while *guard.0.add(tam) != 0 {
            tam += 1;
        }
        OsString::from_wide(std::slice::from_raw_parts(guard.0, tam))
    };
    Ok(PathBuf::from(os))
}

fn caminhos_atalhos() -> R<Vec<PathBuf>> {
    #[cfg(feature = "teste_local")]
    if let Some(base) = std::env::var_os("MULTITRACK_ATALHOS_EM") {
        let base = PathBuf::from(base);
        let prog = base.join("Programs");
        let desk = base.join("Desktop");
        std::fs::create_dir_all(&prog).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&desk).map_err(|e| e.to_string())?;
        return Ok(vec![prog.join("Multitrack.lnk"), desk.join("Multitrack.lnk")]);
    }
    Ok(vec![
        pasta_conhecida(&FOLDERID_Programs)?.join("Multitrack.lnk"),
        pasta_conhecida(&FOLDERID_Desktop)?.join("Multitrack.lnk"),
    ])
}

fn abre_shell_link() -> R<(ComPtr, ComPtr)> {
    let mut sl_raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: cria instância local de CLSID_ShellLink
    let hr = unsafe { CoCreateInstance(&CLSID_SHELL_LINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_ISHELL_LINK_W, &mut sl_raw) };
    if hr < 0 || sl_raw.is_null() {
        return Err("Não consegui preparar o atalho do Windows.".into());
    }
    let sl = ComPtr(sl_raw);
    let mut pf_raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: consulta IPersistFile no objeto IShellLinkW
    let hr_qi = unsafe {
        let vtbl = *(sl.0 as *mut *const IShellLinkWVtbl);
        ((*vtbl).base.query_interface)(sl.0, &IID_IPERSIST_FILE, &mut pf_raw)
    };
    if hr_qi < 0 || pf_raw.is_null() {
        return Err("Não consegui preparar a gravação do atalho.".into());
    }
    Ok((sl, ComPtr(pf_raw)))
}

fn cria_atalhos(pasta_inst: &Path) -> R<()> {
    let _com = ComGuard::novo()?;
    let alvo = w_path(&pasta_inst.join(ARQUIVOS[0]));
    let dir = w_path(pasta_inst);
    let desc = w("Tocador de multitracks");

    for lnk in caminhos_atalhos()? {
        let (sl, pf) = abre_shell_link()?;
        let lnk_w = w_path(&lnk);
        // SAFETY: chamadas COM em ponteiros válidos com strings UTF-16 terminadas em zero
        unsafe {
            let v_sl = *(sl.0 as *mut *const IShellLinkWVtbl);
            if ((*v_sl).set_path)(sl.0, alvo.as_ptr()) < 0
                || ((*v_sl).set_working_directory)(sl.0, dir.as_ptr()) < 0
                || ((*v_sl).set_icon_location)(sl.0, alvo.as_ptr(), 0) < 0
                || ((*v_sl).set_description)(sl.0, desc.as_ptr()) < 0
            {
                return Err("Não consegui configurar o atalho.".into());
            }
            let v_pf = *(pf.0 as *mut *const IPersistFileVtbl);
            if ((*v_pf).save)(pf.0, lnk_w.as_ptr(), 1) < 0 {
                return Err("Não consegui salvar o atalho no menu Iniciar ou na área de trabalho.".into());
            }
        }
    }
    Ok(())
}

fn mesmo_caminho(a: &Path, b: &Path) -> bool {
    let normaliza = |p: &Path| {
        let base = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        base.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_lowercase()
    };
    normaliza(a) == normaliza(b)
}

fn mesmo_alvo_apos_remover(lido: &Path, pasta_inst: &Path, nome_arq: &str) -> bool {
    match (lido.parent(), lido.file_name()) {
        (Some(pai_lido), Some(arq_lido)) => {
            arq_lido.to_string_lossy().eq_ignore_ascii_case(nome_arq) && mesmo_caminho(pai_lido, pasta_inst)
        }
        _ => mesmo_caminho(lido, &pasta_inst.join(nome_arq)),
    }
}

fn remove_atalhos(pasta_inst: &Path) -> bool {
    let Ok(_com) = ComGuard::novo() else { return false };
    let Ok(atalhos) = caminhos_atalhos() else { return false };
    let mut removeu_algum = false;

    for lnk in atalhos {
        if !lnk.exists() {
            continue;
        }
        let mut aponta = false;
        if let Ok((sl, pf)) = abre_shell_link() {
            let lnk_w = w_path(&lnk);
            let mut buf = [0u16; 520];
            // SAFETY: lê o caminho salvo dentro do `.lnk` com IPersistFile::Load + IShellLinkW::GetPath
            unsafe {
                let v_pf = *(pf.0 as *mut *const IPersistFileVtbl);
                if ((*v_pf).load)(pf.0, lnk_w.as_ptr(), STGM_READ) >= 0 {
                    let v_sl = *(sl.0 as *mut *const IShellLinkWVtbl);
                    if ((*v_sl).get_path)(sl.0, buf.as_mut_ptr(), buf.len() as i32, std::ptr::null_mut(), 0) == S_OK {
                        let fim = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                        let lido = PathBuf::from(OsString::from_wide(&buf[..fim]));
                        aponta = mesmo_alvo_apos_remover(&lido, pasta_inst, ARQUIVOS[0]);
                    }
                }
            }
        }
        if aponta && std::fs::remove_file(&lnk).is_ok() {
            removeu_algum = true;
        }
    }
    removeu_algum
}

// ---------- registro e instalação

fn registra(p: &Path) -> R<()> {
    let chave = w(&chave_registro());
    let poe_texto = |nome: &str, v: String| {
        let v = w(&v);
        // SAFETY: textos terminados em zero e tamanho em bytes
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, chave.as_ptr(), w(nome).as_ptr(), REG_SZ, v.as_ptr().cast(), v.len() as u32 * 2) == ERROR_SUCCESS }
    };
    let poe_numero = |nome: &str, v: u32| {
        // SAFETY: DWORD de 4 bytes
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                chave.as_ptr(),
                w(nome).as_ptr(),
                REG_DWORD,
                (&v as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            ) == ERROR_SUCCESS
        }
    };
    let exe = p.join(ARQUIVOS[0]).display().to_string();
    let desinst = p.join(TIRA).display().to_string();
    let ok = poe_texto("DisplayName", "Multitrack".into())
        & poe_texto("DisplayIcon", exe)
        & poe_texto("DisplayVersion", env!("CARGO_PKG_VERSION").into())
        & poe_texto("Publisher", "8localhost8".into())
        & poe_texto("InstallLocation", p.display().to_string())
        & poe_texto("URLInfoAbout", "https://github.com/8localhost8/multitrack-windows".into())
        & poe_texto("UninstallString", format!("\"{desinst}\""))
        & poe_texto("QuietUninstallString", format!("\"{desinst}\" --quieto"))
        & poe_numero("NoModify", 1)
        & poe_numero("NoRepair", 1);
    ok.then_some(()).ok_or("Não consegui registrar o programa no Windows.".into())
}

fn soma_esperada<'a>(somas: &'a str, nome: &str) -> Option<&'a str> {
    somas.lines().find_map(|linha| {
        let (hash, arq) = linha.trim().split_once(char::is_whitespace)?;
        (arq.trim().trim_start_matches('*') == nome).then_some(hash)
    })
}

fn confere_arquivos_livres(pasta_inst: &Path, inclui_tira: bool) -> R<()> {
    for a in ARQUIVOS {
        let arq = pasta_inst.join(a);
        if arq.exists() && OpenOptions::new().write(true).open(&arq).is_err() {
            return Err("Feche o Multitrack que está aberto e tente de novo.".into());
        }
    }
    if inclui_tira {
        let desinst = pasta_inst.join(TIRA);
        if desinst.exists() && OpenOptions::new().write(true).open(&desinst).is_err() {
            return Err("Feche o desinstalador do Multitrack que está aberto e tente de novo.".into());
        }
    }
    Ok(())
}

fn instala(diz: &dyn Fn(&str), barra: &dyn Fn(Option<u32>)) -> R<Desfecho> {
    limpa_sobras_temp();
    let p = pasta()?;
    confere_arquivos_livres(&p, false)?;
    let base = url_base();
    let tmp = cria_pasta_temp_exclusiva()?;

    let r = (|| {
        barra(None);
        diz("Conferindo a versão mais nova no GitHub...");
        let caminho_somas = tmp.join("SHA256SUMS.txt");
        baixa_e_soma(&format!("{base}SHA256SUMS.txt"), &caminho_somas, MAX_BYTES_SOMAS, &|_, _| {})?;
        let somas = std::fs::read_to_string(&caminho_somas).map_err(|_| "Não consegui ler a lista de conferência.".to_string())?;

        for a in ARQUIVOS {
            let esperada = soma_esperada(&somas, a)
                .ok_or_else(|| format!("Faltou o código de conferência de {a} na versão publicada."))?
                .to_lowercase();
            let eh_principal = a == ARQUIVOS[0];
            if eh_principal {
                diz("Baixando o Multitrack...");
            } else {
                barra(None);
                diz("Baixando componentes...");
            }
            let soma = baixa_e_soma(&format!("{base}{a}"), &tmp.join(a), MAX_BYTES_BINARIO, &|baixado, total| {
                if !eh_principal {
                    return;
                }
                let mb_b = baixado as f64 / 1_048_576.0;
                if let Some(t) = total {
                    let pct = ((baixado.saturating_mul(100)) / t).min(100) as u32;
                    let mb_t = t as f64 / 1_048_576.0;
                    barra(Some(pct));
                    diz(&format!("Baixando o Multitrack... {pct}% ({mb_b:.1} de {mb_t:.1} MB)"));
                } else {
                    barra(None);
                    diz(&format!("Baixando o Multitrack... {mb_b:.1} MB"));
                }
            })?;
            if soma != esperada {
                return Err(format!("O arquivo {a} chegou diferente do original. Nada foi instalado. Tente de novo."));
            }
        }

        if !tem_webview() {
            barra(None);
            diz("Baixando o WebView2 da Microsoft...");
            let instalador_wv = tmp.join("MicrosoftEdgeWebview2Setup.exe");
            baixa_e_soma(WEBVIEW, &instalador_wv, MAX_BYTES_BINARIO, &|_, _| {})?;
            if !assinatura_valida(&instalador_wv) {
                return Err("O instalador do WebView2 não veio assinado pela Microsoft.".into());
            }
            diz("Instalando o WebView2 da Microsoft. Pode levar alguns minutos...");
            let _ = Command::new(&instalador_wv).args(["/silent", "/install"]).status();
            if !tem_webview() {
                return Err("Não consegui instalar o WebView2. Baixe pelo site da Microsoft e abra este instalador de novo.".into());
            }
        }

        barra(None);
        diz("Instalando e criando os atalhos...");
        std::fs::create_dir_all(&p).map_err(|_| "Não consegui criar a pasta de instalação do Multitrack.".to_string())?;
        let eu = std::env::current_exe().map_err(|_| "Não consegui localizar o executável do instalador.".to_string())?;
        let destino_tira = p.join(TIRA);
        let mesmo_arquivo = mesmo_caminho(&eu, &destino_tira);
        confere_arquivos_livres(&p, !mesmo_arquivo)?;

        for a in ARQUIVOS {
            std::fs::copy(tmp.join(a), p.join(a)).map_err(|_| "Feche o Multitrack que está aberto e tente de novo.".to_string())?;
        }
        if !mesmo_arquivo {
            std::fs::copy(&eu, &destino_tira).map_err(|_| "Feche o desinstalador do Multitrack que está aberto e tente de novo.".to_string())?;
        }
        registra(&p)?;
        cria_atalhos(&p)?;
        Ok(Desfecho::Instalado)
    })();

    let _ = std::fs::remove_dir_all(&tmp);
    r
}

fn agenda_auto_remocao(pasta_inst: &Path) {
    let desinst = pasta_inst.join(TIRA);
    let Ok(eu) = std::env::current_exe() else { return };
    let rodando_de_dentro = eu.parent().is_some_and(|d| mesmo_caminho(d, pasta_inst));

    if !rodando_de_dentro {
        let _ = std::fs::remove_file(&desinst);
        let _ = std::fs::remove_dir(pasta_inst);
        return;
    }

    let pid = std::process::id();
    let copia_temp = std::env::temp_dir().join(format!("multitrack-uninst-{pid}.exe"));
    if std::fs::copy(&eu, &copia_temp).is_ok() {
        let _ = Command::new(&copia_temp)
            .arg("--desinstalar-interno")
            .arg(pid.to_string())
            .arg(pasta_inst)
            .current_dir(std::env::temp_dir())
            .spawn();
    }
}

fn limpa_interno(pid_pai: Option<u32>, pasta_inst: &Path) {
    if let Some(pid) = pid_pai {
        // SAFETY: aguarda o processo pai do desinstalador encerrar antes de apagar `Desinstalar.exe`
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
            if !h.is_null() {
                WaitForSingleObject(h, 15_000);
                CloseHandle(h);
            }
        }
    }
    let desinst = pasta_inst.join(TIRA);
    for _ in 0..25 {
        if !desinst.exists() || std::fs::remove_file(&desinst).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_dir(pasta_inst);
    limpa_sobras_temp();
}

/// Remove apenas o aplicativo Multitrack, o cache da janela, os atalhos e o registro do Windows.
/// Preserva integralmente `Documentos\Multitrack` (músicas e repertórios) e o WebView2 do sistema.
fn desinstala(diz: &dyn Fn(&str)) -> R<Desfecho> {
    limpa_sobras_temp();
    diz("Tirando o aplicativo Multitrack...");
    let p = pasta()?;
    confere_arquivos_livres(&p, false)?;

    let mut achou_algo = p.exists();
    for a in ARQUIVOS {
        let arq = p.join(a);
        if arq.exists() {
            achou_algo = true;
            std::fs::remove_file(&arq).map_err(|_| "Feche o Multitrack que está aberto e tente de novo.".to_string())?;
        }
    }

    if remove_atalhos(&p) {
        achou_algo = true;
    }

    if let Some(cache) = pasta_cache_app() {
        if cache.exists() {
            achou_algo = true;
            let _ = std::fs::remove_dir_all(&cache);
        }
    }

    let chave = w(&chave_registro());
    // SAFETY: chave terminada em zero
    let reg_apagado = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, chave.as_ptr()) == ERROR_SUCCESS };
    if reg_apagado {
        achou_algo = true;
    }

    if achou_algo {
        Ok(Desfecho::Desinstalado(p))
    } else {
        Ok(Desfecho::JaNaoEstavaInstalado)
    }
}

// ---------- interface gráfica nativa (TaskDialogIndirect)

static JANELA: AtomicIsize = AtomicIsize::new(0);
static TIRANDO: AtomicBool = AtomicBool::new(false);
static ANDANDO: AtomicBool = AtomicBool::new(false);
static EM_MARQUEE: AtomicBool = AtomicBool::new(true);
static ABRE: AtomicBool = AtomicBool::new(false);
static FIM: Mutex<Option<R<Desfecho>>> = Mutex::new(None);
const FAZ: i32 = 100;

fn manda(msg: i32, a: WPARAM, b: LPARAM) {
    let j = JANELA.load(SeqCst);
    if j != 0 {
        // SAFETY: janela viva enquanto `JANELA != 0` (zerado em `TDN_DESTROYED` e ao sair de `TaskDialogIndirect`)
        unsafe {
            SendMessageW(j as HWND, msg as u32, a, b);
        }
    }
}

fn escreve(t: &str) {
    let t = w(t);
    manda(TDM_SET_ELEMENT_TEXT, TDE_CONTENT as usize, t.as_ptr() as isize);
}

fn ajusta_barra(pct: Option<u32>) {
    match pct {
        Some(p) => {
            if EM_MARQUEE.swap(false, SeqCst) {
                manda(TDM_SET_PROGRESS_BAR_MARQUEE, 0, 0);
                manda(TDM_SET_MARQUEE_PROGRESS_BAR, 0, 0);
                manda(TDM_SET_PROGRESS_BAR_RANGE, 0, (100usize << 16) as isize);
            }
            manda(TDM_SET_PROGRESS_BAR_POS, p.min(100) as usize, 0);
        }
        None => {
            if !EM_MARQUEE.swap(true, SeqCst) {
                manda(TDM_SET_MARQUEE_PROGRESS_BAR, 1, 0);
            }
            manda(TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0);
        }
    }
}

unsafe extern "system" fn ouve(j: HWND, aviso: u32, a: WPARAM, _: LPARAM, _: isize) -> i32 {
    std::panic::catch_unwind(|| {
        if aviso == TDN_CREATED as u32 {
            JANELA.store(j as isize, SeqCst);
        } else if aviso == TDN_DESTROYED as u32 {
            JANELA.store(0, SeqCst);
        } else if aviso == TDN_BUTTON_CLICKED as u32 {
            if ANDANDO.load(SeqCst) {
                return 1;
            }
            if a as i32 == FAZ {
                ANDANDO.store(true, SeqCst);
                EM_MARQUEE.store(true, SeqCst);
                manda(TDM_ENABLE_BUTTON, FAZ as usize, 0);
                manda(TDM_ENABLE_BUTTON, IDCANCEL as usize, 0);
                manda(TDM_SET_PROGRESS_BAR_MARQUEE, 1, 0);
                std::thread::spawn(|| {
                    let res = std::panic::catch_unwind(|| {
                        if TIRANDO.load(SeqCst) {
                            desinstala(&escreve)
                        } else {
                            instala(&escreve, &ajusta_barra)
                        }
                    })
                    .unwrap_or_else(|_| Err("Erro interno inesperado.".into()));
                    *FIM.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
                    ANDANDO.store(false, SeqCst);
                    manda(TDM_CLICK_BUTTON, IDCANCEL as usize, 0);
                });
                return 1;
            }
        }
        0
    })
    .unwrap_or(0)
}

fn janela(titulo: &str, texto: &str, botao: Option<&str>) -> i32 {
    JANELA.store(0, SeqCst);
    let (cab, titulo, texto, botao) = (w("Multitrack"), w(titulo), w(texto), botao.map(w));
    let b = botao.as_ref().map(|b| TASKDIALOG_BUTTON { nButtonID: FAZ, pszButtonText: b.as_ptr() });
    let mut saiu = 0;
    // SAFETY: textos vivem durante toda a chamada modal de TaskDialogIndirect
    unsafe {
        let mut c: TASKDIALOGCONFIG = std::mem::zeroed();
        c.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
        c.hInstance = GetModuleHandleW(std::ptr::null());
        c.pszWindowTitle = cab.as_ptr();
        c.pszMainInstruction = titulo.as_ptr();
        c.pszContent = texto.as_ptr();
        c.Anonymous1.pszMainIcon = ICONE_PRINCIPAL;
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
    JANELA.store(0, SeqCst);
    saiu
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(pos) = args.iter().position(|a| a == "--desinstalar-interno") {
        match (args.get(pos + 1), args.get(pos + 2)) {
            (Some(pid_str), Some(alvo)) => {
                limpa_interno(pid_str.parse::<u32>().ok(), Path::new(alvo));
            }
            (Some(alvo), None) => {
                limpa_interno(None, Path::new(alvo));
            }
            _ => {}
        }
        return;
    }

    let tira = nome_eh_desinstalador() || args.iter().any(|a| a == "--desinstalar");
    TIRANDO.store(tira, SeqCst);
    if args.iter().any(|a| a == "--quieto") {
        let r = if tira { desinstala(&|_| {}) } else { instala(&|_| {}, &|_| {}) };
        match r {
            Ok(Desfecho::Desinstalado(pasta_remover)) => {
                agenda_auto_remocao(&pasta_remover);
                std::process::exit(0);
            }
            Ok(Desfecho::Instalado | Desfecho::JaNaoEstavaInstalado) => std::process::exit(0),
            Err(m) => {
                let _ = std::fs::write(std::env::temp_dir().join("multitrack-instala.txt"), m);
                std::process::exit(1);
            }
        }
    }

    if tira {
        janela(
            "Desinstalar o Multitrack?",
            "Remove apenas o aplicativo Multitrack, os atalhos e o registro do Windows. Suas músicas e repertórios em Documentos\\Multitrack e o WebView2 do Windows não são apagados.",
            Some("Desinstalar"),
        );
    } else {
        janela(
            "Instalar o Multitrack",
            "Vou baixar a versão mais nova do GitHub e o que mais faltar no seu Windows. Não precisa de senha de administrador.",
            Some("Instalar"),
        );
    }

    let Some(r) = FIM.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    match r {
        Err(m) => {
            janela("Não deu certo", &m, None);
        }
        Ok(Desfecho::Desinstalado(pasta_remover)) => {
            janela(
                "Multitrack desinstalado",
                "O aplicativo foi removido. Suas músicas e repertórios continuam em Documentos\\Multitrack.",
                None,
            );
            agenda_auto_remocao(&pasta_remover);
        }
        Ok(Desfecho::JaNaoEstavaInstalado) => {
            janela(
                "Multitrack já não está instalado",
                "Nenhum arquivo do aplicativo foi encontrado neste computador. Suas músicas em Documentos\\Multitrack continuam intactas.",
                None,
            );
        }
        Ok(Desfecho::Instalado) => {
            ABRE.store(true, SeqCst);
            if janela("Multitrack instalado", "Ele está no menu Iniciar e na área de trabalho.", Some("Abrir agora")) == FAZ {
                if let Ok(p) = pasta() {
                    let _ = Command::new(p.join(ARQUIVOS[0])).current_dir(&p).spawn();
                }
            }
        }
    }
}
