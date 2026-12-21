//! Nítido: melhora vídeos no próprio computador (Mac, Windows e Linux).
// No Windows a versão final abre sem janela de terminal.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod ai;
mod app;
mod assistente;
mod creditos;
mod effects;
mod ffmpeg;
mod img;
mod os;
mod pipeline;
mod player;
mod queue;
mod settings;
mod stab;
mod theme;

use eframe::egui;

/// Modo sem janela: `--export entrada saida [ajustes.json]`.
fn export(a: &[String]) -> Result<(), String> {
    let src = std::path::PathBuf::from(a.first().ok_or("faltou o vídeo")?);
    let out = std::path::PathBuf::from(a.get(1).ok_or("faltou a saída")?);
    let mut s: settings::Settings = match a.get(2) {
        Some(f) => serde_json::from_slice(&std::fs::read(f).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?,
        None => Default::default(),
    };
    s.fix();
    let info = ffmpeg::probe(&src, &[])?;
    let (health, auto) = pipeline::analyze(&src, &info, &s).ok_or("não consegui analisar")?;
    println!("{info:?}\n{health:?}\n{auto:?}");
    let t = std::time::Instant::now();
    let job = pipeline::Job { dur: info.duration, info, src, settings: s, auto, from: 0.0, out, gpu: true };
    let p = pipeline::Progress::default();
    std::thread::scope(|sc| {
        let h = sc.spawn(|| pipeline::run(&job, &p));
        while !h.is_finished() {
            std::thread::sleep(std::time::Duration::from_millis(1000));
            println!("{} {:.0}% {:?}", p.stage(), p.fraction() * 100.0, p.speed());
        }
        h.join().unwrap()
    })?;
    println!("pronto em {:.1}s; placa de vídeo {}", t.elapsed().as_secs_f32(), if p.gpu.load(std::sync::atomic::Ordering::Relaxed) { "usada" } else { "não usada" });
    Ok(())
}
/// Ícone do aplicativo, desenhado com a mesma forma do símbolo da janela.
fn icon() -> egui::IconData {
    const N: usize = 256;
    let mut rgba = vec![0u8; N * N * 4];
    for (i, p) in rgba.chunks_exact_mut(4).enumerate() {
        // Margem em volta, como nos outros ícones do sistema.
        let (x, y) = (((i % N) as f32 - 24.0) / 208.0 * 22.0, ((i / N) as f32 - 24.0) / 208.0 * 22.0);
        let (dx, dy) = ((5.0 - x).max(x - 17.0).max(0.0), (5.0 - y).max(y - 17.0).max(0.0));
        if dx * dx + dy * dy > 25.0 {
            continue;
        }
        let square = [(4.0, 12.0), (4.0, 15.5), (7.5, 15.5)].iter().any(|(a, b)| (*a..a + 2.7).contains(&x) && (*b..b + 2.7).contains(&y));
        let corner = x <= 18.0 && y >= 4.0 && x - 8.0 >= y - 4.0;
        let c = if square || corner { theme::ON_ACCENT } else { theme::ACCENT };
        p.copy_from_slice(&[c.r(), c.g(), c.b(), 255]);
    }
    egui::IconData { rgba, width: N as u32, height: N as u32 }
}

fn main() -> eframe::Result {
    log_panics();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|x| x.starts_with("--")) {
        os::attach_console();
    }
    if args.first().is_some_and(|x| x == "--detectar") {
        let found = assistente::detect();
        if found.is_empty() {
            println!("Nenhuma IA encontrada neste computador.");
        }
        let auto = assistente::auto_pick(&found).map(|f| f.provider);
        for f in &found {
            println!("{}{}: {}{}", if Some(f.provider) == auto { "* " } else { "  " }, f.provider.label(), f.detail, if f.model.is_empty() { String::new() } else { format!(" · modelo {}", f.model) });
        }
        return Ok(());
    }
    if args.first().is_some_and(|x| x == "--diagnostico") {
        println!("Nítido {} · {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH);
        println!("FFmpeg: {}", ffmpeg::tool("ffmpeg").map_or("não encontrado".into(), |p| p.display().to_string()));
        println!("Dados: {}", os::data_dir().display());
        for l in ai::diagnose() {
            println!("{l}");
        }
        return Ok(());
    }
    if let [cmd, file, wish @ ..] = &args[..] {
        if cmd == "--ajustar" {
            match adjust(std::path::Path::new(file), &wish.join(" ")) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
    }
    if args.first().is_some_and(|x| x == "--export") {
        if let Err(e) = export(&args[1..]) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if let [cmd, file] = &args[..] {
        if cmd == "--icon" {
            let i = icon();
            let ok = image::save_buffer(file, &i.rgba, i.width, i.height, image::ColorType::Rgba8);
            std::process::exit(if ok.is_ok() { 0 } else { 1 });
        }
    }
    let (mut files, mut shot, mut script) = (vec![], None, vec![]);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--screenshot" => shot = it.next().map(std::path::PathBuf::from),
            "--passos" => script = it.next().unwrap_or_default().split(';').filter(|s| !s.is_empty()).map(String::from).collect(),
            _ if a.starts_with('-') => {}
            _ => files.push(std::path::PathBuf::from(a)),
        }
    }
    let quiet = shot.is_some();
    // Primeiro pela placa (wgpu); se não der, por OpenGL, que funciona em máquinas virtuais e placas antigas.
    // NITIDO_DESENHO=glow força o segundo caminho.
    let glow_first = std::env::var("NITIDO_DESENHO").is_ok_and(|v| v == "glow");
    let order: &[eframe::Renderer] = if glow_first { &[eframe::Renderer::Glow] } else { &[eframe::Renderer::Wgpu, eframe::Renderer::Glow] };
    let mut result = Ok(());
    for (i, renderer) in order.iter().enumerate() {
        let (files, shot, script) = (files.clone(), shot.clone(), script.clone());
        result = eframe::run_native("Nítido", options(quiet, *renderer), Box::new(move |cc| Ok(Box::new(app::App::new(cc, files, shot, script)))));
        match &result {
            Err(e) if i + 1 < order.len() => eprintln!("A placa não abriu a janela ({e}); tentando por OpenGL."),
            _ => break,
        }
    }
    result
}

/// `--ajustar vídeo "pedido"`: pede os ajustes ao provedor escolhido nas preferências e mostra o resultado.
fn adjust(file: &std::path::Path, wish: &str) -> Result<(), String> {
    let prefs = settings::Prefs::load();
    let mut cfg = prefs.assistant.clone();
    if cfg.provider == assistente::Provider::Nenhum || !cfg.chosen {
        assistente::auto_choose(&mut cfg, &assistente::detect());
    }
    let cfg = &cfg;
    cfg.ready()?;
    let info = ffmpeg::probe(file, &[])?;
    let frames = assistente::frames(file, &info)?;
    let text = assistente::user_prompt(&info, None, &prefs.last, wish);
    println!("Perguntando a {} ({} quadros)…", cfg.provider.label(), frames.len());
    let reply = assistente::apply(&prefs.last, &assistente::ask(cfg, &frames, &text)?)?;
    println!("Explicação: {}", reply.explanation);
    println!("Mudou: {}", if reply.changed.is_empty() { "nada".into() } else { reply.changed.join(", ") });
    if !reply.ignored.is_empty() {
        println!("Ignorado: {}", reply.ignored.join(", "));
    }
    println!("{}", serde_json::to_string(&reply.settings).map_err(|e| e.to_string())?);
    Ok(())
}

/// Guarda a mensagem de qualquer erro interno em "erros.log", na pasta de dados, para o diagnóstico.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let f = os::data_dir().join("erros.log");
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let text = format!("[{when}] Nítido {}: {info}\n{}\n", env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        if let Ok(mut o) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
            use std::io::Write;
            let _ = o.write_all(text.as_bytes());
        }
        default(info);
    }));
}

fn options(quiet: bool, renderer: eframe::Renderer) -> eframe::NativeOptions {
    let mut view = egui::ViewportBuilder::default().with_title("Nítido").with_app_id("nitido").with_inner_size([1440.0, 900.0]).with_min_inner_size([1100.0, 680.0]).with_icon(icon());
    if quiet {
        view = view.with_active(false);
        #[cfg(target_os = "windows")]
        {
            view = view.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport: view, renderer, ..Default::default() };
    #[cfg(target_os = "macos")]
    if quiet {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }
    options
}
