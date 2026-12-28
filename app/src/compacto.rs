//! Música que chega num zip, rar ou 7z. O arquivo pode vir de qualquer lugar: sai só áudio comum,
//! numa pasta provisória nossa, com limite de tudo e sem encher o disco.
use crate::biblioteca::e_audio;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

type R<T> = Result<T, String>;
pub const CANCELADA: &str = "Importação cancelada";
const TIPOS: [&str; 8] = ["wav", "mp3", "m4a", "aac", "flac", "ogg", "aif", "aiff"];
const PRAZO: Duration = Duration::from_secs(20 * 60);

pub struct Limites {
    pub arquivos: usize,
    pub bytes: u64,
    /// quanto do disco tem que sobrar
    pub sobra: u64,
}
pub const LIMITES: Limites = Limites { arquivos: 300, bytes: 6_000_000_000, sobra: 1_500_000_000 };

/// O programa que abre: o do pacote no Linux, o que já vem no Windows 10 e 11.
fn bsdtar() -> PathBuf {
    if cfg!(windows) { PathBuf::from(std::env::var_os("SystemRoot").unwrap_or(r"C:\Windows".into())).join(r"System32\tar.exe") } else { "/usr/bin/bsdtar".into() }
}
/// Sem ele, a tela manda extrair no computador.
pub fn ligado() -> bool {
    cfg!(test) || bsdtar().exists()
}
pub fn e_zip(p: &Path) -> bool {
    p.extension().is_some_and(|x| ["zip", "rar", "7z"].iter().any(|z| x.eq_ignore_ascii_case(z)))
}
/// O que sobrou de uma queda no meio.
pub fn limpa(raiz: &Path) {
    apaga(&raiz.join("abrindo"));
}
fn apaga(p: &Path) {
    #[cfg(unix)]
    {
        // pasta que veio sem permissão não se deixa apagar
        use std::os::unix::fs::PermissionsExt;
        let mut falta = vec![p.to_path_buf()];
        while let Some(d) = falta.pop() {
            if d.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700));
                falta.extend(std::fs::read_dir(&d).into_iter().flatten().flatten().map(|x| x.path()));
            }
        }
    }
    let _ = std::fs::remove_dir_all(p);
}

/// Pasta provisória com os áudios. Some quando sai de uso, dê certo ou não.
pub struct Aberto {
    casa: PathBuf,
    pub musicas: Vec<(PathBuf, Vec<PathBuf>)>,
}
impl Aberto {
    /// A pasta provisória inteira. O caminho de cada áudio dentro dela é sempre o mesmo para o mesmo zip.
    pub fn casa(&self) -> &Path {
        &self.casa
    }
}
impl Drop for Aberto {
    fn drop(&mut self) {
        apaga(&self.casa);
    }
}

