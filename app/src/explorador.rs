//! Pastas do computador vistas de outro aparelho: só nomes de pastas, áudios e zips, e só dentro dos lugares conhecidos.

use crate::biblioteca::{e_audio, R};
use crate::projeto::sem_acento;
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MUITOS: usize = 500;
const ESPERA: Duration = Duration::from_secs(5);
const LENTO: &str = "Esse disco está demorando para responder. Tente de novo.";
const FORA: &str = "Essa pasta não pode ser aberta por aqui";

#[derive(Clone, Debug)]
pub struct Lugar {
    pub nome: String,
    pub caminho: PathBuf,
}

/// Onde a música escolhida pode estar.
#[derive(Clone, Default)]
pub struct Lugares {
    pub fixos: Vec<Lugar>,
    /// também os discos e pendrives do momento
    pub discos: bool,
    /// mostra também os PDF
    pub pdf: bool,
}

#[derive(Serialize, Debug)]
pub struct Item {
    pub nome: String,
    pub caminho: String,
    pub tipo: &'static str,
    /// áudios direto dentro da pasta; `null` = o disco é lento e não deu tempo de contar
    pub audios: Option<usize>,
    pub bytes: u64,
}
#[derive(Serialize, Debug)]
pub struct Pasta {
    pub caminho: String,
    pub nome: String,
    pub acima: Option<String>,
    pub padrao: bool,
    pub itens: Vec<Item>,
    pub cortado: bool,
}

/// Leituras em andamento, uma por lugar. Pendrive travado prende só a thread dele.
#[derive(Default)]
pub struct Leituras {
    presas: Mutex<HashSet<PathBuf>>,
    soltou: Condvar,
}
struct Presa(Arc<Leituras>, PathBuf);
impl Drop for Presa {
    fn drop(&mut self) {
        self.0.presas.lock().unwrap().remove(&self.1);
        self.0.soltou.notify_all();
    }
}
impl Leituras {
    pub fn com_prazo<T: Send + 'static>(self: &Arc<Self>, lugar: &Path, prazo: Duration, f: impl FnOnce() -> R<T> + Send + 'static) -> R<T> {
        let fim = Instant::now() + prazo;
        let (mut g, _) = self.soltou.wait_timeout_while(self.presas.lock().unwrap(), prazo, |p| p.contains(lugar)).unwrap();
        if !g.insert(lugar.into()) {
            return Err(LENTO.into());
        }
        drop(g);
        let presa = Presa(self.clone(), lugar.into());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = f();
            drop(presa);
            let _ = tx.send(r);
        });
        rx.recv_timeout(fim.saturating_duration_since(Instant::now())).unwrap_or(Err(LENTO.into()))
    }
}

impl Lugares {
    /// Os fixos e os discos montados agora. Não encosta nos discos.
    pub fn todos(&self) -> Vec<Lugar> {
        let mut v = self.fixos.clone();
        if self.discos {
            v.extend(discos());
        }
        v
    }
}

#[cfg(windows)]
pub fn discos() -> Vec<Lugar> {
    let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u8).filter(|i| n >> i & 1 == 1).map(|i| (b'A' + i) as char).map(|c| Lugar { nome: format!("Disco {c}:"), caminho: format!("{c}:\\").into() }).collect()
}
#[cfg(not(windows))]
pub fn discos() -> Vec<Lugar> {
    let eu = std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_default();
    let mut casas = vec![PathBuf::from("/mnt")];
    if !eu.is_empty() && !eu.contains('/') {
        casas.splice(0..0, [Path::new("/media").join(&eu), Path::new("/run/media").join(&eu)]);
    }
    let mut v = vec![];
    for c in casas {
        // o tipo vem da própria pasta de cima: um pendrive travado não é tocado aqui
        for x in std::fs::read_dir(c).into_iter().flatten().flatten().filter(|x| x.file_type().is_ok_and(|t| t.is_dir())) {
            let nome = x.file_name().to_string_lossy().to_string();
            if !nome.starts_with('.') {
                v.push(Lugar { nome, caminho: x.path() });
            }
        }
    }
    v.sort_by(|a, b| natural(&a.nome, &b.nome));
    v
}

