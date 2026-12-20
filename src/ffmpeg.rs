//! Leitura e gravação de vídeo pelo FFmpeg: o que vem junto do aplicativo ou o instalado no sistema.
use crate::settings::*;
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

/// Procura uma ferramenta: junto do aplicativo, depois nos lugares comuns do sistema, depois no PATH.
pub fn tool(name: &'static str) -> Option<PathBuf> {
    static FOUND: OnceLock<Mutex<std::collections::HashMap<&'static str, PathBuf>>> = OnceLock::new();
    let cache = FOUND.get_or_init(Default::default);
    if let Some(p) = cache.lock().unwrap().get(name) {
        return Some(p.clone());
    }
    let d = crate::os::app_dir();
    let mut dirs = vec![d.join("ferramentas"), d.join("ferramentas/bin"), d.join("../lib/nitido/ferramentas/bin"), d.join("../Resources"), d];
    if cfg!(target_os = "macos") {
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    }
    dirs.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let p = dirs.into_iter().map(|d| d.join(&file)).find(|p| p.is_file())?;
    cache.lock().unwrap().insert(name, p.clone());
    Some(p)
}

pub fn command(name: &'static str) -> Result<Command, String> {
    let p = tool(name).ok_or_else(|| format!("O FFmpeg não foi encontrado neste {}. {}", crate::os::NAME, crate::os::FFMPEG_HINT))?;
    let mut c = Command::new(p);
    c.stdin(Stdio::null());
    crate::os::quiet(&mut c);
    Ok(c)
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub w: usize,
    pub h: usize,
    pub fps: f64,
    pub duration: f64,
    pub codec: String,
    pub pix_fmt: String,
    pub bitrate: f64,
    pub audio: Option<String>,
    pub interlaced: bool,
    pub transfer: String,
    pub space: String,
    /// Argumentos extras antes de `-i` (sequências de imagens).
    pub input: Vec<String>,
    pub square_pixels: bool,
}
impl Info {
    pub fn is_hdr(&self) -> bool {
        matches!(self.transfer.as_str(), "smpte2084" | "arib-std-b67")
    }
}

fn ratio(s: &str) -> Option<f64> {
    let (a, b) = s.split_once(['/', ':'])?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

pub fn probe(path: &Path, input: &[String]) -> Result<Info, String> {
    if !path.exists() && input.is_empty() {
        return Err("Este arquivo não existe mais nesse lugar.".into());
    }
    let out = command("ffprobe")?
        .args(["-v", "error", "-print_format", "json", "-show_streams", "-show_format"])
        .args(input)
        .arg("-i")
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|_| "Não consegui ler este arquivo.".to_string())?;
    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    let vs = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1)
        .ok_or("Este arquivo não tem vídeo.")?;
    let text = |k: &str| vs[k].as_str().unwrap_or("").to_string();
    let num = |x: &Value| x.as_str().and_then(|s| s.parse::<f64>().ok());
    let (mut w, mut h) = (vs["width"].as_u64().unwrap_or(0) as f64, vs["height"].as_u64().unwrap_or(0) as f64);
    if w < 2.0 || h < 2.0 {
        return Err("Não consegui descobrir o tamanho do vídeo.".into());
    }
    let sar = ratio(&text("sample_aspect_ratio")).unwrap_or(1.0);
    let square = (sar - 1.0).abs() < 0.002;
    if !square {
        w = (w * sar).round();
    }
    let rot = vs["side_data_list"].as_array().into_iter().flatten().find_map(|s| s["rotation"].as_f64()).unwrap_or(0.0);
    if (rot.abs() - 90.0).abs() < 1.0 || (rot.abs() - 270.0).abs() < 1.0 {
        std::mem::swap(&mut w, &mut h);
    }
    let fps = ratio(&text("avg_frame_rate")).or_else(|| ratio(&text("r_frame_rate"))).unwrap_or(30.0).clamp(1.0, 480.0);
    let duration = num(&vs["duration"]).or_else(|| num(&v["format"]["duration"])).unwrap_or(0.0).max(1.0 / fps);
    let audio = streams.iter().find(|s| s["codec_type"] == "audio").and_then(|s| s["codec_name"].as_str()).map(String::from);
    Ok(Info {
        w: w as usize,
        h: h as usize,
        fps,
        duration,
        codec: text("codec_name"),
        pix_fmt: text("pix_fmt"),
        bitrate: num(&vs["bit_rate"]).or_else(|| num(&v["format"]["bit_rate"])).unwrap_or(0.0),
        audio,
        interlaced: matches!(text("field_order").as_str(), "tt" | "bb" | "tb" | "bt"),
        transfer: text("color_transfer"),
        space: text("color_space"),
        input: input.to_vec(),
        square_pixels: square,
    })
}

