//! Biblioteca de configurações: um repositório privado no GitHub com o arquivo `.multitrack` de cada música.
//! Toda mudança sobe sozinha quando há internet. Cada computador grava só os arquivos dele, então um nunca apaga o do outro.
//! O GitHub guarda as versões antigas de cada arquivo.

use crate::biblioteca::{grava, R};
use crate::config::{self, Item, Nivel, Quais};
use crate::App;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REPO: &str = "8localhost8/multitrack-biblioteca";
const MAIOR: usize = 16 << 20;
/// a música precisa ficar este tempo sem mudar para subir
const ASSENTA: Duration = Duration::from_secs(15);
const SEM_REDE: &str = "Sem internet agora";

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Config {
    pub ligado: bool,
    pub repo: String,
    /// chave do GitHub: fica só neste computador e nunca volta para as telas
    pub token: String,
    /// quem é este computador na biblioteca
    pub eu: String,
    pub nome: String,
}
#[derive(Serialize, Deserialize, Clone, Default)]
struct Foi {
    h: String,
    arq: String,
    sha: String,
}
#[derive(Serialize, Deserialize, Clone)]
struct NaLista {
    arq: String,
    sha: String,
}
#[derive(Serialize, Deserialize)]
struct Arquivo {
    multitrack: u64,
    versao: String,
    musicas: Vec<Item>,
    #[serde(default)]
    computador: String,
    #[serde(default)]
    eu: String,
    #[serde(default)]
    quando: u64,
}

#[derive(Default)]
pub struct Nuvem {
    pub cfg: Mutex<Config>,
    /// a tela e o trabalho de fundo não sobem a mesma música juntos
    subindo: Mutex<()>,
    /// só um por vez fala com o GitHub
    rede: Mutex<()>,
    /// o que as telas mostram: problema que só a pessoa resolve
    pub erro: Mutex<String>,
    sem_rede: AtomicBool,
    ultima: Mutex<u64>,
    /// músicas já conferidas: quando o arquivo mudou
    vistas: Mutex<BTreeMap<String, SystemTime>>,
    /// `nuvem_apaga.json`: arquivos de músicas apagadas de vez, esperando internet para sair do GitHub
    fora: Mutex<()>,
}

fn agora() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
fn hexa(b: &[u8], n: usize) -> String {
    Sha256::digest(b).iter().take(n).map(|x| format!("{x:02x}")).collect()
}
fn sha_certo(s: &str) -> bool {
    (40..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn repo_certo(r: &str) -> bool {
    let mut p = r.split('/');
    let bom = |x: Option<&str>| x.is_some_and(|x| !x.is_empty() && x.len() <= 100 && !x.starts_with('.') && x.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)));
    bom(p.next()) && bom(p.next()) && p.next().is_none()
}
fn arq_certo(a: &str) -> bool {
    a.ends_with(".multitrack") && a.len() < 200 && !a.starts_with('.') && a.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b))
}

/// A gravação, pelo tamanho das faixas: a mesma multitrack cai no mesmo nome em qualquer computador.
fn impressao(i: &Item) -> String {
    let mut q: Vec<i64> = i.faixas.iter().map(|x| x.quadros).collect();
    q.sort();
    hexa(&if q.is_empty() { format!("{}|{}", i.nome.to_lowercase(), i.duracao) } else { format!("{q:?}") }.into_bytes(), 5)
}
fn arquivo_de(i: &Item, eu: &str) -> String {
    let mut n = String::new();
    for c in i.nome.chars().flat_map(|c| crate::projeto::sem_acento(&c.to_string()).chars().collect::<Vec<_>>()) {
        if c.is_ascii_alphanumeric() { n.push(c) } else if !n.is_empty() && !n.ends_with('-') { n.push('-') }
    }
    let n: String = n.chars().take(50).collect();
    format!("{}--{}--{eu}.multitrack", if n.trim_matches('-').is_empty() { "musica" } else { n.trim_matches('-') }, impressao(i))
}
/// Só o que a pessoa mexe. O número da versão da cifra muda sem ninguém mexer.
fn miolo(i: &Item) -> String {
    let mut c = i.cifra.clone();
    c.versao = 0;
    let guias = (&i.guias, i.guia_app);
    let mut v = json!([i.partes, i.ordem, i.bpm, i.tempos, i.den, i.inicio, i.faixas.iter().map(|x| x.corte).collect::<Vec<_>>(), guias, c]);
    // com uma cifra só, a conta é a de sempre: nada sobe de novo à toa
    if !i.outras.is_empty() || !i.cifra_nome.is_empty() {
        let outras: Vec<_> = i.outras.iter().map(|o| (&o.nome, crate::cifra::Cifra { versao: 0, ..o.cifra.clone() })).collect();
        v.as_array_mut().unwrap().push(json!([i.cifra_nome, outras]));
    }
    if i.click_passo > 0.0 {
        v.as_array_mut().unwrap().push(json!(i.click_passo));
    }
    hexa(&serde_json::to_vec(&v).unwrap_or_default(), 16)
}
fn inteiro(i: &Item) -> String {
    hexa(format!("{}{}{}{}", miolo(i), i.nome, i.tom, serde_json::to_string(&i.letra).unwrap_or_default()).as_bytes(), 16)
}