fn erro(x: std::io::Error) -> String {
    match x.kind() {
        std::io::ErrorKind::NotFound => "Essa pasta não existe mais. O pendrive saiu?".into(),
        std::io::ErrorKind::PermissionDenied => "O computador não deixa abrir essa pasta".into(),
        _ => format!("Não consegui ler essa pasta: {x}"),
    }
}

fn nome_oculto(n: &str) -> bool {
    n.starts_with('.') || matches!(n, "lost+found" | "__MACOSX" | "AppData" | "ProgramData" | "$RECYCLE.BIN" | "System Volume Information")
}
#[cfg(windows)]
fn marcado_oculto(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x2 != 0
}
#[cfg(not(windows))]
fn marcado_oculto(_: &std::fs::Metadata) -> bool {
    false
}

/// O que dá para saber só pelo texto, antes de encostar no disco (abrir `\\servidor` já faria o Windows se apresentar lá).
fn pelo_texto(lugares: &[Lugar], texto: &str) -> R<Lugar> {
    let p = Path::new(texto);
    if texto.starts_with("\\\\") || texto.starts_with("//") || texto.contains('\0') || !p.is_absolute() {
        return Err(FORA.into());
    }
    let l = lugares.iter().filter(|l| p.starts_with(&l.caminho)).max_by_key(|l| l.caminho.as_os_str().len()).ok_or(FORA)?;
    let resto = p.strip_prefix(&l.caminho).map_err(|_| FORA)?;
    let limpo = |c: Component| matches!(c, Component::Normal(n) if !nome_oculto(&n.to_string_lossy()) && !(cfg!(windows) && n.to_string_lossy().contains(':')));
    if texto.split(['/', '\\']).any(|x| x == "..") || !resto.components().all(limpo) {
        return Err(FORA.into());
    }
    Ok(l.clone())
}

/// Nome que não é UTF-8 (zip antigo do Windows) chega da tela com "\u{fffd}" no lugar das letras: acha o verdadeiro
/// em cada pasta do caminho. Se dois nomes ficam iguais, não adivinha.
fn nome_estranho(lugar: &Path, p: &Path) -> Option<PathBuf> {
    let resto = p.strip_prefix(lugar).ok().filter(|r| r.to_string_lossy().contains('\u{fffd}'))?;
    let mut q = lugar.to_path_buf();
    for c in resto.components() {
        let n = c.as_os_str().to_string_lossy();
        if !n.contains('\u{fffd}') || q.join(c).symlink_metadata().is_ok() {
            q.push(c);
            continue;
        }
        let mut v = std::fs::read_dir(&q).ok()?.flatten().filter(|x| x.file_name().to_string_lossy() == n);
        let certo = v.next()?.path();
        if v.next().is_some() {
            return None;
        }
        q = certo;
    }
    Some(q)
}

/// Resolve links e confere que o destino está num lugar, sem nada oculto no meio.
/// Devolve o lugar e o caminho com o nome que a pessoa conhece (sem `\\?\`).
fn no_disco(lugares: &[Lugar], primeiro: &Lugar, p: &Path) -> R<(Lugar, PathBuf)> {
    let certo = p.canonicalize().or_else(|x| nome_estranho(&primeiro.caminho, p).ok_or(x)?.canonicalize()).map_err(erro)?;
    // o lugar mais provável antes: assim não se encosta num pendrive travado à toa
    let mut v: Vec<&Lugar> = lugares.iter().collect();
    v.sort_by_key(|l| (l.caminho != primeiro.caminho, std::cmp::Reverse(l.caminho.as_os_str().len())));
    for l in v {
        let Some(resto) = l.caminho.canonicalize().ok().and_then(|c| certo.strip_prefix(c).ok().map(Path::to_path_buf)) else { continue };
        let mut q = l.caminho.clone();
        for c in resto.components() {
            q.push(c);
            if nome_oculto(&c.as_os_str().to_string_lossy()) || q.symlink_metadata().is_ok_and(|m| marcado_oculto(&m)) {
                return Err(FORA.into());
            }
        }
        return Ok((l.clone(), q));
    }
    Err(FORA.into())
}