fn comando() -> Command {
    #[cfg(unix)]
    {
        // cada um vira o seguinte sem deixar processo no meio: matar um mata o bsdtar
        let mut c = Command::new("prlimit");
        c.args(["--fsize=3000000000", "--as=1073741824", "--cpu=1200", "nice", "-n", "15", "ionice", "-c", "3"]).arg(bsdtar()).env("LC_ALL", "C.UTF-8");
        c
    }
    #[cfg(not(unix))]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new(bsdtar());
        c.creation_flags(0x0800_4000);
        c
    }
}
/// O que o `prlimit` faz no Linux: limite de memória para um programa que lê arquivo dos outros.
/// Ele também não sobrevive ao Multitrack.
#[cfg(windows)]
pub struct Cerca(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Cerca {
    pub fn nova(f: &mut std::process::Child, bytes: usize) -> R<Cerca> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        // SAFETY: estrutura zerada é válida; o tamanho passado é o dela; `f` está aberto
        let c = unsafe {
            let c = Cerca(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
            let mut l: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY;
            l.JobMemoryLimit = bytes;
            let ok = !c.0.is_null()
                && SetInformationJobObject(c.0, JobObjectExtendedLimitInformation, (&raw const l).cast(), std::mem::size_of_val(&l) as u32) != 0
                && AssignProcessToJobObject(c.0, f.as_raw_handle()) != 0;
            ok.then_some(c)
        };
        // quem já terminou não precisa mais de limite
        if c.is_none() && !matches!(f.try_wait(), Ok(Some(_))) {
            let _ = f.kill();
            let _ = f.wait();
            return Err("O Windows não deixou abrir o arquivo com segurança. Tente de novo.".into());
        }
        Ok(c.unwrap_or(Cerca(std::ptr::null_mut())))
    }
}
#[cfg(windows)]
impl Drop for Cerca {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: identificador nosso, fechado uma vez só
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
        }
    }
}
/// Congela e descongela o programa que está abrindo o arquivo.
#[cfg(unix)]
fn pausa(f: &std::process::Child, sim: bool) {
    extern "C" {
        fn kill(pid: i32, sinal: i32) -> i32;
    }
    // SAFETY: é o nosso filho, ainda não recolhido por wait(): o número não pode ser de outro programa
    unsafe { kill(f.id() as i32, if sim { 19 } else { 18 }) };
}
#[cfg(windows)]
fn pausa(f: &std::process::Child, sim: bool) {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "ntdll")]
    extern "system" {
        fn NtSuspendProcess(h: *mut std::ffi::c_void) -> i32;
        fn NtResumeProcess(h: *mut std::ffi::c_void) -> i32;
    }
    // SAFETY: o identificador é do nosso filho e vale enquanto `f` existir
    unsafe { if sim { NtSuspendProcess(f.as_raw_handle()) } else { NtResumeProcess(f.as_raw_handle()) } };
}
/// Quanto cabe no disco. None = não deu para saber.
#[cfg(unix)]
pub fn livre(p: &Path) -> Option<u64> {
    let o = Command::new("df").args(["-B1", "--output=avail"]).arg(p).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&o.stdout).lines().last()?.trim().parse().ok()
}
#[cfg(windows)]
pub fn livre(p: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
    let mut n = 0u64;
    // SAFETY: texto terminado em zero e um u64 para a resposta
    let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(w.as_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(n)
}
/// Tudo que está na pasta, sem seguir link.
fn tudo(casa: &Path) -> Vec<(PathBuf, std::fs::Metadata)> {
    let (mut v, mut falta) = (vec![], vec![casa.to_path_buf()]);
    while let Some(d) = falta.pop() {
        for x in std::fs::read_dir(&d).into_iter().flatten().flatten().map(|x| x.path()) {
            if let Ok(m) = x.symlink_metadata() {
                if m.is_dir() {
                    falta.push(x.clone());
                }
                v.push((x, m));
            }
        }
    }
    v
}
fn comum(p: &Path, m: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(m) > 1 {
        return false;
    }
    m.is_file() && e_audio(p)
}

pub fn abre(raiz: &Path, zip: &Path, lim: &Limites, parar: &AtomicBool, tocando: &dyn Fn() -> bool, aviso: &dyn Fn(String)) -> R<Aberto> {
    let nome = zip.file_name().unwrap_or_default().to_string_lossy().to_string();
    let tronco = zip.file_stem().filter(|x| *x != "." && *x != "..").ok_or("Arquivo sem nome")?;
    limpa(raiz);
    let mut a = Aberto { casa: raiz.join("abrindo"), musicas: vec![] };
    let e = |e: std::io::Error| format!("Não consegui preparar a pasta: {e}");
    let solto = a.casa.join("solto");
    std::fs::create_dir_all(&solto).map_err(e)?;
    let cheio = || "O disco do computador está quase cheio. Libere espaço e tente de novo.".to_string();
    let cabe = |a_mais: u64| livre(&solto).is_none_or(|l| l > lim.sobra.saturating_add(a_mais));
    if !cabe(0) {
        return Err(cheio());
    }
    aviso(format!("Abrindo {nome}"));
    let mut c = comando();
    // senha errada de propósito: sem isso ele pararia para perguntar
    c.args(["-x", "-o", "-m", "--no-same-permissions", "--passphrase", "-", "--exclude", "._*", "--exclude", "__MACOSX"]);
    for t in TIPOS {
        let t: String = t.chars().map(|c| if c.is_alphabetic() { format!("[{c}{}]", c.to_ascii_uppercase()) } else { c.into() }).collect();
        c.args(["--include", &format!("*.{t}")]);
    }
    let mut f = c.arg("-C").arg(&solto).arg("-f").arg(zip).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|_| "Falta o programa que abre zip (libarchive-tools). Instale o Multitrack de novo.")?;
    #[cfg(windows)]
    let _cerca = Cerca::nova(&mut f, 1 << 30)?;
    let mut fala = f.stderr.take().unwrap();
    let ouve = std::thread::spawn(move || {
        let mut b = vec![];
        let _ = (&mut fala).take(64 << 10).read_to_end(&mut b);
        let _ = std::io::copy(&mut fala, &mut std::io::sink());
        String::from_utf8_lossy(&b).to_string()
    });
    let mut fim = Instant::now() + PRAZO;
    let mut dorme: Option<Instant> = None;
    let r = loop {
        // o som vem primeiro: com música tocando, quem espera é o arquivo
        match (tocando(), dorme) {
            (true, None) => {
                pausa(&f, true);
                dorme = Some(Instant::now());
                aviso(format!("Abrindo {nome}: esperando a música parar"));
            }
            (false, Some(t)) => {
                pausa(&f, false);
                fim += t.elapsed();
                dorme = None;
            }
            _ => {}
        }
        if dorme.is_some() && !parar.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let saiu = f.try_wait().map_err(|e| e.to_string());
        let v = tudo(&solto);
        let (n, bytes) = (v.iter().filter(|x| !x.1.is_dir()).count(), v.iter().filter(|x| x.1.is_file()).map(|x| x.1.len()).sum::<u64>());
        let ruim = if parar.load(Relaxed) {
            Some(CANCELADA.to_string())
        } else if n > lim.arquivos || v.len() > lim.arquivos * 4 {
            Some(format!("{nome} tem arquivos demais. O limite é {} áudios.", lim.arquivos))
        } else if bytes > lim.bytes {
            Some(format!("{nome} é grande demais. O limite é {} GB de áudio.", lim.bytes / 1_000_000_000))
        } else if !cabe(0) {
            Some(cheio())
        } else if Instant::now() > fim {
            Some(format!("{nome} demorou demais para abrir"))
        } else {
            None
        };
        match (ruim, saiu) {
            (Some(m), _) | (_, Err(m)) => {
                let _ = f.kill();
                let _ = f.wait();
                return Err(m);
            }
            (_, Ok(Some(s))) => {
                // convertida, a música ocupa mais ou menos o mesmo tanto outra vez
                if !cabe(bytes) {
                    return Err(cheio());
                }
                break s;
            }
            _ => {}
        }
        aviso(format!("Abrindo {nome}: {n} áudios, {} MB", bytes / 1_000_000));
        std::thread::sleep(Duration::from_millis(250));
    };
    let fala = ouve.join().unwrap_or_default().to_lowercase();
    if ["passphrase", "encrypt", "password"].iter().any(|x| fala.contains(x)) {
        return Err(format!("{nome} tem senha. Tire a senha e tente de novo."));
    }
    // ele reclama de cada tipo de áudio que não achou; o resto é defeito de verdade
    if !r.success() && (r.code() != Some(1) || fala.lines().any(|l| !l.trim().is_empty() && !l.contains("not found in archive") && !l.contains("error exit delayed"))) {
        // o do Windows mais antigo não conhece todos os tipos
        let jeito = if cfg!(windows) { " Se ele abrir normalmente no computador, extraia lá e escolha a pasta que sair." } else { "" };
        return Err(format!("Não consegui abrir {nome}. Ele pode estar com defeito ou incompleto.{jeito}"));
    }
    for (p, m) in tudo(&solto) {
        if !m.is_dir() && !comum(&p, &m) {
            let _ = std::fs::remove_file(&p).or_else(|_| std::fs::remove_dir(&p));
        }
    }
    let acha = |p: &Path| {
        let mut v = vec![];
        crate::biblioteca::procura(p, 4, false, 10, &mut v);
        v
    };
    // "musicas" acima do nome: da_pasta() não sobe dali quando o nome é só "Stems"
    let certa = a.casa.join("musicas").join(tronco);
    std::fs::create_dir_all(a.casa.join("musicas")).map_err(e)?;
    let v = acha(&solto);
    let de = match &v[..] {
        [] => return Err(format!("Não achei áudios em {nome}")),
        [um] => um.0.clone(),
        v if v.len() > 10 => return Err(format!("{nome} tem músicas demais. Separe em arquivos menores.")),
        _ => solto.clone(),
    };
    std::fs::rename(de, &certa).map_err(e)?;
    a.musicas = acha(&certa);
    Ok(a)
}