fn api() -> String {
    // nos testes, um GitHub de mentira neste mesmo computador
    let t = std::env::var("MULTITRACK_NUVEM").ok().filter(|t| (cfg!(test) || crate::rede::de_teste()) && t.starts_with("http://127.0.0.1:"));
    t.unwrap_or_else(|| "https://api.github.com".into())
}

/// A chave vai pela entrada do curl: na linha de comando, qualquer programa do computador poderia ler.
fn curl(dir: &Path, pedidos: &str) -> R<Vec<u8>> {
    #[cfg(windows)]
    let prog = std::env::var_os("SystemRoot").map_or("curl.exe".into(), |r| PathBuf::from(r).join("System32").join("curl.exe"));
    #[cfg(not(windows))]
    let prog = PathBuf::from("curl");
    let mut c = Command::new(prog);
    // -q: não lê o .curlrc da pessoa. A pasta fica de fora do pedido por causa dos acentos.
    c.args(["-q", "-K", "-"]).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000 | 0x0000_4000); // sem janela preta e atrás do som na fila do processador
    }
    let mut f = c.spawn().map_err(|_| "Não consegui usar a internet neste computador")?;
    f.stdin.take().ok_or(SEM_REDE)?.write_all(pedidos.as_bytes()).map_err(|_| SEM_REDE)?;
    let r = f.wait_with_output().map_err(|_| SEM_REDE)?;
    if r.stdout.is_empty() { Err(SEM_REDE.into()) } else { Ok(r.stdout) }
}
fn pedido(c: &Config, metodo: &str, caminho: &str, aceita: &str) -> String {
    format!(
        "url = \"{}{caminho}\"\nrequest = \"{metodo}\"\nheader = \"Authorization: Bearer {}\"\nheader = \"Accept: application/vnd.github{aceita}+json\"\nheader = \"X-GitHub-Api-Version: 2022-11-28\"\nuser-agent = \"Multitrack\"\nproto = \"={}\"\nsilent\nconnect-timeout = 10\nmax-time = 60\nmax-filesize = {MAIOR}\n",
        api(), c.token, if api().starts_with("https") { "https" } else { "http" }
    )
}
fn pede(dir: &Path, c: &Config, metodo: &str, caminho: &str, corpo: Option<&Value>) -> R<(u16, Value)> {
    let mut p = pedido(c, metodo, caminho, "") + "write-out = \"\\n%{http_code}\"\n";
    if let Some(b) = corpo {
        std::fs::write(dir.join("envio.json"), b.to_string()).map_err(|e| e.to_string())?;
        p += "data-binary = \"@envio.json\"\n";
    }
    let r = curl(dir, &p);
    if corpo.is_some() {
        let _ = std::fs::remove_file(dir.join("envio.json"));
    }
    let r = r?;
    let k = r.iter().rposition(|b| *b == b'\n').ok_or(SEM_REDE)?;
    let cod: u16 = std::str::from_utf8(&r[k + 1..]).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
    if cod == 0 || cod >= 500 {
        return Err(SEM_REDE.into());
    }
    Ok((cod, serde_json::from_slice(&r[..k]).unwrap_or(Value::Null)))
}
fn recusou(cod: u16, v: &Value) -> String {
    match cod {
        401 => "O GitHub não aceitou a chave. Ela pode ter vencido: crie outra e cole em Ajustes, Biblioteca.".into(),
        403 | 429 if v["message"].as_str().is_some_and(|m| m.contains("rate limit")) => SEM_REDE.into(),
        403 => "A chave não deixa gravar na biblioteca. No GitHub, dê a ela a permissão Contents: Read and write.".into(),
        404 => "Não achei o repositório da biblioteca, ou a chave não tem acesso a ele.".into(),
        _ => format!("O GitHub recusou o pedido ({cod})"),
    }
}

