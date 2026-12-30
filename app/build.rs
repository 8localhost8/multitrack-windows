/// `telas/tela.js` tem o código das duas telas. Cada tema fica com as linhas comuns e as dele.
fn telas() {
    let tudo = std::fs::read_to_string("telas/tela.js").expect("falta telas/tela.js");
    for (tema, sai) in [("normal", "ui/tela.js"), ("mesa", "ui/mesa/tela.js")] {
        let (mut t, mut de) = (String::from("// feito pelo build.rs: mude em telas/tela.js\n"), "");
        for l in tudo.lines() {
            match l.strip_prefix("//#") {
                Some(m @ ("normal" | "mesa")) => de = m,
                Some("fim") => de = "",
                Some(m) => panic!("marca desconhecida em telas/tela.js: {m}"),
                None if de.is_empty() || de == tema => t.extend([l, "\n"]),
                None => {}
            }
        }
        assert!(de.is_empty(), "falta //#fim em telas/tela.js");
        if std::fs::read_to_string(sai).ok().as_deref() != Some(&t) {
            std::fs::write(sai, t).expect("não consegui gravar a tela");
        }
    }
}

fn main() {
    telas();
    println!("cargo:rerun-if-changed=telas");
    println!("cargo:rerun-if-changed=terceiros");
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=vozes");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|s| s == "windows");
    let mut tom = cc::Build::new();
    tom.cpp(true).std("c++17").file("terceiros/tom.cpp").include("terceiros").opt_level(3).warnings(false);
    if windows {
        // no Windows (llvm-mingw) o C++ vai embutido no programa, para não precisar de outra DLL
        tom.cpp_link_stdlib(None).compile("tom");
        let c = std::process::Command::new("clang++").arg("-print-file-name=libc++.a").output().expect("falta o clang++ (llvm-mingw)");
        let lib = std::path::PathBuf::from(String::from_utf8_lossy(&c.stdout).trim().to_string());
        println!("cargo:rustc-link-search=native={}", lib.parent().unwrap().display());
        println!("cargo:rustc-link-lib=static=c++");
    } else {
        // no Linux usa a biblioteca padrão do sistema (libstdc++)
        tom.compile("tom");
    }
    tauri_build::build()
}
