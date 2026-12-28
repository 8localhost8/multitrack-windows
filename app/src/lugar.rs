//! Onde as músicas moram: na pasta do programa ou em outro disco, como um HD externo. Uma cópia só, nunca duas.
//! Os ajustes e os repertórios continuam sempre no computador.

use crate::biblioteca::{grava, lixeira, so_resto, Ficha, PROVISORIA, R};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

pub const SEM_HD: &str = "O HD das músicas não está ligado. Ligue e espere alguns segundos.";
const PAROU: &str = "Parei. As músicas continuam onde estavam.";
/// arquivo que prova que aquela pasta é a nossa, mesmo que o disco volte com outra letra
const MARCA: &str = "multitrack-musicas.json";
/// onde as cópias ficam até a mudança valer
const PALCO: &str = "chegando";
/// marca, na cópia antiga que ainda estava em uso, que ela já mora em outro lugar
const JA_FOI: &str = "ja-mudou";
/// o que precisa sobrar livre no disco de destino
const SOBRA: u64 = 500 << 20;

#[derive(Clone, Serialize, Deserialize)]
struct Fora {
    pasta: PathBuf,
    marca: String,
}
pub struct Casa {
    raiz: PathBuf,
    fora: Mutex<Option<Fora>>,
}

fn marca_de(p: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct M {
        marca: String,
    }
    serde_json::from_slice::<M>(&std::fs::read(p.join(MARCA)).ok()?).ok().map(|m| m.marca)
}