/// Grava um arquivo. `sha`: a versão que estava lá, se já existia. Devolve a nova.
fn envia(dir: &Path, c: &Config, caminho: &str, corpo: &[u8], diz: &str, sha: Option<&str>) -> R<String> {
    let p = format!("/repos/{}/contents/{caminho}", c.repo);
    let mut sha = sha.filter(|s| !s.is_empty()).map(str::to_string);
    for _ in 0..3 {
        let mut b = json!({"message": diz, "content": base64::engine::general_purpose::STANDARD.encode(corpo)});
        if let Some(s) = &sha {
            b["sha"] = json!(s);
        }
        let (cod, v) = pede(dir, c, "PUT", &p, Some(&b))?;
        match cod {
            200 | 201 => return Ok(v["content"]["sha"].as_str().unwrap_or("").into()),
            // o arquivo já existe, ou outro computador gravou no mesmo instante
            409 | 422 => {
                let (cod, v) = pede(dir, c, "GET", &p, None)?;
                sha = if cod == 200 { v["sha"].as_str().map(str::to_string) } else { None };
                std::thread::sleep(Duration::from_millis(400));
            }
            _ => return Err(recusou(cod, &v)),
        }
    }
    Err(SEM_REDE.into())
}

/// Tira um arquivo. As versões antigas continuam no histórico do GitHub.
fn tira(dir: &Path, c: &Config, caminho: &str, diz: &str) -> R<()> {
    let p = format!("/repos/{}/contents/{caminho}", c.repo);
    for _ in 0..3 {
        let (cod, v) = pede(dir, c, "GET", &p, None)?;
        match cod {
            404 => return Ok(()),
            200 => {}
            _ => return Err(recusou(cod, &v)),
        }
        let (cod, v) = pede(dir, c, "DELETE", &p, Some(&json!({"message": diz, "sha": v["sha"]})))?;
        match cod {
            200 | 404 => return Ok(()),
            409 | 422 => std::thread::sleep(Duration::from_millis(400)),
            _ => return Err(recusou(cod, &v)),
        }
    }
    Err(SEM_REDE.into())
}

fn pasta(a: &App) -> R<PathBuf> {
    let p = a.arq("nuvem");
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    Ok(p)
}
/// Quem está certo, para `erro` e para a tela.
fn anota(n: &Nuvem, r: &R<()>) {
    n.sem_rede.store(r.as_ref().err().is_some_and(|e| e == SEM_REDE), Relaxed);
    *n.erro.lock().unwrap() = r.as_ref().err().filter(|e| *e != SEM_REDE).cloned().unwrap_or_default();
}

pub fn info(a: &App) -> Value {
    let c = a.nuvem.cfg.lock().unwrap().clone();
    json!({"ligado": c.ligado, "repo": if c.repo.is_empty() { REPO } else { &c.repo }, "temToken": !c.token.is_empty(), "nome": c.nome,
        "erro": *a.nuvem.erro.lock().unwrap(), "semRede": a.nuvem.sem_rede.load(Relaxed), "ultima": *a.nuvem.ultima.lock().unwrap()})
}

/// Liga a biblioteca depois de conferir a chave gravando de verdade nela.
pub fn liga(a: &App, ligado: bool, repo: &str, nome: &str, token: Option<&str>) -> R<Value> {
    let mut c = a.nuvem.cfg.lock().unwrap().clone();
    c.ligado = ligado;
    if ligado {
        let repo = repo.trim().trim_start_matches("https://github.com/").trim_end_matches('/').trim_end_matches(".git");
        c.repo = if repo.is_empty() { REPO.into() } else { repo.into() };
        c.nome = nome.trim().chars().filter(|c| !c.is_control()).take(30).collect();
        if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
            c.token = t.into();
        }
        if !repo_certo(&c.repo) {
            return Err("Escreva o repositório assim: dono/nome".into());
        }
        if c.nome.is_empty() {
            return Err("Dê um nome para este computador. Ex.: Casa ou Igreja".into());
        }
        if c.token.is_empty() || c.token.len() > 255 || !c.token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err("Cole a chave do GitHub inteira, sem espaços".into());
        }
        if c.eu.is_empty() {
            c.eu = hexa(format!("{:?}{}{:?}", SystemTime::now(), std::process::id(), std::thread::current().id()).as_bytes(), 4);
        }
        let _r = a.nuvem.rede.lock().unwrap();
        let dir = pasta(a)?;
        let (cod, v) = pede(&dir, &c, "GET", &format!("/repos/{}", c.repo), None)?;
        if cod != 200 {
            return Err(recusou(cod, &v));
        }
        if v["private"] != true {
            return Err("Esse repositório é público. A biblioteca tem cifras e letras: deixe ele privado no GitHub.".into());
        }
        let b = json!({"nome": c.nome, "desde": agora()}).to_string();
        envia(&dir, &c, &format!("computadores/{}.json", c.eu), b.as_bytes(), &format!("Computador: {}", c.nome), None)?;
    }
    grava(&a.arq("nuvem.json"), &serde_json::to_vec(&c).map_err(|e| e.to_string())?)?;
    *a.nuvem.cfg.lock().unwrap() = c;
    anota(&a.nuvem, &Ok(()));
    a.nuvem.vistas.lock().unwrap().clear();
    Ok(info(a))
}

