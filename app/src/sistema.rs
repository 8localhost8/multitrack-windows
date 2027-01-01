//! O que o programa faz com o computador onde mora: atualizar, abrir de novo e iniciar junto com o Linux.

use crate::biblioteca::R;
use crate::App;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::Arc;
use std::time::Duration;

const VERSAO: &str = env!("CARGO_PKG_VERSION");
const DE: &str = "https://github.com/8localhost8/multitrack-windows/releases/latest/download/";
#[cfg(not(windows))]
const AJUDANTE: &str = "/usr/lib/multitrack/atualiza";
/// a versão que não abriu direito e foi desfeita
#[cfg(not(windows))]
const FALHOU: &str = "/var/lib/multitrack/falhou";
/// a mesma coisa no Windows, na pasta das músicas
#[cfg(windows)]
pub const FALHOU_AQUI: &str = "versao-que-falhou.txt";
/// o laço em /usr/bin/multitrack abre de novo quando o programa sai com este código
pub const REABRE: i32 = 75;

#[derive(Default)]
pub struct Atualizacao {
    pub versao: String,
    /// "" = nada a dizer
    pub fase: &'static str,
    pub texto: String,
    /// disseram "agora não": só volta quando o programa reabrir
    pub nao: bool,
    pub falhou: String,
}

