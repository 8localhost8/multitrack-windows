fn main() {
    println!("cargo:rerun-if-changed=terceiros");
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=vozes");
    cc::Build::new().cpp(true).std("c++17").file("terceiros/tom.cpp").include("terceiros").opt_level(3).warnings(false).cpp_link_stdlib(None).compile("tom");
    // C++ embutido no programa, para não precisar de outra DLL
    let c = std::process::Command::new("clang++").arg("-print-file-name=libc++.a").output().expect("falta o clang++ (llvm-mingw)");
    let lib = std::path::PathBuf::from(String::from_utf8_lossy(&c.stdout).trim().to_string());
    println!("cargo:rustc-link-search=native={}", lib.parent().unwrap().display());
    println!("cargo:rustc-link-lib=static=c++");
    tauri_build::build()
}