fn le_foi(a: &App) -> BTreeMap<String, Foi> {
    serde_json::from_value(a.le("nuvem_foi.json")).unwrap_or_default()
}
fn le_fora(a: &App) -> Vec<String> {
    serde_json::from_value(a.le("nuvem_apaga.json")).unwrap_or_default()
}
/// A música foi apagada de vez: o arquivo que este computador mandou também sai, agora ou quando houver internet.
/// Os que os outros computadores mandaram são deles. Chamar depois de a música sair da biblioteca.
pub fn esquece(a: &App, f: &crate::biblioteca::Ficha) -> R<()> {
    let c = a.nuvem.cfg.lock().unwrap().clone();
    if c.eu.is_empty() {
        return Ok(());
    }
    let foi = le_foi(a);
    let mut v = vec![arquivo_de(&config::tira(f), &c.eu)];
    v.extend(foi.get(&f.id).map(|x| x.arq.clone()));
    // a mesma gravação pode estar duas vezes no programa, dividindo o arquivo
    let outras = a.bib.todas();
    v.retain(|x| arq_certo(x) && !outras.iter().any(|o| foi.get(&o.id).is_some_and(|y| y.arq == *x) || arquivo_de(&config::tira(o), &c.eu) == *x));
    let _f = a.nuvem.fora.lock().unwrap();
    let mut t = le_fora(a);
    t.extend(v);
    t.sort();
    t.dedup();
    grava(&a.arq("nuvem_apaga.json"), &serde_json::to_vec(&t).map_err(|e| e.to_string())?)
}
fn leva_fora(a: &App, c: &Config) -> R<()> {
    for arq in le_fora(a) {
        {
            let _r = a.nuvem.rede.lock().unwrap();
            tira(&pasta(a)?, c, &format!("musicas/{arq}"), &format!("Apagada ({})", c.nome))?;
        }
        let mut foi = le_foi(a);
        foi.retain(|_, x| x.arq != arq);
        grava(&a.arq("nuvem_foi.json"), &serde_json::to_vec(&foi).map_err(|e| e.to_string())?)?;
        let _f = a.nuvem.fora.lock().unwrap();
        let t: Vec<String> = le_fora(a).into_iter().filter(|x| *x != arq).collect();
        grava(&a.arq("nuvem_apaga.json"), &serde_json::to_vec(&t).map_err(|e| e.to_string())?)?;
    }
    Ok(())
}