fn partes(v: &str) -> Option<Vec<u32>> {
    let v: Vec<u32> = v.split('.').map(|x| (x.len() < 6).then(|| x.parse().ok()).flatten()).collect::<Option<_>>()?;
    (2..=4).contains(&v.len()).then_some(v)
}
/// Compara por número: 0.10.0 é maior que 0.9.0.
fn maior(a: &str, b: &str) -> bool {
    match (partes(a), partes(b)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

pub fn mostra(a: &App, tocando: bool) -> Value {
    let g = a.atualizacao.lock().unwrap();
    let parado = matches!(g.fase, "disponivel" | "erro");
    if g.fase.is_empty() || (parado && tocando) || (g.fase == "disponivel" && g.nao) {
        return Value::Null;
    }
    json!({"versao": g.versao, "fase": g.fase, "texto": g.texto, "link": cfg!(windows).then(|| format!("{DE}Instalar-Multitrack.exe"))})
}
fn poe(a: &App, fase: &'static str, texto: &str) {
    let mut g = a.atualizacao.lock().unwrap();
    (g.fase, g.texto) = (fase, texto.into());
}

/// Um arquivo da versão publicada. No teste vem da pasta de `MULTITRACK_ATUALIZACAO`, nunca da internet.
pub fn pega(nome: &str, max: usize, segundos: u32) -> R<Vec<u8>> {
    if crate::rede::de_teste() {
        let p = PathBuf::from(std::env::var_os("MULTITRACK_ATUALIZACAO").ok_or("sem internet no teste")?);
        return std::fs::read(if nome == "Multitrack-Linux.txt" { p } else { p.with_file_name(nome) }).map_err(|e| e.to_string());
    }
    crate::analise::baixa(&format!("{DE}{nome}"), max, segundos)
}
fn a_mais_nova() -> R<String> {
    let b = pega("Multitrack-Linux.txt", 1000, 30)?;
    let t = String::from_utf8_lossy(&b);
    let v = t.split_whitespace().next().filter(|v| partes(v).is_some()).ok_or("Resposta estranha do GitHub")?;
    // há versões só para Linux: no Windows só avisa se o instalador dele também saiu
    if cfg!(windows) && !crate::rede::de_teste() && maior(v, VERSAO) {
        pega("SHA256SUMS.txt", 10_000, 30).map_err(|_| "Ainda não saiu para o Windows")?;
    }
    Ok(v.into())
}
fn anota(a: &App, v: &str, de_novo: bool) -> Option<String> {
    let mut g = a.atualizacao.lock().unwrap();
    if !maior(v, VERSAO) || v == g.falhou {
        return None;
    }
    g.versao = v.into();
    if !matches!(g.fase, "baixando" | "instalando") && (g.fase.is_empty() || de_novo) {
        (g.fase, g.texto) = ("disponivel", String::new());
        g.nao &= !de_novo;
    }
    Some(v.into())
}
/// Pedida em Ajustes: volta a avisar mesmo quem disse "agora não".
pub fn procura(a: &App) -> R<Value> {
    let nova = anota(a, &a_mais_nova()?, true);
    Ok(json!({"versao": VERSAO, "nova": nova}))
}
/// Uma vez por abertura, em segundo plano. Sem internet, insiste calada: o Wi-Fi pode subir depois.
pub fn vigia(a: Arc<App>) {
    #[cfg(windows)]
    let f = a.arq(FALHOU_AQUI);
    #[cfg(not(windows))]
    let f = FALHOU;
    let f = std::fs::read_to_string(f).unwrap_or_default().trim().to_string();
    if maior(&f, VERSAO) {
        a.atualizacao.lock().unwrap().falhou = f.clone();
        if a.le("inicio.json")["falhou"] != f.as_str() {
            a.atualizacao.lock().unwrap().versao = f.clone();
            poe(&a, "erro", &format!("A versão {f} não abriu direito. Voltei para a {VERSAO}."));
            let _ = guarda(&a, "falhou", json!(f));
        }
    }
    std::thread::spawn(move || {
        for s in [3, 10, 20, 30, 60, 60, 120, 300].into_iter().chain(std::iter::repeat(900)) {
            std::thread::sleep(Duration::from_secs(s));
            if let Ok(v) = a_mais_nova() {
                if anota(&a, &v, false).is_some() {
                    a.avisa_telas("");
                }
                return;
            }
        }
    });
}

pub fn atualiza(a: &Arc<App>, sim: bool, eu: &str) -> R<()> {
    if !sim {
        let mut g = a.atualizacao.lock().unwrap();
        match g.fase {
            "disponivel" => g.nao = true,
            "erro" => {
                g.nao = true;
                (g.fase, g.texto) = (if g.versao.is_empty() || g.versao == g.falhou { "" } else { "disponivel" }, String::new());
            }
            _ => {}
        }
        return Ok(());
    }
    if a.painel.tocando.load(SeqCst) {
        return Err("Pare a música antes de atualizar".into());
    }
    a.livre(eu)?;
    let vez = a.vez()?;
    {
        let mut g = a.atualizacao.lock().unwrap();
        if g.versao.is_empty() || g.versao == g.falhou {
            return Err("Não há versão nova".into());
        }
        (g.fase, g.texto) = ("baixando", String::new());
    }
    a.avisa_telas("");
    let a = a.clone();
    #[cfg(windows)]
    std::thread::spawn(move || {
        let _vez = vez;
        let cod = troca_no_windows(&a).err().unwrap_or(0);
        acabou(&a, Some(cod));
    });
    #[cfg(not(windows))]
    // o pkexec recusa se o programa que o chamou já fechou: espera até o fim, sem prazo
    std::thread::spawn(move || {
        let _vez = vez;
        let r = std::process::Command::new("/usr/bin/pkexec").args(["--disable-internal-agent", AJUDANTE]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn();
        let cod = r.ok().and_then(|mut f| {
            let (sai, entra) = (f.stdout.take()?, f.stdin.take()?);
            conversa(&a, std::io::BufReader::new(sai), entra);
            f.wait().ok()?.code()
        });
        acabou(&a, cod);
    });
    Ok(())
}
/// Primeiro tranca o play, depois olha: assim ninguém começa no meio.
fn tranca(a: &App) -> bool {
    a.instalando.store(true, SeqCst);
    std::thread::sleep(Duration::from_millis(if cfg!(test) { 0 } else { 300 }));
    let pode = !a.painel.tocando.load(SeqCst) && !a.ocupada("");
    if !pode {
        a.instalando.store(false, SeqCst);
    }
    pode
}
#[cfg(windows)]
fn troca_no_windows(a: &App) -> Result<(), i32> {
    crate::troca::prepara()?;
    if !tranca(a) {
        return Err(17);
    }
    poe(a, "instalando", "");
    a.avisa_telas("");
    std::thread::sleep(Duration::from_millis(1500)); // dá tempo de o aviso chegar nas telas
    let v = a.atualizacao.lock().unwrap().versao.clone();
    crate::troca::entrega(a, &v)
}
/// Acompanha as fases do ajudante. No "pronto" tudo já foi baixado: só deixa instalar se ninguém estiver usando.
#[cfg_attr(windows, allow(dead_code))]
fn conversa(a: &App, sai: impl BufRead, entra: impl Write) {
    let mut entra = Some(entra);
    for l in sai.lines().map_while(Result::ok) {
        match l.trim() {
            "pronto" => {
                if !tranca(a) || entra.as_mut().is_none_or(|e| e.write_all(b"pode\n").and_then(|_| e.flush()).is_err()) {
                    a.instalando.store(false, SeqCst);
                    entra = None; // o ajudante desiste ao ver a entrada fechar
                }
            }
            "instalando" => {
                poe(a, "instalando", "");
                a.avisa_telas("");
            }
            _ => {}
        }
    }
}
fn acabou(a: &App, cod: Option<i32>) {
    if cod == Some(0) {
        return sai(a, false);
    }
    a.instalando.store(false, SeqCst);
    let m = match cod {
        Some(10) => "O programa já está na versão mais nova.",
        Some(11) => "Sem internet, ou o download parou no meio. Tente de novo.",
        Some(12) => "O arquivo baixado veio com defeito e foi descartado. Tente de novo.",
        Some(14) => "O Linux está instalando outra coisa. Tente de novo daqui a alguns minutos.",
        Some(15) => "Falta espaço no disco do computador para atualizar.",
        Some(16) => "Já existe uma atualização em andamento.",
        Some(17) => "Começaram a usar o programa e a atualização esperou. Tente de novo com a música parada.",
        Some(18) => "Não consegui guardar a versão atual para poder voltar, então não atualizei. Tente de novo.",
        Some(19) => "Essa versão já foi tentada e não abriu direito. Espere a próxima.",
        Some(20) => "Não consigo gravar na pasta do programa. Atualize pelo instalador.",
        Some(126 | 127) => "O Linux não deu permissão para atualizar. Atualize no próprio computador.",
        _ => "Não consegui atualizar. A versão de antes continua funcionando.",
    };
    poe(a, "erro", m);
    a.avisa_telas("");
}

/// Fecha e abre de novo, na mesma música.
pub fn reinicia(a: &App, eu: &str) -> R<()> {
    if a.painel.tocando.load(SeqCst) {
        return Err("Pare a música antes de reiniciar".into());
    }
    a.livre(eu)?;
    if a.importando.load(Relaxed) {
        return Err("Espere terminar o que já está em andamento".into());
    }
    if cfg!(target_os = "linux") && std::env::var_os("MULTITRACK_LACO").is_none() {
        return Err("Aberto assim, o programa não consegue voltar sozinho. Feche e abra no computador.".into());
    }
    sai(a, true);
    Ok(())
}
/// Um defeito com uma trava na mão deixa o painel morto com o programa vivo, e aí ninguém o abre de novo.
/// Assim que a música parar, sai para voltar inteiro.
pub fn cuida(a: Arc<App>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        if tem_que_voltar(&a) {
            return sai(&a, true);
        }
    });
}
fn tem_que_voltar(a: &App) -> bool {
    let doente = a.aberta.is_poisoned() || a.disco.is_poisoned() || a.reps.is_poisoned() || a.previa.is_poisoned() || a.play.is_poisoned() || a.tx.is_poisoned() || a.mudancas.is_poisoned()
        || a.editor.is_poisoned() || a.progresso.is_poisoned() || a.solos.is_poisoned() || a.pedidos.is_poisoned() || a.depois.is_poisoned() || a.feito.is_poisoned() || a.pasta.is_poisoned()
        || a.mandou.is_poisoned() || a.atualizacao.is_poisoned() || a.tocou.is_poisoned() || a.importou.is_poisoned() || a.vozes.is_poisoned() || a.justas.is_poisoned() || a.pads.is_poisoned()
        || a.lugares.is_poisoned() || a.ctl.musica.is_poisoned() || a.holy.cfg.is_poisoned() || a.holy.letra.is_poisoned() || a.holy.aberta.is_poisoned() || a.holy.titulo.is_poisoned();
    doente && !a.painel.tocando.load(SeqCst) && !a.instalando.load(SeqCst)
}
/// `volta`: no Windows, este mesmo programa se reabre. Numa atualização quem abre é o ajudante.
fn sai(a: &App, volta: bool) {
    // depois de um defeito a trava pode ter ficado marcada: sair tem que funcionar assim mesmo
    let id = a.aberta.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|x| x.0.id.clone());
    let _ = crate::biblioteca::grava(&a.arq("volta.json"), json!({"id": id}).to_string().as_bytes());
    let Some(j) = a.janela.get().cloned() else { return };
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400)); // a resposta ainda precisa chegar na tela
        if cfg!(windows) && volta {
            return j.request_restart();
        }
        j.exit(REABRE);
        // a janela travada não pode prender o programa
        std::thread::sleep(Duration::from_secs(5));
        std::process::exit(REABRE);
    });
}

