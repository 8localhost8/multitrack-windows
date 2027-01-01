//! Apagar tudo de uma música: o que está no programa, as cópias e os áudios originais. Não tem volta.
//! A tela mostra antes o que vai sumir, e só some exatamente o que ela mostrou.

use crate::biblioteca::{Ficha, R};
use crate::{config, fonte, lugar, App};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// O que a pessoa precisa escrever para valer.
pub const PALAVRA: &str = "DELETAR";

struct Alvo {
    p: PathBuf,
    /// a pasta é só desta música: vai inteira
    pasta: bool,
    arquivos: usize,
    /// arquivos da pasta que o programa não usava
    extras: usize,
    bytes: u64,
}
pub struct Plano {
    alvos: Vec<Alvo>,
    /// originais que não estão onde deviam: HD desligado, pasta mudada ou arquivo trocado
    faltam: Vec<PathBuf>,
    /// ficam, porque outra música do programa toca deles
    outras: BTreeSet<String>,
    /// faixas de antes da 1.3: ninguém anotou de onde vieram
    sem_origem: usize,
}

/// O mesmo arquivo, mesmo que o HD tenha voltado com outra letra.
fn chave(p: &Path) -> PathBuf {
    let q = lugar::no_disco(p).unwrap_or_else(|| p.into());
    if cfg!(windows) { q.to_string_lossy().to_lowercase().into() } else { q }
}
fn chaves(f: &Ficha) -> BTreeSet<PathBuf> {
    f.faixas.iter().filter_map(|x| Some(chave(&x.origem.as_ref()?.arq))).collect()
}

/// Todos os arquivos de uma pasta, sem entrar em atalhos para outros lugares.
fn arquivos(p: &Path, v: &mut Vec<(PathBuf, u64)>) -> std::io::Result<()> {
    for x in std::fs::read_dir(p)? {
        let x = x?;
        let m = x.path().symlink_metadata()?;
        if m.is_dir() { arquivos(&x.path(), v)? } else { v.push((x.path(), m.len())) }
    }
    Ok(())
}

/// As pastas com o nome desta música, subindo de onde está o áudio. A maior vem primeiro.
/// Uma pasta com nome de outra coisa encerra a subida.
fn pastas_da_musica(arq: &Path, nomes: &[&str], intocaveis: &[PathBuf]) -> Vec<PathBuf> {
    let mut certas = vec![];
    for d in arq.ancestors().skip(1) {
        let Some(n) = d.file_name().map(|n| n.to_string_lossy().to_string()) else { break };
        let fundo = d.components().filter(|c| matches!(c, Component::Normal(_))).count();
        if fundo < 2 || intocaveis.iter().any(|i| chave(i).starts_with(chave(d))) {
            break;
        }
        if nomes.iter().any(|x| config::nomes(&n, x) >= 0.6) {
            certas.insert(0, d.to_path_buf());
        } else if !crate::projeto::generica(&n) {
            break;
        }
    }
    certas
}
/// Não há som de outra música aqui dentro? Um áudio a mais ao lado dos dela, ou acima, é dela (a prévia em MP3);
/// numa pasta separada, pode ser outra música que nem está no programa. Zip, só com o nome dela.
fn so_dela(d: &Path, meus: &[PathBuf], nomes: &[&str]) -> bool {
    let mut v = vec![];
    arquivos(d, &mut v).is_ok() && v.iter().all(|(p, _)| {
        let tipo = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match tipo.as_str() {
            "wav" | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "flac" | "aif" | "aiff" | "wma" => p.parent().is_some_and(|q| meus.iter().any(|m| m.starts_with(q))),
            "zip" | "rar" | "7z" => p.file_stem().is_some_and(|n| nomes.iter().any(|x| config::nomes(&n.to_string_lossy(), x) >= 0.6)),
            _ => true,
        }
    })
}