/// Sobe o que mudou. Devolve quantas subiram.
pub fn sobe(a: &App, assenta: Duration) -> R<usize> {
    let c = a.nuvem.cfg.lock().unwrap().clone();
    if !c.ligado {
        return Ok(0);
    }
    let _s = a.nuvem.subindo.lock().unwrap_or_else(|e| e.into_inner());
    leva_fora(a, &c)?;
    let mut n = 0;
    let mut foi = le_foi(a);
    for (id, m) in a.bib.mudadas() {
        if !a.nuvem.vistas.lock().unwrap().get(&id).is_none_or(|v| *v != m) || m.elapsed().is_ok_and(|t| t < assenta) {
            continue;
        }
        if a.painel.tocando.load(Relaxed) || a.instalando.load(Relaxed) {
            break; // o som vem antes
        }
        let Ok(f) = a.bib.ficha(&id) else { continue };
        let i = config::tira(&f);
        let h = inteiro(&i);
        let antes = foi.get(&id).cloned().unwrap_or_default();
        if !i.vazio() && antes.h != h {
            let mesmo = antes.arq.contains(&format!("--{}--{}.", impressao(&i), c.eu)); // nome novo não cria outro arquivo
            let arq = if mesmo { antes.arq.clone() } else { arquivo_de(&i, &c.eu) };
            let diz = format!("{} ({})", i.nome, c.nome);
            let b = serde_json::to_vec(&Arquivo { multitrack: config::FORMATO, versao: env!("CARGO_PKG_VERSION").into(), musicas: vec![i], computador: c.nome.clone(), eu: c.eu.clone(), quando: agora() }).map_err(|e| e.to_string())?;
            let _r = a.nuvem.rede.lock().unwrap();
            let sha = envia(&pasta(a)?, &c, &format!("musicas/{arq}"), &b, &diz, mesmo.then_some(antes.sha.as_str()))?;
            foi.insert(id.clone(), Foi { h, arq, sha });
            grava(&a.arq("nuvem_foi.json"), &serde_json::to_vec(&foi).map_err(|e| e.to_string())?)?;
            *a.nuvem.ultima.lock().unwrap() = agora();
            n += 1;
        }
        a.nuvem.vistas.lock().unwrap().insert(id, m);
    }
    Ok(n)
}

pub fn cuida(a: Arc<App>) {
    if let Ok(c) = serde_json::from_value(a.le("nuvem.json")) {
        *a.nuvem.cfg.lock().unwrap() = c;
    }
    std::thread::spawn(move || {
        let mut espera = 8;
        loop {
            std::thread::sleep(Duration::from_secs(espera));
            espera = 5;
            if !a.nuvem.cfg.lock().unwrap().ligado || a.painel.tocando.load(Relaxed) || a.importando.load(Relaxed) {
                continue;
            }
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sobe(&a, ASSENTA))).unwrap_or_else(|_| Err("A biblioteca falhou ao enviar".into()));
            if r.is_err() {
                espera = 60;
            }
            // uma chave trocada no meio do caminho não herda o erro da antiga
            if a.nuvem.cfg.lock().unwrap().ligado {
                anota(&a.nuvem, &r.map(|_| ()));
            }
        }
    });
}

/// O que está na biblioteca, baixando só o que ainda não veio. Sem internet, mostra o que já tinha.
fn busca(a: &App, c: &Config) -> R<()> {
    let _r = a.nuvem.rede.lock().unwrap();
    let dir = pasta(a)?;
    let (cod, v) = pede(&dir, c, "GET", &format!("/repos/{}/git/trees/HEAD:musicas", c.repo), None)?;
    let lista: Vec<NaLista> = match cod {
        200 => v["tree"].as_array().into_iter().flatten().filter_map(|x| Some(NaLista { arq: x["path"].as_str()?.into(), sha: x["sha"].as_str()?.into() })).filter(|x| arq_certo(&x.arq) && sha_certo(&x.sha)).collect(),
        404 | 409 | 422 => vec![], // ninguém mandou nada ainda
        _ => return Err(recusou(cod, &v)),
    };
    let faltam: Vec<&NaLista> = lista.iter().filter(|x| !dir.join(format!("{}.multitrack", x.sha)).is_file()).collect();
    for l in faltam.chunks(40) {
        let p: Vec<String> = l.iter().map(|x| pedido(c, "GET", &format!("/repos/{}/git/blobs/{}", c.repo, x.sha), ".raw") + &format!("fail\noutput = \"{}.baixa\"\nwrite-out = \".\"\n", x.sha)).collect();
        curl(&dir, &p.join("next\n"))?;
        for x in l {
            let de = dir.join(format!("{}.baixa", x.sha));
            if le_arquivo(&de).is_ok() {
                let _ = std::fs::rename(&de, dir.join(format!("{}.multitrack", x.sha)));
            } else {
                let _ = std::fs::remove_file(&de);
            }
        }
    }
    grava(&dir.join("lista.json"), &serde_json::to_vec(&lista).map_err(|e| e.to_string())?)?;
    // as versões que saíram da lista não servem mais aqui; no GitHub elas continuam
    for x in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let n = x.file_name().to_string_lossy().to_string();
        if n.strip_suffix(".multitrack").is_some_and(|s| !lista.iter().any(|x| x.sha == s)) {
            let _ = std::fs::remove_file(x.path());
        }
    }
    Ok(())
}
fn le_arquivo(p: &Path) -> R<Arquivo> {
    let ruim = "Esse arquivo da biblioteca está estragado";
    let mut v: Arquivo = serde_json::from_slice(&std::fs::read(p).map_err(|_| "Esse arquivo ainda não chegou. Atualize a lista.")?).map_err(|_| ruim)?;
    if v.multitrack > config::FORMATO {
        return Err("Foi feito por uma versão mais nova. Atualize este Multitrack antes.".into());
    }
    if v.musicas.len() != 1 {
        return Err(ruim.into());
    }
    v.musicas[0].confere()?;
    Ok(v)
}