/// `inicio.json`: escolhas deste computador.
fn guarda(a: &App, k: &str, v: Value) -> R<()> {
    let _r = a.reps.lock().unwrap();
    let mut x = a.le("inicio.json");
    if !x.is_object() {
        x = json!({});
    }
    x[k] = v;
    crate::biblioteca::grava(&a.arq("inicio.json"), x.to_string().as_bytes())
}

/// Onde o Linux guarda o que abre junto com ele. Teste só mexe em pasta de teste.
fn autostart() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let casa = if crate::rede::de_teste() { None } else { std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")) };
    xdg.or(casa).map(|p| p.join("autostart"))
}
fn ligado(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("multitrack.desktop")).is_ok_and(|t| !t.lines().any(|l| l.trim().eq_ignore_ascii_case("hidden=true")))
}
fn poe_inicio(dir: &Path, sim: bool) -> R<()> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let t = format!("[Desktop Entry]\nType=Application\nName=Multitrack\nExec=/usr/bin/multitrack\nIcon=multitrack\nTerminal=false\nHidden={}\n", !sim);
    crate::biblioteca::grava(&dir.join("multitrack.desktop"), t.as_bytes())
}
pub fn inicia_junto(_: &App) -> Value {
    autostart().map_or(Value::Null, |d| json!(ligado(&d)))
}
pub fn muda_inicio(a: &App, sim: bool) -> R<Value> {
    let d = autostart().ok_or("Isso só existe no Linux")?;
    poe_inicio(&d, sim)?;
    guarda(a, "iniciaJunto", json!(sim))?;
    Ok(json!({"iniciaJunto": ligado(&d)}))
}
/// Na primeira abertura fica ligado. Depois vale a escolha da pessoa, mesmo que tenha apagado o arquivo.
pub fn primeira_vez(a: &App) {
    let instalado = std::env::var_os("MULTITRACK_LACO").is_some() || crate::rede::de_teste();
    if let Some(d) = autostart().filter(|_| instalado && !a.le("inicio.json")["iniciaJunto"].is_boolean()) {
        let ja = d.join("multitrack.desktop").exists();
        if ja || poe_inicio(&d, true).is_ok() {
            let _ = guarda(a, "iniciaJunto", json!(ligado(&d)));
        }
    }
}