/// Confere um caminho que veio da rede e devolve o verdadeiro.
pub fn confere(leituras: &Arc<Leituras>, lugares: &Lugares, texto: &str) -> R<PathBuf> {
    let todos = lugares.todos();
    let l = pelo_texto(&todos, texto)?;
    let p = PathBuf::from(texto);
    leituras.com_prazo(&l.caminho.clone(), ESPERA, move || no_disco(&todos, &l, &p).map(|x| x.1))
}

/// As músicas dentro das pastas escolhidas, sem seguir links. Para de contar quando passa de `limite`.
pub fn musicas(leituras: &Arc<Leituras>, lugares: &Lugares, caminhos: &[String], limite: usize) -> R<Vec<(PathBuf, Vec<PathBuf>)>> {
    let mut v: Vec<(PathBuf, Vec<PathBuf>)> = vec![];
    for c in caminhos {
        let p = confere(leituras, lugares, c)?;
        let l = pelo_texto(&lugares.todos(), &p.to_string_lossy())?;
        let achou = leituras.com_prazo(&l.caminho, ESPERA * 3, move || {
            if crate::compacto::e_zip(&p) && p.is_file() {
                return Ok(vec![(p, vec![])]); // aberto depois, na vez dele
            }
            let p = if p.is_file() { p.parent().ok_or(FORA)?.to_path_buf() } else { p };
            let mut v = vec![];
            crate::biblioteca::procura(&p, 3, false, limite, &mut v);
            if v.is_empty() { Err(format!("Não achei áudios em \"{}\"", nome_de(&p))) } else { Ok(v) }
        })?;
        for x in achou {
            if !v.iter().any(|y| y.0 == x.0) {
                v.push(x);
            }
        }
        if v.len() > limite {
            return Err(format!("São mais de {limite} músicas. Escolha menos pastas por vez."));
        }
    }
    Ok(v)
}

fn nome_de(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().to_string(), |n| n.to_string_lossy().to_string())
}

/// `""` = a pasta padrão, se houver; `"/"` = os lugares.
pub fn pastas(leituras: &Arc<Leituras>, lugares: &Lugares, caminho: &str, padrao: &str) -> R<Pasta> {
    if caminho.is_empty() && !padrao.is_empty() {
        // a pasta padrão pode estar num pendrive que saiu: aí começa pelos lugares
        if let Ok(p) = abre(leituras, lugares, padrao, padrao) {
            return Ok(p);
        }
    }
    if caminho.is_empty() || caminho == "/" {
        let fixos = lugares.fixos.clone();
        let mut itens = leituras.com_prazo(Path::new(""), ESPERA, move || Ok(fixos.into_iter().filter(|l| l.caminho.is_dir()).collect::<Vec<_>>()))?;
        if lugares.discos {
            itens.extend(discos());
        }
        let itens = itens.into_iter().map(|l| Item { nome: l.nome, caminho: l.caminho.to_string_lossy().into(), tipo: "lugar", audios: None, bytes: 0 }).collect();
        return Ok(Pasta { caminho: "".into(), nome: "Computador".into(), acima: None, padrao: false, itens, cortado: false });
    }
    abre(leituras, lugares, caminho, padrao)
}

fn abre(leituras: &Arc<Leituras>, lugares: &Lugares, caminho: &str, padrao: &str) -> R<Pasta> {
    let todos = lugares.todos();
    let l = pelo_texto(&todos, caminho)?;
    let (p, padrao, pdf) = (PathBuf::from(caminho), PathBuf::from(padrao), lugares.pdf);
    leituras.com_prazo(&l.caminho.clone(), ESPERA, move || {
        let (l, p) = no_disco(&todos, &l, &p)?;
        if !p.is_dir() {
            return Err("Isso não é uma pasta".into());
        }
        let (itens, cortado) = lista(&todos, &l, &p, pdf)?;
        let raiz = p == l.caminho;
        Ok(Pasta {
            nome: if raiz { l.nome } else { nome_de(&p) },
            acima: Some(if raiz { "/".into() } else { p.parent().unwrap_or(&p).to_string_lossy().into() }),
            padrao: p.to_string_lossy() == padrao.to_string_lossy(),
            caminho: p.to_string_lossy().into(),
            itens,
            cortado,
        })
    })
}