/// A mesma gravação? Música feita do zero não tem som: aí valem o nome e o tamanho.
fn mesma(i: &Item, f: &crate::biblioteca::Ficha) -> bool {
    let n = config::compara(i, f).0;
    n == Nivel::Igual || n == Nivel::Parecida && i.faixas.is_empty()
}

pub fn lista(a: &App, busca_nova: bool) -> R<Value> {
    let c = a.nuvem.cfg.lock().unwrap().clone();
    if !c.ligado {
        return Err("Ligue a biblioteca antes, em Ajustes".into());
    }
    let mut diz = String::new();
    if busca_nova {
        // primeiro sobe o que falta: quem abre a lista quer ver o que acabou de fazer
        let r = if a.painel.tocando.load(Relaxed) { Ok(0) } else { sobe(a, Duration::ZERO) }.and_then(|_| busca(a, &c));
        diz = r.as_ref().err().cloned().unwrap_or_default();
        anota(&a.nuvem, &r);
    }
    let dir = pasta(a)?;
    let l: Vec<NaLista> = std::fs::read(dir.join("lista.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let fichas: Vec<_> = a.bib.todas().into_iter().map(|f| (miolo(&config::tira(&f)), f)).collect();
    let mut v: Vec<Value> = l.iter().filter_map(|x| {
        let q = le_arquivo(&dir.join(format!("{}.multitrack", x.sha))).ok()?;
        let i = &q.musicas[0];
        let m = miolo(i);
        let aqui: Vec<Value> = fichas.iter().filter(|(_, f)| mesma(i, f)).map(|(h, f)| json!({"id": f.id, "igual": *h == m, "tem": config::tira(f).tem()})).collect();
        Some(json!({"sha": x.sha, "nome": i.nome, "tom": i.tom, "tem": i.tem(), "computador": q.computador, "meu": q.eu == c.eu, "quando": q.quando, "aqui": aqui}))
    }).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x["quando"].as_u64().unwrap_or(0)));
    Ok(json!({"itens": v, "erro": diz, "agora": agora()}))
}

/// Põe numa música o arquivo da biblioteca. De outra gravação, não entra.
pub fn usa(a: &App, id: &str, sha: &str, quais: Quais) -> R<Value> {
    if !sha_certo(sha) {
        return Err("Arquivo inválido".into());
    }
    let q = le_arquivo(&pasta(a)?.join(format!("{sha}.multitrack")))?;
    let f = a.ficha_de(id)?;
    if !mesma(&q.musicas[0], &f) {
        return Err(format!("Não dá para adicionar: a impressão digital é diferente. O arquivo \"{}\" é de outra gravação, não da \"{}\".", q.musicas[0].nome, f.nome));
    }
    crate::config_usa(a, id, &q.musicas[0], quais)
}

#[cfg(test)]
mod teste {
    use super::*;
    #[test]
    fn nomes_e_repositorios() {
        assert!(repo_certo("8localhost8/multitrack-biblioteca"));
        for r in ["", "a", "a/b/c", "a/b\nheader", "../x", "a/..", "a b/c", "a/b?x", "a/b\"c"] {
            assert!(!repo_certo(r), "{r}");
        }
        assert!(arq_certo("Emaus--0011223344--aabbccdd.multitrack"));
        assert!(!arq_certo("../a.multitrack") && !arq_certo("a/b.multitrack") && !arq_certo("a.json"));
        let i: Item = serde_json::from_value(json!({"nome": "Emaús (Ao Vivo) / 2", "duracao": 5, "faixas": [{"nome": "Voz", "quadros": 9}, {"nome": "Baixo", "quadros": 7}]})).unwrap();
        let mut j = i.clone();
        (j.nome, j.faixas) = ("Outro nome".into(), i.faixas.iter().rev().cloned().collect());
        assert_eq!(impressao(&i), impressao(&j));
        let n = arquivo_de(&i, "aabbccdd");
        assert!(n.starts_with("emaus-ao-vivo-2--") && arq_certo(&n), "{n}");
    }
}