/// Desliga o computador. Só no Linux, que fica escondido e é operado só pelo painel.
/// Quem está com a sessão aberta no próprio computador não precisa de senha.
#[cfg(target_os = "linux")]
pub fn desliga() -> R<()> {
    if cfg!(test) {
        return Err("nos testes o computador não desliga".into());
    }
    let mut diz = String::new();
    for c in [["systemctl", "--no-ask-password", "poweroff"], ["loginctl", "--no-ask-password", "poweroff"], ["shutdown", "-h", "now"]] {
        match std::process::Command::new("timeout").arg("10").args(c).stdin(std::process::Stdio::null()).output() {
            Ok(o) if o.status.success() => return Ok(()),
            Ok(o) if diz.is_empty() => diz = String::from_utf8_lossy(&o.stderr).trim().chars().take(200).collect(),
            Err(e) if diz.is_empty() => diz = e.to_string(),
            _ => {}
        }
    }
    Err(format!("O Linux não deixou desligar por aqui. {diz}"))
}
#[cfg(not(target_os = "linux"))]
pub fn desliga() -> R<()> {
    Err("Desligar por aqui só funciona no Linux".into())
}

#[cfg(test)]
mod teste {
    use super::*;
    use std::time::Instant;

    fn app(nome: &str) -> (crate::explorador::teste::Casa, App) {
        let (c, _) = crate::explorador::teste::casa(nome);
        let a = App::novo(c.0.join("app")).unwrap().0;
        (c, a)
    }