#[cfg(test)]
pub mod teste {
    use super::*;
    pub fn tem() -> bool {
        bsdtar().exists()
    }
    /// Zip sem compressão, escrito na mão. `modo` é o do Unix (link = 0o120777); `senha` só marca que tem.
    pub fn zip(arqs: &[(&str, &[u8], u32, bool)]) -> Vec<u8> {
        let (mut o, mut fim) = (vec![], vec![]);
        for (nome, d, modo, senha) in arqs {
            let mut crc = !0u32;
            for b in *d {
                crc ^= *b as u32;
                for _ in 0..8 {
                    crc = crc >> 1 ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
                }
            }
            let mut c = vec![20, 0];
            c.extend((0x800u16 | *senha as u16).to_le_bytes());
            c.extend([0; 6]);
            c.extend((!crc).to_le_bytes());
            c.extend((d.len() as u32).to_le_bytes());
            c.extend((d.len() as u32).to_le_bytes());
            c.extend((nome.len() as u16).to_le_bytes());
            c.extend([0, 0]);
            let onde = o.len() as u32;
            o.extend(b"PK\x03\x04");
            o.extend(&c);
            o.extend(nome.as_bytes());
            o.extend(*d);
            fim.extend(b"PK\x01\x02\x14\x03");
            fim.extend(&c);
            fim.extend([0; 6]);
            fim.extend((modo << 16).to_le_bytes());
            fim.extend(onde.to_le_bytes());
            fim.extend(nome.as_bytes());
        }
        let (n, ini) = ((arqs.len() as u16).to_le_bytes(), o.len() as u32);
        o.extend(&fim);
        o.extend(b"PK\x05\x06\0\0\0\0");
        o.extend([n, n].concat());
        o.extend((fim.len() as u32).to_le_bytes());
        o.extend(ini.to_le_bytes());
        o.extend([0, 0]);
        o
    }
    const C: u32 = 0o100644;
    struct Casa(PathBuf);
    impl Drop for Casa {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn casa(n: &str) -> Casa {
        let p = std::env::temp_dir().join(format!("multitrack-zip-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("mt")).unwrap();
        Casa(p)
    }
    fn poe(c: &Casa, nome: &str, d: &[u8]) -> PathBuf {
        std::fs::write(c.0.join(nome), d).unwrap();
        c.0.join(nome)
    }
    fn vai(c: &Casa, z: &Path, l: &Limites) -> R<Aberto> {
        let r = abre(&c.0.join("mt"), z, l, &AtomicBool::new(false), &|| false, &|_| {});
        if r.is_err() {
            assert!(!c.0.join("mt/abrindo").exists(), "sobrou a provisória");
        }
        r
    }
    #[test]
    fn sai_so_audio_e_nada_escapa() {
        if !tem() {
            return;
        }
        let c = casa("so");
        let mut arqs = vec![
            ("Outro nome/Stems/01 Baixo.wav", &b"aaa"[..], C, false), ("Outro nome/Stems/02 Voz.WAV", b"bbbb", C, false),
            ("Outro nome/leia.txt", b"x", C, false), ("Outro nome/Stems/roda.sh", b"x", C, false), ("__MACOSX/Stems/._01 Baixo.wav", b"x", C, false),
        ];
        if cfg!(unix) {
            arqs.push(("Outro nome/Stems/link.wav", b"/etc/passwd", 0o120777, false));
        }
        let z = poe(&c, "Fulano - Rio de Luz.ZIP", &zip(&arqs));
        let a = vai(&c, &z, &LIMITES).unwrap();
        assert_eq!(a.musicas.len(), 1);
        assert_eq!(crate::projeto::da_pasta(&a.musicas[0].0).nome, crate::projeto::da_pasta(Path::new("Fulano - Rio de Luz")).nome);
        assert_eq!(a.musicas[0].1.iter().map(|x| (x.file_name().unwrap().to_str().unwrap(), std::fs::read(x).unwrap().len())).collect::<Vec<_>>(), [("01 Baixo.wav", 3), ("02 Voz.WAV", 4)]);
        drop(a);
        assert!(!c.0.join("mt/abrindo").exists() && z.exists());
        // nome genérico continua sendo o do arquivo
        let z = poe(&c, "Stems.zip", &zip(&[("a.mp3", b"a", C, false)]));
        assert_eq!(crate::projeto::da_pasta(&vai(&c, &z, &LIMITES).unwrap().musicas[0].0).nome, "Stems");
        // duas músicas no mesmo arquivo: cada pasta é uma
        let z = poe(&c, "Culto.zip", &zip(&[("Um/a.wav", b"a", C, false), ("Dois/a.wav", b"a", C, false)]));
        assert_eq!(vai(&c, &z, &LIMITES).unwrap().musicas.len(), 2);
        // caminho que tenta sair
        for (i, n) in ["../fora.wav", "x/../../../fora.wav", "/fora-multitrack.wav", "..\\..\\fora.wav"].iter().enumerate() {
            let z = poe(&c, &format!("mau{i}.zip"), &zip(&[(n, b"a", C, false), ("bom.wav", b"b", C, false)]));
            let r = vai(&c, &z, &LIMITES);
            if let Ok(a) = &r {
                assert!(a.musicas.iter().flat_map(|x| &x.1).all(|x| x.starts_with(c.0.join("mt/abrindo"))));
            }
            drop(r);
            assert!(!c.0.join("fora.wav").exists() && !c.0.join("mt/fora.wav").exists() && !Path::new("/fora-multitrack.wav").exists(), "{n}");
        }
    }
    #[cfg(windows)]
    #[test]
    fn cerca_limita_e_encerra() {
        let ps = |c: &str| Command::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe").args(["-NoProfile", "-Command", c]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let pede = "Start-Sleep 1; $ErrorActionPreference='Stop'; $x = [byte[]]::new(900MB); exit 7";
        let (mut cabe, mut nao) = (ps(pede), ps(pede));
        let _c = (Cerca::nova(&mut cabe, 4 << 30).unwrap(), Cerca::nova(&mut nao, 500 << 20).unwrap());
        assert_eq!(cabe.wait().unwrap().code(), Some(7));
        assert_ne!(nao.wait().unwrap().code(), Some(7));
        let mut f = ps("Start-Sleep 60");
        let ini = Instant::now();
        drop(Cerca::nova(&mut f, 1 << 30).unwrap());
        f.wait().unwrap();
        assert!(ini.elapsed() < Duration::from_secs(20));
    }
    #[test]
    fn recusa_com_motivo_claro() {
        if !tem() {
            return;
        }
        let c = casa("ruim");
        let erro = |nome: &str, d: &[u8], l: &Limites, quer: &str| {
            let m = vai(&c, &poe(&c, nome, d), l).err().unwrap_or_default();
            assert!(m.contains(quer), "{nome}: {m}");
        };
        let bom = zip(&[("a.wav", &[7; 5000], C, false), ("b.wav", &[8; 5000], C, false)]);
        erro("senha.zip", &zip(&[("a.wav", &[1; 50], C, true)]), &LIMITES, "tem senha");
        erro("lixo.zip", b"isto nao e um zip", &LIMITES, "defeito");
        erro("cortado.zip", &bom[..6000], &LIMITES, "defeito");
        erro("texto.zip", &zip(&[("leia.txt", b"x", C, false)]), &LIMITES, "Não achei áudios");
        erro("muitos.zip", &bom, &Limites { arquivos: 1, ..LIMITES }, "arquivos demais");
        erro("grande.zip", &bom, &Limites { bytes: 6000, ..LIMITES }, "grande demais");
        erro("cheio.zip", &bom, &Limites { sobra: u64::MAX / 2, ..LIMITES }, "cheio");
        let z = poe(&c, "para.zip", &bom);
        // tocando: espera; parou: termina; cancelar vale até na espera
        let ini = Instant::now();
        let toca = || ini.elapsed() < Duration::from_millis(1200);
        assert!(abre(&c.0.join("mt"), &z, &LIMITES, &AtomicBool::new(false), &toca, &|_| {}).is_ok() && !toca());
        assert_eq!(abre(&c.0.join("mt"), &z, &LIMITES, &AtomicBool::new(true), &|| true, &|_| {}).err().unwrap(), CANCELADA);
        assert_eq!(abre(&c.0.join("mt"), &z, &LIMITES, &AtomicBool::new(true), &|| false, &|_| {}).err().unwrap(), CANCELADA);
        std::fs::create_dir_all(c.0.join("mt/abrindo/solto")).unwrap();
        limpa(&c.0.join("mt"));
        assert!(!c.0.join("mt/abrindo").exists());
    }
}