impl Casa {
    pub fn nova(raiz: PathBuf) -> Self {
        let fora = std::fs::read(raiz.join("lugar.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        Self { raiz, fora: Mutex::new(fora) }
    }
    pub fn fora(&self) -> bool {
        self.fora.lock().unwrap().is_some()
    }
    /// A pasta escolhida, esteja o disco ligado ou não.
    pub fn escolhida(&self) -> PathBuf {
        self.fora.lock().unwrap().as_ref().map_or_else(|| self.raiz.clone(), |f| f.pasta.clone())
    }
    /// A pasta onde estão `musicas` e `apagadas`. Com o HD desligado é erro, nunca uma pasta vazia no lugar dela.
    pub fn agora(&self) -> R<PathBuf> {
        let f = self.fora.lock().unwrap().clone();
        match f {
            None => Ok(self.raiz.clone()),
            Some(f) if marca_de(&f.pasta).is_some_and(|m| m == f.marca) => Ok(f.pasta),
            _ => Err(SEM_HD.into()),
        }
    }
    /// O HD pode ter voltado com outra letra ou outro nome. No Linux, também pede ao sistema para ligar o disco.
    pub fn procura(&self) -> bool {
        let Some(f) = self.fora.lock().unwrap().clone() else { return true };
        #[cfg(target_os = "linux")]
        monta(&f.pasta);
        let Some(resto) = no_disco(&f.pasta) else { return self.agora().is_ok() };
        let Some(p) = crate::explorador::discos().into_iter().map(|d| d.caminho.join(&resto)).find(|p| marca_de(p).is_some_and(|m| m == f.marca)) else { return false };
        p == f.pasta || self.usa(&p).is_ok()
    }
    fn usa(&self, p: &Path) -> R<()> {
        let arq = self.raiz.join("lugar.json");
        if p == self.raiz {
            if arq.exists() {
                std::fs::remove_file(arq).map_err(|e| e.to_string())?;
            }
            *self.fora.lock().unwrap() = None;
            return Ok(());
        }
        // a marca que já existe fica: outro computador pode usar o mesmo HD
        let marca = match marca_de(p) {
            Some(m) => m,
            None => {
                let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos());
                let m = format!("{t:x}-{:x}", std::process::id());
                grava(&p.join(MARCA), serde_json::json!({"marca": m, "o que é": "Músicas do Multitrack. Não apague."}).to_string().as_bytes())?;
                m
            }
        };
        let f = Fora { pasta: p.into(), marca };
        grava(&arq, &serde_json::to_vec(&f).map_err(|e| e.to_string())?)?;
        *self.fora.lock().unwrap() = Some(f);
        Ok(())
    }
    /// Apaga as cópias antigas que ainda estavam em uso quando as músicas mudaram, se a nova está lá.
    pub fn sobras(&self) {
        let Ok(casa) = self.agora() else { return };
        if casa == self.raiz {
            return;
        }
        for x in std::fs::read_dir(self.raiz.join("musicas")).into_iter().flatten().flatten().filter(|x| x.path().join(JA_FOI).is_file()) {
            if chegou(&x.path(), &casa.join("musicas").join(x.file_name())) {
                let some = self.raiz.join("musicas").join(format!("{PROVISORIA}{}", x.file_name().to_string_lossy()));
                if std::fs::rename(x.path(), &some).is_ok() {
                    let _ = std::fs::remove_dir_all(some);
                }
            }
        }
    }
    /// Desiste do HD que não está ligado e volta para a pasta do programa, sem levar nada.
    pub fn esquece(&self) -> R<()> {
        for x in std::fs::read_dir(self.raiz.join("musicas")).into_iter().flatten().flatten() {
            let _ = std::fs::remove_file(x.path().join(JA_FOI)); // agora esta é a que vale
        }
        self.usa(&self.raiz)
    }
    /// A pasta que vai guardar as músicas quando a pessoa escolhe `p`.
    pub fn destino(&self, p: &Path) -> R<PathBuf> {
        let igual = |a: &Path, b: &Path| a.canonicalize().is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b));
        if !p.is_dir() {
            return Err("Essa pasta não existe mais. O HD saiu?".into());
        }
        if p.to_string_lossy().starts_with("\\\\") {
            return Err("Escolha uma pasta deste computador ou de um HD ligado nele".into());
        }
        if na_nuvem(p) {
            return Err("Essa pasta vai para a internet, e a música poderia falhar no meio. Escolha outra.".into());
        }
        let d = if igual(p, &self.raiz) || marca_de(p).is_some() { p.to_path_buf() } else { p.join("Multitrack") };
        if igual(&d, &self.raiz) {
            return Ok(self.raiz.clone());
        }
        if [self.raiz.clone(), self.escolhida()].iter().any(|c| c.canonicalize().is_ok_and(|c| p.canonicalize().is_ok_and(|p| p != c && p.starts_with(c)))) {
            return Err("Escolha uma pasta fora da pasta do Multitrack".into());
        }
        Ok(d)
    }
    /// Copia tudo para o disco novo, sem mudar nada do que vale. Pode ser parado no meio.
    pub fn copia(&self, para: &Path, segue: &dyn Fn() -> bool, aviso: &dyn Fn(String)) -> R<Mudanca> {
        let de = self.agora()?;
        if de == para || de.canonicalize().is_ok_and(|a| para.canonicalize().is_ok_and(|b| a == b)) {
            return Err("As músicas já estão nesse lugar".into());
        }
        let sem = |e: std::io::Error| format!("Não consegui gravar nesse lugar: {e}");
        let palco = para.join(PALCO);
        std::fs::create_dir_all(&palco).map_err(sem)?;
        let m = Mudanca { de: de.join("musicas"), para: para.into(), palco: Palco(palco) };
        let _ = std::fs::remove_dir_all(&m.palco.0); // resto de uma mudança interrompida: só cópias
        std::fs::create_dir_all(&m.palco.0).map_err(sem)?;
        let total: u64 = m.vao()?.iter().map(|n| tamanho(&m.de.join(n))).sum();
        if crate::compacto::livre(&m.palco.0).is_some_and(|l| l < total + SOBRA) {
            return Err(format!("Não cabe nesse disco. As músicas ocupam {} GB.", gb(total)));
        }
        let (mut foi, mut disse) = (0u64, u64::MAX);
        m.iguala(&mut |n| {
            foi += n;
            if foi / 50_000_000 != disse {
                disse = foi / 50_000_000;
                aviso(format!("Levando as músicas: {} de {} GB", gb(foi), gb(total)));
            }
            segue()
        })?;
        Ok(m)
    }
    /// Traz o que mudou durante a cópia e passa a usar o lugar novo. Ninguém pode gravar músicas enquanto isso.
    /// Devolve quem veio e quem ficou, porque lá já havia uma com o mesmo nome.
    pub fn troca(&self, m: &Mudanca) -> R<(Vec<String>, Vec<String>)> {
        m.iguala(&mut |_| true)?;
        let vao = m.vao()?;
        let certo = m.para.join("musicas");
        std::fs::create_dir_all(&certo).map_err(|e| e.to_string())?;
        let mut feitas: Vec<&String> = vec![];
        let r = vao.iter().try_for_each(|n| {
            let c = certo.join(n);
            if c.exists() {
                std::fs::remove_dir_all(&c)?; // só sobra, conferida em `vao`
            }
            std::fs::rename(m.palco.0.join(n), c)?;
            feitas.push(n);
            Ok(())
        });
        if let Err(e) = r.map_err(|e: std::io::Error| e.to_string()).and_then(|_| self.usa(&m.para)) {
            for n in feitas {
                let _ = std::fs::rename(certo.join(n), m.palco.0.join(n));
            }
            return Err(format!("Não consegui mudar de lugar: {e}. As músicas continuam onde estavam."));
        }
        let ficam = todas(&m.de)?.into_iter().filter(|n| !vao.contains(n)).collect();
        Ok((vao, ficam))
    }
}