fn lista(todos: &[Lugar], l: &Lugar, p: &Path, pdf: bool) -> R<(Vec<Item>, bool)> {
    let ini = Instant::now();
    let mut v = vec![];
    for x in std::fs::read_dir(p).map_err(erro)?.flatten() {
        let nome = x.file_name().to_string_lossy().to_string();
        let Ok(t) = x.file_type() else { continue };
        if nome_oculto(&nome) || (cfg!(windows) && x.metadata().is_ok_and(|m| marcado_oculto(&m))) {
            continue;
        }
        let caminho = x.path();
        let pasta = if t.is_symlink() {
            // link só aparece se o destino também puder ser aberto
            if no_disco(todos, l, &caminho).is_err() {
                continue;
            }
            caminho.is_dir()
        } else {
            t.is_dir()
        };
        let fim = nome.rsplit('.').next().unwrap_or("").to_lowercase();
        let tipo = if pasta {
            "pasta"
        } else if e_audio(&caminho) {
            "audio"
        } else if matches!(fim.as_str(), "zip" | "rar" | "7z") {
            "zip"
        } else if pdf && fim == "pdf" {
            "pdf"
        } else {
            continue;
        };
        v.push((tipo != "pasta", nome, caminho, tipo));
    }
    v.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| natural(&a.1, &b.1)));
    let cortado = v.len() > MUITOS;
    v.truncate(MUITOS);
    let um = |(_, nome, c, tipo): (bool, String, PathBuf, &'static str)| {
        let conta = || std::fs::read_dir(&c).into_iter().flatten().flatten().filter(|x| !x.file_name().to_string_lossy().starts_with('.') && e_audio(&x.path())).count();
        let audios = match tipo {
            "pasta" if ini.elapsed() > ESPERA / 3 => None,
            "pasta" => Some(conta()),
            _ => Some(0),
        };
        let bytes = if tipo == "pasta" { 0 } else { c.metadata().map_or(0, |m| m.len()) };
        Item { nome, caminho: c.to_string_lossy().into(), tipo, audios, bytes }
    };
    Ok((v.into_iter().map(um).collect(), cortado))
}