/// A partir de uma imagem da sequência, acha o padrão de nomes: (arquivo com %0Nd, argumentos de entrada).
pub fn sequence(first: &Path, fps: f64) -> Option<(PathBuf, Vec<String>)> {
    let stem = first.file_stem()?.to_str()?;
    let ext = first.extension()?.to_str()?;
    let digits = stem.len() - stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let (prefix, _) = stem.split_at(stem.len() - digits);
    let start = std::fs::read_dir(first.parent()?)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().into_string().ok()?;
            n.strip_prefix(prefix)?.strip_suffix(ext)?.strip_suffix('.')?.parse::<u64>().ok()
        })
        .min()?;
    let pattern = first.with_file_name(format!("{}%0{digits}d.{ext}", prefix.replace('%', "%%")));
    let args = ["-f", "image2", "-framerate", &fps.to_string(), "-start_number", &start.to_string()].map(String::from);
    Some((pattern, args.to_vec()))
}

/// O que sai da leitura, depois de desentrelaçar e cortar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub w: usize,
    pub h: usize,
    pub fps: f64,
}

pub fn geometry(info: &Info, s: &Settings) -> Geometry {
    let cw = (info.w as f64 * (1.0 - s.crop[0] - s.crop[2]) as f64).max(16.0);
    let ch = (info.h as f64 * (1.0 - s.crop[1] - s.crop[3]) as f64).max(16.0);
    let fps = match s.scan {
        Scan::Progressivo => info.fps,
        Scan::Entrelacado if s.double_rate => info.fps * 2.0,
        Scan::Entrelacado => info.fps,
        Scan::Telecine => info.fps * 0.8,
    };
    Geometry { w: (cw / 2.0).round() as usize * 2, h: (ch / 2.0).round() as usize * 2, fps }
}

/// Filtros aplicados na leitura.
fn filters(info: &Info, s: &Settings, tune: Option<&Tune>, g: Geometry) -> Vec<String> {
    let mut f: Vec<String> = vec![];
    match s.scan {
        Scan::Progressivo => {}
        Scan::Entrelacado => f.push(format!("bwdif=mode={}:deint=all", if s.double_rate { 1 } else { 0 })),
        Scan::Telecine => f.push("fieldmatch,yadif=deint=interlaced,decimate".into()),
    }
    f.push(format!("fps={}", g.fps));
    if let Some(t) = tune {
        if t.compression > 0.5 {
            let c = t.compression / 100.0;
            let kind = if c > 0.45 { "strong" } else { "weak" };
            f.push(format!("deblock=filter={kind}:block=8:alpha={:.4}:beta={:.4}:gamma={:.4}:delta={:.4}", 0.02 + 0.12 * c, 0.01 + 0.07 * c, 0.01 + 0.07 * c, 0.01 + 0.07 * c));
        }
        if t.noise > 0.5 {
            let n = t.noise / 100.0;
            f.push(format!("hqdn3d={:.2}:{:.2}:{:.2}:{:.2}", 5.0 * n, 4.0 * n, 9.0 * n, 8.0 * n));
        }
    }
    let mut scale = String::new();
    if !info.square_pixels {
        scale += &format!("w={}:h={}:", info.w, info.h);
    }
    if matches!(info.space.as_str(), "" | "unknown") && !info.pix_fmt.contains("rgb") && !info.pix_fmt.contains("gbr") {
        scale += if info.h >= 720 { "in_color_matrix=bt709:" } else { "in_color_matrix=bt601:" };
    }
    f.push(format!("scale={scale}flags=accurate_rnd+full_chroma_int+full_chroma_inp"));
    f.push("format=rgb48le".into());
    if s.crop.iter().any(|v| *v > 0.0) || g.w != info.w || g.h != info.h {
        let x = (info.w as f32 * s.crop[0]).round() as usize;
        let y = (info.h as f32 * s.crop[1]).round() as usize;
        let (w, h) = (g.w.min(info.w.saturating_sub(x)), g.h.min(info.h.saturating_sub(y)));
        f.push(format!("crop={w}:{h}:{x}:{y}"));
        if (w, h) != (g.w, g.h) {
            f.push(format!("scale={}:{}", g.w, g.h));
        }
    }
    f
}