fn plano(a: &App, f: &Ficha) -> R<Plano> {
    let outras: Vec<(String, BTreeSet<PathBuf>)> = a.bib.todas().iter().filter(|x| x.id != f.id).map(|x| (x.nome.clone(), chaves(x))).collect();
    let mut intocaveis = vec![a.bib.raiz.clone()];
    intocaveis.extend(a.bib.casa.agora());
    intocaveis.extend(a.lugares().todos().into_iter().map(|l| l.caminho));
    let mut p = Plano { alvos: vec![], faltam: vec![], outras: BTreeSet::new(), sem_origem: f.faixas.iter().filter(|x| x.origem.is_none()).count() };
    let (mut soltos, mut pastas) = (BTreeSet::new(), BTreeSet::new());
    let mut vistos = BTreeSet::new();
    // o nome de agora e o da pasta de onde ela veio
    let nomes = [f.nome.as_str(), f.id.as_str()];
    let aqui: Vec<PathBuf> = f.faixas.iter().filter_map(|x| x.origem.as_ref()).filter(|o| o.dentro.is_none()).filter_map(|o| o.acha().ok()).collect();
    for o in f.faixas.iter().filter_map(|x| x.origem.as_ref()) {
        if !vistos.insert(o.arq.clone()) {
            continue;
        }
        let Ok(arq) = o.acha() else {
            p.faltam.push(o.arq.clone());
            continue;
        };
        let k = chave(&o.arq);
        let usam: Vec<_> = outras.iter().filter(|x| x.1.contains(&k)).map(|x| x.0.clone()).collect();
        if !usam.is_empty() {
            p.outras.extend(usam);
            continue;
        }
        // num zip, a pasta em volta costuma guardar outras músicas
        let d = if o.dentro.is_some() { vec![] } else { pastas_da_musica(&arq, &nomes, &intocaveis) };
        let livre = |d: &PathBuf| pastas.contains(d) || !outras.iter().any(|x| x.1.iter().any(|y| y.starts_with(chave(d)))) && so_dela(d, &aqui, &nomes);
        match d.into_iter().find(livre) {
            Some(d) => pastas.insert(d),
            None => soltos.insert(arq),
        };
    }
    let meus = chaves(f);
    for d in &pastas {
        if pastas.iter().any(|x| x != d && d.starts_with(x)) {
            continue;
        }
        let mut v = vec![];
        arquivos(d, &mut v).map_err(|e| format!("Não consegui ler {}: {e}", d.display()))?;
        p.alvos.push(Alvo { p: d.clone(), pasta: true, arquivos: v.len(), extras: v.iter().filter(|x| !meus.contains(&chave(&x.0))).count(), bytes: v.iter().map(|x| x.1).sum() });
    }
    for s in soltos.iter().filter(|s| !pastas.iter().any(|d| s.starts_with(d))) {
        p.alvos.push(Alvo { p: s.clone(), pasta: false, arquivos: 1, extras: 0, bytes: s.metadata().map_or(0, |m| m.len()) });
    }
    Ok(p)
}
impl Plano {
    /// Muda se mudar qualquer coisa que a tela mostrou.
    fn conta(&self) -> String {
        let mut t = format!("{:?}|{:?}|{}", self.faltam, self.outras, self.sem_origem);
        self.alvos.iter().for_each(|x| t += &format!("|{:?} {} {} {}", x.p, x.pasta, x.arquivos, x.bytes));
        Sha256::digest(t.as_bytes()).iter().take(12).map(|b| format!("{b:02x}")).collect()
    }
}

/// O que vai sumir, para a tela mostrar antes de pedir a palavra.
pub fn ve(a: &App, id: &str) -> R<Value> {
    let f = a.bib.ficha(id)?;
    let p = plano(a, &f)?;
    Ok(json!({
        "nome": f.nome, "conta": p.conta(), "semOrigem": p.sem_origem, "outras": p.outras,
        "alvos": p.alvos.iter().map(|x| json!({"onde": x.p.to_string_lossy(), "pasta": x.pasta, "arquivos": x.arquivos, "extras": x.extras, "bytes": x.bytes})).collect::<Vec<_>>(),
        "faltam": p.faltam.iter().map(|x| x.to_string_lossy()).collect::<Vec<_>>(),
        "nuvem": p.alvos.iter().any(|x| fonte::na_nuvem(&x.p)), "biblioteca": a.nuvem.cfg.lock().unwrap().ligado
    }))
}