/// "2 Baixo" antes de "10 Voz", sem ligar para acento nem maiúscula.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    fn pedacos(s: &str) -> Vec<(u8, u128, String)> {
        let mut v: Vec<(bool, String)> = vec![];
        for c in sem_acento(s).chars() {
            let n = c.is_ascii_digit();
            match v.last_mut() {
                Some(x) if x.0 == n => x.1.push(c),
                _ => v.push((n, c.into())),
            }
        }
        v.into_iter().map(|(n, t)| if n { (0, t.parse().unwrap_or(u128::MAX), String::new()) } else { (1, 0, t) }).collect()
    }
    pedacos(a).cmp(&pedacos(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
pub mod teste {
    use super::*;

    /// Pasta de teste com um lugar dentro e outra coisa fora dele. Some no fim.
    pub struct Casa(pub PathBuf);
    impl Drop for Casa {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    pub fn casa(nome: &str) -> (Casa, Lugares) {
        let p = std::env::temp_dir().join(format!("multitrack-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        for d in ["lugar/Música 10", "lugar/Música 2", "lugar/.escondida/x", "fora/segredo"] {
            std::fs::create_dir_all(p.join(d)).unwrap();
        }
        for a in ["lugar/Música 2/01 Baixo.wav", "lugar/Música 2/letra.txt", "lugar/Música 2/pacote.zip", "lugar/.escondida/x/a.wav", "fora/segredo/a.wav"] {
            std::fs::write(p.join(a), b"abc").unwrap();
        }
        let l = Lugares { fixos: vec![Lugar { nome: "Músicas".into(), caminho: p.join("lugar") }], discos: false, pdf: false };
        (Casa(p), l)
    }
    fn liga(de: &Path, para: &Path) -> bool {
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(de, para).is_ok() || std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(para).arg(de).output().is_ok_and(|o| o.status.success());
        #[cfg(not(windows))]
        return std::os::unix::fs::symlink(de, para).is_ok();
    }

    #[test]
    fn navega_pelos_lugares() {
        let (c, l) = casa("navega");
        let e = Arc::new(Leituras::default());
        let r = pastas(&e, &l, "", "").unwrap();
        assert_eq!((r.caminho.as_str(), r.acima, r.itens.len(), r.itens[0].tipo), ("", None, 1, "lugar"));
        let raiz = r.itens[0].caminho.clone();
        let r = pastas(&e, &l, &raiz, "").unwrap();
        assert_eq!((r.nome.as_str(), r.acima.as_deref()), ("Músicas", Some("/")));
        assert_eq!(r.itens.iter().map(|x| (x.nome.as_str(), x.audios)).collect::<Vec<_>>(), [("Música 2", Some(1)), ("Música 10", Some(0))]);
        let m2 = r.itens[0].caminho.clone();
        assert!(!m2.contains("\\\\?"), "{m2}");
        // com pasta padrão, começa nela; "/" ainda mostra os lugares
        let r = pastas(&e, &l, "", &m2).unwrap();
        assert!(r.padrao && r.caminho == m2 && r.acima == Some(raiz));
        assert_eq!(r.itens.iter().map(|x| (x.nome.as_str(), x.tipo, x.bytes)).collect::<Vec<_>>(), [("01 Baixo.wav", "audio", 3), ("pacote.zip", "zip", 3)]);
        assert_eq!(pastas(&e, &l, "/", &m2).unwrap().caminho, "");
        // a pasta padrão sumiu
        assert_eq!(pastas(&e, &l, "", &c.0.join("lugar/sumiu").to_string_lossy()).unwrap().caminho, "");
    }
    #[test]
    fn nada_fora_dos_lugares() {
        let (c, l) = casa("fora");
        let e = Arc::new(Leituras::default());
        let p = |s: &str| c.0.join(s).to_string_lossy().to_string();
        for x in [p("fora"), p("fora/segredo"), p("lugar/../fora"), p("lugar/.escondida"), p("lugar/.escondida/x"), "\\\\servidor\\pasta".into(), "//servidor/pasta".into(), format!("\\\\?\\{}", p("lugar")), "lugar".into(), "..".into(), p("")] {
            assert_eq!(pastas(&e, &l, &x, "").unwrap_err(), FORA, "{x}");
            assert_eq!(musicas(&e, &l, &[x.clone()], 10).unwrap_err(), FORA, "{x}");
        }
        assert!(pastas(&e, &l, &p("lugar/nada"), "").unwrap_err().contains("não existe"));
        assert_eq!(musicas(&e, &l, &[p("lugar")], 10).unwrap().len(), 1);
        assert_eq!(musicas(&e, &l, &[p("lugar/Música 2/01 Baixo.wav"), p("lugar/Música 2")], 10).unwrap().len(), 1);
        std::fs::write(c.0.join("lugar/Música 10/a.mp3"), b"").unwrap();
        assert!(musicas(&e, &l, &[p("lugar")], 1).unwrap_err().contains("mais de 1"));
    }
    #[test]
    fn link_que_sai_e_recusado() {
        let (c, l) = casa("link");
        if !liga(&c.0.join("fora"), &c.0.join("lugar/atalho")) || !liga(&c.0.join("lugar/Música 2"), &c.0.join("lugar/dentro")) {
            panic!("não consegui criar o link de teste");
        }
        let e = Arc::new(Leituras::default());
        let p = |s: &str| c.0.join(s).to_string_lossy().to_string();
        assert_eq!(pastas(&e, &l, &p("lugar/atalho"), "").unwrap_err(), FORA);
        assert_eq!(pastas(&e, &l, &p("lugar/atalho/segredo"), "").unwrap_err(), FORA);
        let r = pastas(&e, &l, &p("lugar"), "").unwrap();
        assert_eq!(r.itens.iter().map(|x| x.nome.as_str()).collect::<Vec<_>>(), ["dentro", "Música 2", "Música 10"]);
        // link que fica dentro abre a pasta verdadeira, e a importação não segue nenhum
        assert_eq!(pastas(&e, &l, &p("lugar/dentro"), "").unwrap().nome, "Música 2");
        assert_eq!(musicas(&e, &l, &[p("lugar")], 10).unwrap().len(), 1);
        #[cfg(windows)]
        for x in ["atalho", "dentro"] {
            let _ = std::fs::remove_dir(c.0.join("lugar").join(x));
        }
    }
    #[test]
    fn nome_que_nao_e_utf8() {
        use std::ffi::OsString;
        #[cfg(windows)]
        let nome = |x: u8| <OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[67, 0xd800 + x as u16, 111]);
        #[cfg(not(windows))]
        let nome = |x: u8| <OsString as std::os::unix::ffi::OsStringExt>::from_vec(vec![67, 0xe0 + x, 111]);
        let (c, l) = casa("estranho");
        let e = Arc::new(Leituras::default());
        let raiz = c.0.join("lugar").join("Música 10");
        std::fs::create_dir_all(raiz.join(nome(1)).join("dentro")).unwrap();
        std::fs::write(raiz.join(nome(1)).join("dentro").join("a.wav"), b"x").unwrap();
        let r = pastas(&e, &l, &raiz.to_string_lossy(), "").unwrap();
        let estranha = r.itens[0].caminho.clone();
        assert!(estranha.contains('\u{fffd}'));
        let r = pastas(&e, &l, &estranha, &estranha).unwrap();
        assert!(r.padrao && r.itens[0].audios == Some(1));
        let v = musicas(&e, &l, &[r.itens[0].caminho.clone()], 10).unwrap();
        assert!(v[0].1[0].is_file());
        // duas que aparecem iguais na tela: não escolhe por conta própria
        std::fs::create_dir_all(raiz.join(nome(2))).unwrap();
        assert!(pastas(&e, &l, &estranha, "").is_err());
    }
    #[test]
    fn disco_travado_nao_segura_os_outros() {
        let e = Arc::new(Leituras::default());
        let (a, b, ms) = (Path::new("a"), Path::new("b"), Duration::from_millis);
        let t = Instant::now();
        assert_eq!(e.com_prazo(a, ms(50), move || Ok(std::thread::sleep(ms(600)))).unwrap_err(), LENTO);
        assert_eq!(e.com_prazo(a, ms(50), || Ok(())).unwrap_err(), LENTO); // ainda preso: nem começa outra
        assert_eq!(e.com_prazo(b, ms(500), || Ok(1)), Ok(1));
        assert!(t.elapsed() < ms(500));
        assert_eq!(e.com_prazo(a, ms(3000), || Ok(2)), Ok(2));
    }
    #[test]
    fn pdf_so_quando_pedem() {
        let (c, l) = casa("pdf");
        std::fs::write(c.0.join("lugar/Pasta.PDF"), b"x").unwrap();
        let e = Arc::new(Leituras::default());
        let ve = |pdf| pastas(&e, &Lugares { pdf, ..l.clone() }, &c.0.join("lugar").to_string_lossy(), "").unwrap().itens.iter().filter(|x| x.tipo == "pdf").count();
        assert_eq!((ve(false), ve(true)), (0, 1));
    }
    #[test]
    fn ordem_natural() {
        let mut v = ["Voz 10", "voz 2", "Água", "Bateria", "1 Click"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["1 Click", "Água", "Bateria", "voz 2", "Voz 10"]);
    }
}