/// Some com as cópias se a mudança não chegar ao fim.
struct Palco(PathBuf);
impl Drop for Palco {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        // só sai se ficou vazia
        let _ = self.0.parent().map(std::fs::remove_dir);
    }
}
pub struct Mudanca {
    de: PathBuf,
    para: PathBuf,
    palco: Palco,
}
impl Mudanca {
    /// As que não existem no destino. A que já existe lá pode ter outras marcações: ninguém escreve por cima.
    fn vao(&self) -> R<Vec<String>> {
        let la = self.para.join("musicas");
        Ok(todas(&self.de)?.into_iter().filter(|n| !la.join(n).exists() || so_resto(&la.join(n)) || la.join(n).join(JA_FOI).is_file()).collect())
    }
    /// Deixa o palco igual à biblioteca. `andou` recebe os bytes e diz se continua.
    fn iguala(&self, andou: &mut dyn FnMut(u64) -> bool) -> R<()> {
        for n in self.vao()? {
            let (de, para) = (self.de.join(&n), self.palco.0.join(&n));
            std::fs::create_dir_all(&para).map_err(|e| e.to_string())?;
            let v = arquivos(&de).map_err(|e| format!("{n}: {e}"))?;
            for (a, t) in &v {
                let vai = para.join(a);
                // o áudio nunca muda depois de pronto; o resto é pequeno e vai sempre
                if a.ends_with(".pcm") && vai.metadata().is_ok_and(|m| m.len() == *t) {
                    continue;
                }
                copia(&de.join(a), &vai, *t, andou).map_err(|e| if e == PAROU { e } else { format!("{n}: {e}. As músicas continuam onde estavam.") })?;
            }
            for (a, _) in arquivos(&para).map_err(|e| e.to_string())? {
                if !v.iter().any(|x| x.0 == a) {
                    let _ = std::fs::remove_file(para.join(a));
                }
            }
        }
        Ok(())
    }
    /// Apaga daqui as que já estão lá. Devolve quantas ainda não puderam sair.
    pub fn limpa(&self, foram: &[String]) -> usize {
        let la = self.para.join("musicas");
        let mut falta: Vec<&String> = foram.iter().collect();
        for _ in 0..50 {
            falta.retain(|n| {
                let (velha, some) = (self.de.join(n), self.de.join(format!("{PROVISORIA}{n}")));
                // com o nome provisório, o que sobrar sai quando o programa abrir de novo
                if !chegou(&velha, &la.join(n)) || std::fs::rename(&velha, &some).is_err() {
                    return true;
                }
                let _ = std::fs::remove_dir_all(some);
                false
            });
            if falta.is_empty() {
                break;
            }
            // o som ainda está soltando a música que estava aberta
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        for n in &falta {
            let _ = std::fs::write(self.de.join(n).join(JA_FOI), b"");
        }
        // a última apagada não tem mais como ser desfeita daqui: vai para a Lixeira, como sempre acaba indo
        for x in std::fs::read_dir(self.de.with_file_name("apagadas")).into_iter().flatten().flatten() {
            let _ = lixeira(&x.path());
        }
        falta.len()
    }
}

/// Última conferência antes de apagar: cada áudio da cópia velha tem de estar na nova, do mesmo tamanho.
fn chegou(velha: &Path, nova: &Path) -> bool {
    nova.join("musica.json").is_file() && arquivos(velha).is_ok_and(|v| v.iter().filter(|x| x.0.ends_with(".pcm")).all(|(a, t)| nova.join(a).metadata().is_ok_and(|m| m.len() == *t)))
}
fn gb(b: u64) -> String {
    format!("{:.1}", b as f64 / 1e9).replace('.', ",")
}
/// Nome e tamanho dos arquivos de uma música.
fn arquivos(p: &Path) -> std::io::Result<Vec<(String, u64)>> {
    let mut v = vec![];
    for x in std::fs::read_dir(p)? {
        let x = x?;
        let m = x.metadata()?;
        let n = x.file_name().to_string_lossy().to_string();
        if m.is_file() && !n.ends_with(".novo") {
            v.push((n, m.len()));
        }
    }
    Ok(v)
}
fn tamanho(p: &Path) -> u64 {
    arquivos(p).map_or(0, |v| v.iter().map(|x| x.1).sum())
}
/// As pastas que são músicas de verdade.
fn todas(p: &Path) -> R<Vec<String>> {
    let mut v = vec![];
    for x in std::fs::read_dir(p).map_err(|e| e.to_string())? {
        let x = x.map_err(|e| e.to_string())?;
        let n = x.file_name().to_string_lossy().to_string();
        if !n.starts_with('.') && x.path().join("musica.json").is_file() && !x.path().join(JA_FOI).is_file() {
            v.push(n);
        }
    }
    v.sort();
    Ok(v)
}
/// (bytes ocupados, bytes livres no disco)
pub fn espaco(casa: &Path) -> (u64, Option<u64>) {
    let p = casa.join("musicas");
    (todas(&p).map_or(0, |v| v.iter().map(|n| tamanho(&p.join(n))).sum()), crate::compacto::livre(casa))
}

/// Sem `std::fs::copy`: ela também copia as permissões, e HD de Windows ligado no Linux recusa.
fn copia(de: &Path, para: &Path, total: u64, andou: &mut dyn FnMut(u64) -> bool) -> R<()> {
    let e = |e: std::io::Error| e.to_string();
    let (mut a, mut b) = (File::open(de).map_err(e)?, File::create(para).map_err(e)?);
    let mut balde = vec![0u8; 1 << 20];
    let mut foi = 0;
    loop {
        let n = a.read(&mut balde).map_err(e)?;
        if n == 0 {
            break;
        }
        b.write_all(&balde[..n]).map_err(e)?;
        foi += n as u64;
        if !andou(n as u64) {
            return Err(PAROU.into());
        }
    }
    b.sync_all().map_err(e)?;
    let certo = |t: u64| t == foi && b.metadata().is_ok_and(|m| m.len() == t);
    // a ficha pode ter mudado de tamanho desde a lista; o áudio, não
    if certo(foi) && (foi == total || !de.extension().is_some_and(|x| x == "pcm")) { Ok(()) } else { Err("a cópia não ficou igual".into()) }
}

/// O caminho dentro do disco, sem a letra ou o ponto onde ele foi ligado.
fn no_disco(p: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    return Some(p.components().filter(|c| !matches!(c, Component::Prefix(_) | Component::RootDir)).collect());
    #[cfg(not(windows))]
    return [("/run/media", 2), ("/media", 2), ("/mnt", 1)].iter().find_map(|(b, n)| p.strip_prefix(b).ok().map(|r| r.components().skip(*n).collect()));
}

/// Pasta que o Google Drive, o OneDrive e parecidos mandam para a internet.
fn na_nuvem(p: &Path) -> bool {
    p.components().any(|c| {
        let Component::Normal(n) = c else { return false };
        let n = n.to_string_lossy().to_lowercase();
        ["meu drive", "my drive", "google drive", "googledrive", "onedrive", "dropbox", "icloud", "drives compartilhados", "shared drives"].iter().any(|x| n.starts_with(x))
    })
}

/// O HD está no USB, mas ninguém o abriu: o notebook escondido não tem quem clique nele.
#[cfg(target_os = "linux")]
fn monta(p: &Path) {
    let Some(nome) = ["/run/media", "/media"].iter().find_map(|b| p.strip_prefix(b).ok()).and_then(|r| r.components().nth(1)) else { return };
    let nome: String = nome.as_os_str().to_string_lossy().chars().map(|c| if c.is_alphanumeric() || "#+-.:=@_".contains(c) { c.to_string() } else { c.to_string().bytes().map(|b| format!("\\x{b:02x}")).collect() }).collect();
    for tipo in ["by-label", "by-uuid"] {
        let d = Path::new("/dev/disk").join(tipo).join(&nome);
        if d.exists() {
            let _ = std::process::Command::new("udisksctl").args(["mount", "--no-user-interaction", "-b"]).arg(&d).output();
            return;
        }
    }
}

/// De onde veio uma música que acabou de entrar. Depois de importada, o programa não usa mais esses arquivos.
#[derive(Clone)]
pub struct Original {
    pub id: String,
    pub nome: String,
    pub arqs: Vec<PathBuf>,
}

fn mesmo_disco(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    return a.components().next().zip(b.components().next()).is_some_and(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()));
    #[cfg(not(windows))]
    return {
        use std::os::unix::fs::MetadataExt;
        a.metadata().is_ok_and(|a| b.metadata().is_ok_and(|b| a.dev() == b.dev()))
    };
}