/// Apaga de vez. Um arquivo em uso ganha uns segundos para ser solto.
fn some(p: &Path) -> std::io::Result<()> {
    let mut r = Ok(());
    for n in 0..50 {
        let Ok(m) = p.symlink_metadata() else { return Ok(()) };
        r = if m.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
        if r.is_ok() {
            return r;
        }
        #[cfg(windows)]
        if n == 0 {
            // arquivo marcado como "somente leitura" não se deixa apagar
            let mut v = vec![];
            if m.is_dir() { let _ = arquivos(p, &mut v); } else { v.push((p.into(), 0)) }
            for (x, _) in v {
                if let Ok(mut q) = x.symlink_metadata().map(|m| m.permissions()) {
                    #[allow(clippy::permissions_set_readonly_false)]
                    q.set_readonly(false);
                    let _ = std::fs::set_permissions(&x, q);
                }
            }
        }
        let _ = n;
        std::thread::sleep(Duration::from_millis(100));
    }
    r
}

/// Os originais. Se um não sair, para aqui: a música continua no programa e dá para tentar de novo.
/// A música já não pode estar aberta.
pub fn originais(a: &App, f: &Ficha, conta: &str) -> R<u64> {
    let p = plano(a, f)?;
    if p.conta() != conta {
        return Err("Os arquivos mudaram desde que a lista apareceu. Nada foi apagado. Abra de novo e confira.".into());
    }
    let mut bytes = 0;
    for x in &p.alvos {
        if let Err(e) = some(&x.p) {
            return Err(format!("Parei no meio: não consegui apagar {} ({e}). A música continua no programa. Feche o que estiver usando esse arquivo e tente de novo.", x.p.display()));
        }
        bytes += x.bytes;
        if !x.pasta && !f.faixas.iter().any(|y| y.origem.as_ref().is_some_and(|o| o.dentro.is_some())) {
            // só sai se ficou vazia
            let d = x.p.parent().filter(|d| !a.lugares().todos().iter().any(|l| l.caminho.starts_with(d)));
            let _ = d.map(std::fs::remove_dir);
        }
    }
    Ok(bytes)
}

/// Cópias da mesma gravação que ainda esperavam um "Desfazer".
pub fn apagadas(a: &App, f: &Ficha) {
    let tamanhos = |f: &Ficha| {
        let mut v: Vec<i64> = f.faixas.iter().map(|x| x.quadros).collect();
        v.sort();
        v
    };
    let (meus, eu) = (chaves(f), tamanhos(f));
    let Ok(casa) = a.bib.casa.agora() else { return };
    for x in std::fs::read_dir(casa.join("apagadas")).into_iter().flatten().flatten() {
        let Some(g) = std::fs::read(x.path().join("musica.json")).ok().and_then(|b| serde_json::from_slice::<Ficha>(&b).ok()) else { continue };
        if !eu.is_empty() && tamanhos(&g) == eu || !meus.is_disjoint(&chaves(&g)) {
            let _ = some(&x.path());
        }
    }
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn so_sobe_ate_a_pasta_da_musica() {
        let t = |p: &str, nome: &str| pastas_da_musica(Path::new(p), &[nome], &["/casa/eu/Downloads".into()]).first().map(|p| p.to_string_lossy().replace('\\', "/"));
        let b = "/casa/eu/Louvor/Multitracks";
        // duas pastas com o nome dela, e a de dentro com nome que não diz nada
        assert_eq!(t(&format!("{b}/Emaús - Morada - MultiTrack/Emaús - Morada - MultiTrack/MultiTracks/Baixo.wav"), "Emaús - Morada"), Some(format!("{b}/Emaús - Morada - MultiTrack")));
        // a pasta de todas as músicas nunca vai junto
        assert_eq!(t(&format!("{b}/Baixo.wav"), "Emaús"), None);
        assert_eq!(t(&format!("{b}/Outra coisa/Baixo.wav"), "Emaús"), None);
        // nem uma pasta do computador com nome parecido
        assert_eq!(t("/casa/eu/Downloads/Baixo.wav", "Downloads"), None);
        assert_eq!(t("/Emaús/Baixo.wav", "Emaús"), None);
    }
}