    #[test]
    fn versoes_por_numero() {
        for (a, b, r) in [("0.10.0", "0.9.0", true), ("0.9.9", "0.10.0", false), ("1.0", "0.99.9", true), ("0.10.0", "0.10.0", false), ("lixo", "0.1", false), ("9999999.0", "0.1", false), ("", "0.1", false)] {
            assert_eq!(maior(a, b), r, "{a} {b}");
        }
    }
    #[test]
    fn aviso_aparece_e_some() {
        let (_c, a) = app("aviso");
        assert_eq!(anota(&a, "0.1.0", false), None);
        assert!(mostra(&a, false).is_null());
        assert_eq!(anota(&a, "99.0.0", false).as_deref(), Some("99.0.0"));
        let v = mostra(&a, false);
        assert_eq!((&v["versao"], &v["fase"], v["link"].is_string()), (&json!("99.0.0"), &json!("disponivel"), cfg!(windows)));
        assert!(mostra(&a, true).is_null(), "não aparece com música tocando");
        let a = Arc::new(a);
        atualiza(&a, false, "x").unwrap();
        assert!(mostra(&a, false).is_null());
        anota(&a, "99.0.0", false);
        assert!(mostra(&a, false).is_null(), "disse não: só volta ao reabrir");
        anota(&a, "99.0.0", true);
        assert_eq!(mostra(&a, false)["fase"], "disponivel");
        a.painel.tocando.store(true, Relaxed);
        assert!(atualiza(&a, true, "x").is_err());
        a.atualizacao.lock().unwrap().falhou = "99.0.0".into();
        assert_eq!(anota(&a, "99.0.0", true), None);
        assert!(anota(&a, "99.0.1", true).is_some());
    }
    #[test]
    fn ajudante_so_instala_com_tudo_parado() {
        let (_c, a) = app("ajudante");
        let fala = |a: &App| {
            let mut o = vec![];
            conversa(a, &b"baixando\npronto\ninstalando\n"[..], &mut o);
            o
        };
        a.painel.tocando.store(true, Relaxed);
        assert!(fala(&a).is_empty() && !a.instalando.load(Relaxed));
        a.painel.tocando.store(false, Relaxed);
        *a.editor.lock().unwrap() = Some(("alguém".into(), Instant::now()));
        assert!(fala(&a).is_empty());
        *a.editor.lock().unwrap() = None;
        assert_eq!(fala(&a), b"pode\n");
        assert!(a.instalando.load(Relaxed) && a.atualizacao.lock().unwrap().fase == "instalando");
        assert!(crate::faz(&a, "toca", None).unwrap_err().contains("atualização"));
        acabou(&a, Some(13));
        assert!(mostra(&a, false)["texto"].as_str().unwrap().contains("versão de antes") && crate::faz(&a, "toca", None).is_ok());
        // deu certo: guarda a música para reabrir nela
        acabou(&a, Some(0));
        assert!(a.arq("volta.json").is_file());
    }
    #[test]
    fn inicio_junto_no_arquivo_do_linux() {
        let (c, _) = crate::explorador::teste::casa("autostart");
        let d = c.0.join("autostart");
        assert!(!ligado(&d));
        poe_inicio(&d, true).unwrap();
        assert!(ligado(&d));
        poe_inicio(&d, false).unwrap();
        assert!(!ligado(&d));
    }
    #[test]
    fn defeito_com_trava_na_mao_faz_voltar() {
        let (_c, a) = app("doente");
        let a = Arc::new(a);
        a.bib.cria("Uma", "G", 120.0, 4, 4, 4).unwrap();
        crate::abre(&a, "Uma").unwrap();
        assert!(!tem_que_voltar(&a));
        let b = a.clone();
        let _ = std::thread::spawn(move || {
            let _g = b.aberta.lock().unwrap();
            let _d = b.disco.lock();
            panic!("de propósito");
        }).join();
        a.painel.tocando.store(true, SeqCst);
        assert!(!tem_que_voltar(&a), "nunca no meio da música");
        a.painel.tocando.store(false, SeqCst);
        assert!(tem_que_voltar(&a));
        sai(&a, true);
        assert_eq!(a.le("volta.json")["id"], "Uma");
    }
}