/// Só oferece tirar o que ocupa lugar à toa: o que está no pendrive ou na nuvem é a cópia de segurança da pessoa.
pub fn sobram(v: &[Original], raiz: &Path, casa: &Path) -> Vec<(Original, u64)> {
    let mut vistos = HashSet::new();
    let serve = |p: &PathBuf| p.is_file() && !na_nuvem(p) && ![raiz, casa].iter().any(|c| p.starts_with(c)) && (mesmo_disco(p, raiz) || mesmo_disco(p, casa));
    v.iter()
        .filter_map(|o| {
            let arqs: Vec<PathBuf> = o.arqs.iter().filter(|p| serve(p) && vistos.insert(p.to_path_buf())).cloned().collect();
            let bytes = arqs.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum();
            (!arqs.is_empty()).then(|| (Original { arqs, ..o.clone() }, bytes))
        })
        .collect()
}

/// A música está inteira no programa? Sem essa certeza o original não sai.
pub fn inteira(pasta: &Path, f: &Ficha) -> bool {
    !f.faixas.is_empty() && f.faixas.iter().all(|x| pasta.join(&x.arq).metadata().is_ok_and(|m| m.len() == x.quadros as u64 * x.canais.max(1) as u64 * 2))
}
/// Manda os originais para a Lixeira. O resto da pasta (projeto, capa, PDF) fica.
pub fn descarta(o: &Original) -> R<()> {
    o.arqs.iter().filter(|p| p.is_file()).try_for_each(|p| lixeira(p))
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn nuvem_e_caminho_no_disco() {
        for p in ["G:/Meu Drive/Igreja", "C:/Users/x/OneDrive - Igreja/a", "/home/x/Dropbox/a"] {
            assert!(na_nuvem(Path::new(p)), "{p}");
        }
        assert!(!na_nuvem(Path::new("/media/x/HD/Multitrack")));
        #[cfg(windows)]
        assert_eq!(no_disco(Path::new("E:\\Louvor\\Multitrack")), Some("Louvor\\Multitrack".into()));
        #[cfg(not(windows))]
        assert_eq!((no_disco(Path::new("/media/eu/HD/Louvor/Multitrack")), no_disco(Path::new("/home/eu/x"))), (Some("Louvor/Multitrack".into()), None));
    }
}
