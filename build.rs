//! No Windows, coloca o ícone e o nome do programa dentro do .exe.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=recursos/nitido.rc");
    println!("cargo:rerun-if-changed=recursos/nitido.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("recursos.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let made = Command::new(&windres).args(["-O", "coff", "-I", "recursos", "-i", "recursos/nitido.rc", "-o"]).arg(&out).status();
    match made {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", out.display()),
        _ => println!("cargo:warning=O .exe vai sair sem ícone: {windres} não foi encontrado."),
    }
}