pub struct Reader {
    child: Child,
    buf: Vec<u8>,
    err: Arc<Mutex<String>>,
}

/// Guarda o fim das mensagens de erro do processo, para mostrar se algo falhar.
fn drain(child: &mut Child) -> Arc<Mutex<String>> {
    let text = Arc::new(Mutex::new(String::new()));
    if let Some(mut e) = child.stderr.take() {
        let t = text.clone();
        std::thread::spawn(move || {
            let mut b = [0u8; 2048];
            while let Ok(n) = e.read(&mut b) {
                if n == 0 {
                    break;
                }
                let mut t = t.lock().unwrap();
                t.push_str(&String::from_utf8_lossy(&b[..n]));
                if t.len() > 8000 {
                    let mut cut = t.len() - 4000;
                    while !t.is_char_boundary(cut) {
                        cut += 1;
                    }
                    t.drain(..cut);
                }
            }
        });
    }
    text
}

impl Reader {
    fn start(path: &Path, info: &Info, from: f64, dur: f64, vf: &str, fmt: &str, bytes: usize) -> Result<Self, String> {
        let mut c = command("ffmpeg")?;
        c.args(["-v", "error", "-nostdin"]).args(["-ss", &format!("{from:.6}")]).args(&info.input).arg("-i").arg(path);
        c.args(["-t", &format!("{dur:.6}"), "-map", "0:V:0", "-an", "-sn", "-dn", "-vf", vf, "-f", "rawvideo", "-pix_fmt", fmt, "-"]);
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let err = drain(&mut child);
        Ok(Reader { child, buf: vec![0; bytes], err })
    }
    /// Quadros em qualidade total, com os filtros de entrada dos ajustes.
    pub fn full(path: &Path, info: &Info, s: &Settings, tune: Option<&Tune>, from: f64, dur: f64) -> Result<Self, String> {
        let g = geometry(info, s);
        Self::start(path, info, from, dur, &filters(info, s, tune, g).join(","), "rgb48le", g.w * g.h * 6)
    }
    /// Quadros pequenos em tons de cinza, para medir movimento.
    pub fn gray(path: &Path, info: &Info, s: &Settings, from: f64, dur: f64, w: usize, h: usize) -> Result<Self, String> {
        let g = geometry(info, s);
        let vf = format!("{},scale={w}:{h}:flags=area,format=gray", filters(info, s, None, g).join(","));
        Self::start(path, info, from, dur, &vf, "gray", w * h)
    }
    /// Quadros prontos para a tela.
    pub fn screen(path: &Path, info: &Info, s: &Settings, from: f64, dur: f64, w: usize, h: usize, fps: f64) -> Result<Self, String> {
        let g = geometry(info, s);
        let vf = format!("{},fps={fps},scale={w}:{h}:flags=bilinear", filters(info, s, None, g).join(","));
        Self::start(path, info, from, dur, &vf, "rgb24", w * h * 3)
    }
    pub fn next(&mut self) -> Option<&[u8]> {
        self.child.stdout.as_mut()?.read_exact(&mut self.buf).ok()?;
        Some(&self.buf)
    }
    pub fn error(&self) -> String {
        self.err.lock().unwrap().trim().to_string()
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct Writer {
    child: Child,
    stdin: Option<ChildStdin>,
    err: Arc<Mutex<String>>,
}

pub struct Output<'a> {
    pub file: &'a Path,
    pub w: usize,
    pub h: usize,
    pub fps: f64,
    pub from: f64,
    pub dur: f64,
    /// Só há som quando a duração não muda.
    pub with_audio: bool,
}

fn audio_fits(codec: &str, c: Container) -> bool {
    match c {
        Container::Mkv => true,
        Container::Mov => matches!(codec, "aac" | "mp3" | "ac3" | "eac3" | "alac") || codec.starts_with("pcm_"),
        Container::Mp4 => matches!(codec, "aac" | "mp3" | "ac3" | "eac3" | "alac" | "opus" | "flac"),
    }
}

/// H.265 pelo x265, com as informações de HDR10 quando o vídeo é HDR.
fn x265(s: &Settings, hdr: bool, ten: bool, preset: &str) -> Vec<String> {
    let q = s.quality.clamp(0.0, 100.0);
    let mut a = vec![];
    let mut add = |v: &[&str]| a.extend(v.iter().map(|x| x.to_string()));
    add(&["-c:v", "libx265", "-preset", preset, "-tag:v", "hvc1", "-pix_fmt", if ten { "yuv420p10le" } else { "yuv420p" }]);
    if s.use_bitrate {
        add(&["-b:v", &format!("{}k", (s.bitrate * 1000.0) as u32)]);
    } else {
        add(&["-crf", &format!("{:.0}", 36.0 + (12.0 - 36.0) * q / 100.0)]);
    }
    let peak = (s.hdr_peak * 10000.0) as u32;
    let hdr10 = format!(
        "log-level=error:hdr10=1:repeat-headers=1:master-display=G(8500,39850)B(6550,2300)R(35400,14600)WP(15635,16450)L({peak},50):max-cll={},{}",
        s.hdr_peak as u32,
        (s.hdr_peak * 0.4) as u32
    );
    add(&["-x265-params", if s.hdr && hdr { &hdr10 } else { "log-level=error" }]);
    a
}

/// Codificador e opções para os ajustes escolhidos.
fn encoder(s: &Settings, hdr: bool, o: &Output) -> Vec<String> {
    let q = s.quality.clamp(0.0, 100.0);
    let kbps = format!("{}k", (s.bitrate * 1000.0) as u32);
    // Qualidade 0..100 vira CRF: 100 fica quase sem perda visível, 0 muito comprimido.
    let crf = |best: f32, worst: f32| format!("{:.0}", worst + (best - worst) * q / 100.0);
    let mut a: Vec<String> = vec![];
    let mut add = |v: &[&str]| a.extend(v.iter().map(|x| x.to_string()));
    let ten = hdr || s.profile == 1;
    let vt_level = format!("{q:.0}");
    let rate = |add: &mut dyn FnMut(&[&str]), flag: &str, value: &str| {
        if s.use_bitrate {
            add(&["-b:v", &kbps]);
        } else {
            add(&[flag, value]);
        }
    };
    match s.codec {
        // O codificador da placa do Mac aceita H.264 só até 4096 pontos de largura.
        Codec::H264 if cfg!(target_os = "macos") && o.w.max(o.h) <= 4096 => {
            add(&["-c:v", "h264_videotoolbox", "-allow_sw", "1", "-profile:v", "high", "-pix_fmt", "yuv420p"]);
            rate(&mut add, "-q:v", &vt_level);
        }
        Codec::H265 if cfg!(target_os = "macos") => {
            add(&["-c:v", "hevc_videotoolbox", "-allow_sw", "1", "-tag:v", "hvc1"]);
            add(if ten { &["-profile:v", "main10", "-pix_fmt", "p010le"] } else { &["-profile:v", "main", "-pix_fmt", "yuv420p"] });
            rate(&mut add, "-q:v", &vt_level);
        }
        // Nos outros sistemas, e acima de 4096 pontos, o codificador é o do próprio FFmpeg.
        // A IA é bem mais lenta que ele, então a versão rápida não atrasa a exportação.
        Codec::H264 => {
            add(&["-c:v", "libx264", "-preset", "medium", "-pix_fmt", "yuv420p"]);
            rate(&mut add, "-crf", &crf(12.0, 34.0));
        }
        Codec::H265 => add(&x265(s, hdr, ten, "fast").iter().map(String::as_str).collect::<Vec<_>>()),
        Codec::H264Sw => {
            add(&["-c:v", "libx264", "-preset", "slow", "-pix_fmt", "yuv420p"]);
            rate(&mut add, "-crf", &crf(10.0, 34.0));
        }
        Codec::H265Sw => add(&x265(s, hdr, ten, "medium").iter().map(String::as_str).collect::<Vec<_>>()),
        Codec::ProRes => {
            let p = s.profile.to_string();
            add(&["-c:v", "prores_ks", "-vendor", "apl0", "-profile:v", &p, "-pix_fmt", if s.profile >= 4 { "yuv444p10le" } else { "yuv422p10le" }]);
        }
        Codec::Av1 => {
            add(&["-c:v", "libsvtav1", "-preset", "7", "-pix_fmt", "yuv420p10le"]);
            rate(&mut add, "-crf", &crf(16.0, 55.0));
        }
        Codec::Vp9 => {
            add(&["-c:v", "libvpx-vp9", "-row-mt", "1", "-cpu-used", "4", "-pix_fmt", "yuv420p"]);
            rate(&mut add, "-crf", &crf(12.0, 50.0));
            if !s.use_bitrate {
                add(&["-b:v", "0"]);
            }
        }
        Codec::DnxHr => {
            let p = ["dnxhr_lb", "dnxhr_sq", "dnxhr_hq", "dnxhr_hqx", "dnxhr_444"][s.profile.min(4)];
            let fmt = match s.profile {
                0..=2 => "yuv422p",
                3 => "yuv422p10le",
                _ => "yuv444p10le",
            };
            add(&["-c:v", "dnxhd", "-profile:v", p, "-pix_fmt", fmt]);
        }
        Codec::Ffv1 => add(&["-c:v", "ffv1", "-level", "3", "-slices", "16", "-pix_fmt", "yuv444p16le"]),
        Codec::Png => add(&["-c:v", "png", "-pix_fmt", "rgb48be"]),
        Codec::Tiff => add(&["-c:v", "tiff", "-compression_algo", "deflate", "-pix_fmt", "rgb48le"]),
        Codec::Jpeg => add(&["-c:v", "mjpeg", "-q:v", "2", "-pix_fmt", "yuvj444p"]),
        Codec::Exr => add(&["-c:v", "exr", "-compression", "zip16", "-pix_fmt", "gbrpf32le"]),
    }
    a
}

impl Writer {
    pub fn new(src: &Path, info: &Info, s: &Settings, o: &Output) -> Result<Self, String> {
        if let Some(d) = o.file.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("Não consegui criar a pasta de saída: {e}"))?;
        }
        let keep_hdr = info.is_hdr();
        let hdr = s.hdr || keep_hdr;
        let mut c = command("ffmpeg")?;
        c.stdin(Stdio::piped());
        c.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb48le", "-s", &format!("{}x{}", o.w, o.h), "-r", &format!("{}", o.fps), "-i", "-"]);
        let seq = s.codec.is_sequence();
        let audio = info.audio.as_deref().filter(|_| o.with_audio && !seq && s.audio != Audio::Nenhum);
        if audio.is_some() {
            c.args(["-ss", &format!("{:.6}", o.from), "-t", &format!("{:.6}", o.dur), "-i"]).arg(src);
            c.args(["-map", "0:v:0", "-map", "1:a?", "-map_metadata", "1"]);
        }
        let (matrix, prim, trc) = if s.hdr {
            ("bt2020nc", "bt2020", "smpte2084")
        } else if keep_hdr {
            ("bt2020nc", "bt2020", info.transfer.as_str())
        } else {
            ("bt709", "bt709", "bt709")
        };
        if !seq {
            let m = if hdr { "bt2020" } else { "bt709" };
            // As etiquetas de cor precisam ir nos quadros: o codificador ignora as opções quando o quadro não as traz.
            let tags = format!("setparams=color_primaries={prim}:color_trc={trc}:range=tv");
            c.args(["-vf", &format!("scale=out_color_matrix={m}:out_range=tv:flags=accurate_rnd+full_chroma_int,{tags}")]);
        }
        c.args(encoder(s, hdr, o));
        if !seq {
            c.args(["-colorspace", matrix, "-color_primaries", prim, "-color_trc", trc, "-color_range", "tv"]);
        }
        if let Some(codec) = audio {
            match s.audio {
                Audio::Copiar if audio_fits(codec, s.container) => c.args(["-c:a", "copy"]),
                Audio::Pcm if s.container != Container::Mp4 => c.args(["-c:a", "pcm_s24le"]),
                _ => c.args(["-c:a", "aac", "-b:a", "320k"]),
            };
        }
        if matches!(s.container, Container::Mp4 | Container::Mov) && !seq {
            c.args(["-movflags", "+faststart+write_colr"]);
        }
        c.arg(o.file).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| e.to_string())?;
        let err = drain(&mut child);
        let stdin = child.stdin.take();
        Ok(Writer { child, stdin, err })
    }
    pub fn write(&mut self, b: &[u8]) -> Result<(), String> {
        self.stdin.as_mut().unwrap().write_all(b).map_err(|_| {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let e = self.err.lock().unwrap();
            format!("A gravação parou: {}", e.trim().lines().last().unwrap_or("motivo desconhecido"))
        })
    }
    pub fn finish(mut self) -> Result<(), String> {
        drop(self.stdin.take());
        let st = self.child.wait().map_err(|e| e.to_string())?;
        if st.success() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        let e = self.err.lock().unwrap();
        Err(format!("A gravação falhou: {}", e.trim().lines().last().unwrap_or("motivo desconhecido")))
    }
}

/// Cria um vídeo curto, pequeno e ruidoso para a pessoa experimentar sem ter um arquivo à mão.
pub fn make_sample(file: &Path) -> Result<(), String> {
    let vf = "noise=alls=22:allf=t,eq=saturation=1.15,format=yuv420p";
    let src = "gradients=s=1280x960:c0=0x1b2a49:c1=0xd9713c:c2=0x2f6f73:c3=0xf2c66d:n=4:speed=0.02:d=6:r=24[b];\
               mandelbrot=s=1280x960:r=24:start_scale=0.9:end_scale=0.04:end_pts=180,hue=s=0,eq=contrast=0.8[m];\
               [b][m]blend=all_mode=softlight,crop=1120:840:80+40*sin(t*3):60+30*sin(t*4.3),scale=480:360:flags=area,";
    let out = command("ffmpeg")?
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=220:d=6", "-filter_complex", &format!("{src}{vf}[v]"), "-map", "[v]", "-map", "0:a"])
        .args(["-t", "6", "-c:v", "libx264", "-crf", "18", "-c:a", "aac", "-af", "volume=0.1"])
        .arg(file)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("").into()) }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Se `finish` não rodou (cancelado ou erro), encerra o processo.
        if self.stdin.take().is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
