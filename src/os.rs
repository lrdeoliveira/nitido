//! O que muda entre Mac, Windows e Linux: pastas, nomes, atalhos e como abrir arquivos.
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "macos")]
pub const NAME: &str = "Mac";
#[cfg(windows)]
pub const NAME: &str = "computador";
#[cfg(all(unix, not(target_os = "macos")))]
pub const NAME: &str = "computador";

/// Onde a pessoa vê os arquivos.
#[cfg(target_os = "macos")]
pub const FILES: &str = "Finder";
#[cfg(windows)]
pub const FILES: &str = "Explorador de Arquivos";
#[cfg(all(unix, not(target_os = "macos")))]
pub const FILES: &str = "gerenciador de arquivos";

/// Tecla dos atalhos, como aparece no texto.
#[cfg(target_os = "macos")]
pub const CMD: &str = "⌘";
#[cfg(not(target_os = "macos"))]
pub const CMD: &str = "Ctrl+";

/// Como instalar o FFmpeg quando ele falta.
#[cfg(target_os = "macos")]
pub const FFMPEG_HINT: &str = "Instale com o Homebrew (brew install ffmpeg) e abra o aplicativo de novo.";
#[cfg(windows)]
pub const FFMPEG_HINT: &str = "Ele vem na pasta \"ferramentas\" do Nítido. Instale o Nítido de novo para recuperá-lo.";
#[cfg(all(unix, not(target_os = "macos")))]
pub const FFMPEG_HINT: &str = "Ele vem junto do Nítido. Baixe o Nítido de novo ou instale o pacote ffmpeg do seu sistema.";

/// Pasta do programa.
pub fn app_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default()
}

/// Pasta com a biblioteca de IA (Windows e Linux).
#[cfg(not(target_os = "macos"))]
pub fn ai_dir() -> PathBuf {
    let d = app_dir();
    [d.join("ia"), d.join("../lib/nitido/ia")].into_iter().find(|p| p.is_dir()).unwrap_or_else(|| d.join("ia"))
}

/// Onde ficam preferências, presets e as IAs adicionadas.
pub fn data_dir() -> PathBuf {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    // Outra pasta, para testes ou para levar o Nítido num pendrive.
    if let Some(d) = env("NITIDO_DADOS") {
        return d;
    }
    #[cfg(target_os = "macos")]
    let d = env("HOME").unwrap_or_default().join("Library/Application Support/Nitido");
    #[cfg(windows)]
    let d = env("APPDATA").or_else(|| env("USERPROFILE").map(|h| h.join("AppData/Roaming"))).unwrap_or_default().join("Nitido");
    #[cfg(all(unix, not(target_os = "macos")))]
    let d = env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).unwrap_or_default().join("nitido");
    d
}

/// Programas auxiliares não abrem janela de terminal no Windows.
pub fn quiet(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Abre o arquivo no programa padrão ou mostra onde ele está.
pub fn open(target: &Path, reveal: bool) {
    #[cfg(target_os = "macos")]
    let mut c = {
        let mut c = Command::new("open");
        if reveal {
            c.arg("-R");
        }
        c.arg(target);
        c
    };
    #[cfg(windows)]
    let mut c = {
        let mut c = Command::new("explorer");
        if reveal && target.is_file() {
            use std::os::windows::process::CommandExt;
            c.raw_arg(format!("/select,\"{}\"", target.display()));
        } else {
            c.arg(target);
        }
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut c = {
        // Os gerenciadores de arquivos do Linux não têm um jeito comum de destacar o arquivo: abre a pasta.
        let place = if reveal && target.is_file() { target.parent().unwrap_or(target) } else { target };
        let mut c = Command::new("xdg-open");
        c.arg(place);
        c
    };
    let _ = c.spawn();
}

/// No Windows o programa não tem terminal; no modo sem janela, usa o de quem chamou.
pub fn attach_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(pid: u32) -> i32;
        }
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// No Windows, faz as bibliotecas da pasta "ia" acharem as vizinhas (o ONNX Runtime procura o DirectML.dll).
#[cfg(windows)]
pub fn library_folder(dir: &Path) {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDllDirectoryW(path: *const u16) -> i32;
    }
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe {
        SetDllDirectoryW(wide.as_ptr());
    }
}
