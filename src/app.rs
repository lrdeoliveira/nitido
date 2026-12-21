//! A janela: vídeos e fila à esquerda, prévia e linha do tempo no centro, ajustes à direita.
use crate::effects::Health;
use crate::ffmpeg::{self, Info, Reader};
use crate::os;
use crate::pipeline::{self, Enhancer, Job, Progress};
use crate::player::{Clip, Picture, Player};
use crate::queue::{Queue, State};
use crate::settings::*;
use crate::theme::*;
use eframe::egui::{self, Align, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Id, Key, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

const VIDEO_TYPES: &[&str] = &["mp4", "mov", "mkv", "avi", "m4v", "webm", "mpg", "mpeg", "ts", "mts", "m2ts", "vob", "wmv", "flv", "3gp", "mxf", "dv", "gif"];
const IMAGE_TYPES: &[&str] = &["png", "jpg", "jpeg", "tif", "tiff", "exr", "dpx"];
const STRIP: usize = 12;

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Before,
    Split,
    Side,
    After,
}

struct Media {
    id: u64,
    path: PathBuf,
    info: Info,
    s: Settings,
    preset: String,
    auto: Tune,
    health: Option<Health>,
    analyzed: bool,
    analyzed_scan: (Scan, [f32; 4]),
    trim: (f64, f64),
    pos: f64,
    strip: Vec<TextureHandle>,
    clip: Option<ClipFile>,
}
impl Media {
    fn name(&self) -> String {
        self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// Trecho já processado, pronto para tocar.
struct ClipFile {
    file: PathBuf,
    info: Info,
    from: f64,
    dur: f64,
    slow: f64,
    made_with: Settings,
}

struct StillRequest {
    id: u64,
    path: PathBuf,
    info: Info,
    s: Settings,
    auto: Tune,
    t: f64,
}

type Strip = Vec<(usize, usize, Vec<u8>)>;
enum Msg {
    Imported(PathBuf, Result<(Info, Strip), String>),
    Analyzed(u64, Option<(Health, Tune)>),
    Still(u64, Result<(ColorImage, ColorImage), String>),
    Clip(u64, Box<Result<ClipFile, String>>),
    Sample(Result<PathBuf, String>),
    /// IAs encontradas neste computador.
    Detected(Vec<crate::assistente::Found>),
    /// Resposta do assistente para o vídeo `id`, com os ajustes de antes do pedido.
    Assistant(u64, Settings, Result<crate::assistente::Reply, String>),
    Models(Result<Vec<String>, String>),
}

/// Estado do assistente de ajuste na janela.
#[derive(Default)]
struct Helper {
    show: bool,
    wish: String,
    busy: Option<u64>,
    /// Última explicação e os ajustes de antes, para desfazer.
    last: Option<(u64, String, Settings)>,
    models: Vec<String>,
    fetching: bool,
    found: Vec<crate::assistente::Found>,
    detecting: bool,
    key: String,
    note: Option<(String, bool)>,
}

#[derive(Default)]
struct Slot {
    next: Mutex<Option<StillRequest>>,
    bell: Condvar,
}

/// O que define a aparência de um quadro parado: se mudar, a prévia é refeita.
#[derive(PartialEq, Clone)]
struct StillKey(u64, Settings, Tune, f64);

pub struct App {
    prefs: Prefs,
    media: Vec<Media>,
    selected: Option<u64>,
    next_id: u64,
    importing: usize,
    tab_queue: bool,
    view: View,
    split: f32,
    zoom: Option<f32>,
    pan: Vec2,
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    slot: Arc<Slot>,
    wanted: Option<(StillKey, Instant)>,
    asked: Option<StillKey>,
    still_busy: bool,
    before: Option<TextureHandle>,
    after: Option<TextureHandle>,
    player: Option<Player>,
    player_has_after: bool,
    rendering: Option<(u64, Arc<Progress>)>,
    queue: Queue,
    toast: Option<(String, bool, Instant)>,
    show_prefs: bool,
    show_credits: bool,
    credits_search: String,
    helper: Helper,
    naming: Option<String>,
    closing: bool,
    temp: PathBuf,
    test: bool,
    shot: Option<(PathBuf, u32, bool)>,
    born: Instant,
    last_step: Instant,
    roll: Option<f32>,
    /// Ponteiro simulado pelos passos de teste (`apontar=x,y`).
    pointer: Option<egui::Pos2>,
    script: Vec<String>,
}

fn color_image(f: &crate::img::Frame) -> ColorImage {
    // Texturas muito grandes não cabem na placa; para a tela, 4096 pontos sobram.
    let k = (4096.0 / f.w.max(f.h) as f32).min(1.0);
    let f = if k < 1.0 { &f.resized((f.w as f32 * k) as usize, (f.h as f32 * k) as usize) } else { f };
    ColorImage::from_rgb([f.w, f.h], &f.to_rgb8())
}

fn visual(s: &Settings) -> Settings {
    // Só o que aparece num quadro parado.
    let d = Settings::default();
    Settings {
        stab: false, stab_mode: d.stab_mode, stab_strength: d.stab_strength, stab_rolling: false, stab_passes: 1,
        deblur: false, deblur_amount: d.deblur_amount,
        interp: false, interp_model: d.interp_model, slow: 1.0, fps: 0.0, dedupe: false, dedupe_sens: d.dedupe_sens,
        codec: d.codec, container: d.container, profile: 0, use_bitrate: false, quality: d.quality, bitrate: d.bitrate, audio: d.audio,
        ..s.clone()
    }
}

/// Igualdade para saber se o trecho processado ainda vale (a exportação não conta).
fn picture_settings(s: &Settings) -> Settings {
    let d = Settings::default();
    Settings { codec: d.codec, container: d.container, profile: 0, use_bitrate: false, quality: d.quality, bitrate: d.bitrate, audio: d.audio, ..s.clone() }
}

impl App {
    pub fn new(cc: &eframe::CreationContext, files: Vec<PathBuf>, shot: Option<PathBuf>, script: Vec<String>) -> Self {
        install(&cc.egui_ctx);
        // Leitores de tela (e o Craft Anything) ligam a acessibilidade; NITIDO_ACESSIBILIDADE=1 liga para testar.
        if std::env::var("NITIDO_ACESSIBILIDADE").is_ok_and(|v| v == "1") {
            cc.egui_ctx.enable_accesskit();
        }
        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = mpsc::channel();
        let slot = Arc::new(Slot::default());
        let test = shot.is_some();
        let prefs = if test { Prefs::default() } else { Prefs::load() };
        {
            let (slot, tx, ctx) = (slot.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let mut e = Enhancer::new(false);
                loop {
                    let r = {
                        let mut g = slot.next.lock().unwrap();
                        loop {
                            match g.take() {
                                Some(r) => break r,
                                None => g = slot.bell.wait(g).unwrap(),
                            }
                        }
                    };
                    let out = pipeline::still(&r.path, &r.info, &r.s, &r.auto, r.t, &mut e).map(|(a, b)| (color_image(&a), color_image(&b)));
                    if tx.send(Msg::Still(r.id, out)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
        }
        let temp = std::env::temp_dir().join(format!("nitido-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp);
        let wake = ctx.clone();
        let mut app = App {
            prefs,
            media: vec![],
            selected: None,
            next_id: 1,
            importing: 0,
            tab_queue: false,
            view: View::Split,
            split: 0.5,
            zoom: None,
            pan: Vec2::ZERO,
            tx,
            rx,
            slot,
            wanted: None,
            asked: None,
            still_busy: false,
            before: None,
            after: None,
            player: None,
            player_has_after: false,
            rendering: None,
            queue: Queue::start(move || wake.request_repaint()),
            toast: None,
            show_prefs: false,
            show_credits: false,
            credits_search: String::new(),
            helper: Helper::default(),
            naming: None,
            closing: false,
            temp,
            test,
            shot: shot.map(|p| (p, 0, false)),
            born: Instant::now(),
            last_step: Instant::now(),
            roll: None,
            pointer: None,
            script,
        };
        app.import(files, &ctx);
        app.detect(&ctx);
        app
    }

    // ---------- entrada de vídeos ----------

    fn import(&mut self, files: Vec<PathBuf>, ctx: &egui::Context) {
        for path in files {
            self.importing += 1;
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                let (path, args) = if IMAGE_TYPES.contains(&ext.as_str()) {
                    ffmpeg::sequence(&path, 24.0).unwrap_or((path, vec![]))
                } else {
                    (path, vec![])
                };
                let r = ffmpeg::probe(&path, &args).map(|info| {
                    let plain = Settings::default();
                    let h = 54usize;
                    let w = ((info.w as f64 / info.h as f64 * h as f64 / 2.0).round() as usize * 2).clamp(16, 160);
                    let strip = (0..STRIP)
                        .filter_map(|i| {
                            let t = info.duration * (i as f64 + 0.5) / STRIP as f64;
                            let mut r = Reader::screen(&path, &info, &plain, t, 2.0 / info.fps, w, h, info.fps).ok()?;
                            r.next().map(|b| (w, h, b.to_vec()))
                        })
                        .collect();
                    (info, strip)
                });
                let _ = tx.send(Msg::Imported(path, r));
                ctx.request_repaint();
            });
        }
    }

    fn analyze(&self, m: &Media, ctx: &egui::Context) {
        let (id, path, info, s, tx, ctx) = (m.id, m.path.clone(), m.info.clone(), m.s.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Analyzed(id, pipeline::analyze(&path, &info, &s)));
            ctx.request_repaint();
        });
    }

    fn pick_files(&mut self, ctx: &egui::Context) {
        if let Some(f) = rfd::FileDialog::new().add_filter("Vídeos", VIDEO_TYPES).set_title("Escolha os vídeos").pick_files() {
            self.import(f, ctx);
        }
    }
    fn pick_sequence(&mut self, ctx: &egui::Context) {
        if let Some(f) = rfd::FileDialog::new().add_filter("Imagens", IMAGE_TYPES).set_title("Escolha uma imagem da sequência").pick_file() {
            self.import(vec![f], ctx);
        }
    }
    fn make_sample(&mut self, ctx: &egui::Context) {
        self.importing += 1;
        let (tx, ctx, file) = (self.tx.clone(), ctx.clone(), self.temp.join("Vídeo de exemplo.mp4"));
        std::thread::spawn(move || {
            let r = if file.exists() { Ok(()) } else { ffmpeg::make_sample(&file) };
            let _ = tx.send(Msg::Sample(r.map(|_| file)));
            ctx.request_repaint();
        });
    }

    /// Escolhe um arquivo ONNX e testa em segundo plano.
    /// Manda o vídeo atual e o pedido ao provedor escolhido. Só acontece com o clique da pessoa.
    fn ask_assistant(&mut self, ctx: &egui::Context) {
        let cfg = self.prefs.assistant.clone();
        if let Err(e) = cfg.ready() {
            self.helper.show = true;
            self.say(e, true);
            return;
        }
        let Some(m) = self.current() else { return };
        if self.helper.busy.is_some() {
            return;
        }
        let (id, path, info, s) = (m.id, m.path.clone(), m.info.clone(), m.s.clone());
        let text = crate::assistente::user_prompt(&info, m.health.as_ref(), &s, &self.helper.wish);
        self.helper.busy = Some(id);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = crate::assistente::frames(&path, &info).and_then(|f| crate::assistente::ask(&cfg, &f, &text)).and_then(|t| crate::assistente::apply(&s, &t));
            let _ = tx.send(Msg::Assistant(id, s, r));
            ctx.request_repaint();
        });
    }

    /// Procura as IAs instaladas, sem travar a janela.
    fn detect(&mut self, ctx: &egui::Context) {
        if self.helper.detecting {
            return;
        }
        self.helper.detecting = true;
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Detected(crate::assistente::detect()));
            ctx.request_repaint();
        });
    }

    fn fetch_models(&mut self, ctx: &egui::Context) {
        if self.helper.fetching {
            return;
        }
        self.helper.fetching = true;
        let (cfg, tx, ctx) = (self.prefs.assistant.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Models(crate::assistente::models(&cfg)));
            ctx.request_repaint();
        });
    }

    fn say(&mut self, text: impl Into<String>, bad: bool) {
        self.toast = Some((text.into(), bad, Instant::now()));
    }

    fn current(&self) -> Option<&Media> {
        self.media.iter().find(|m| Some(m.id) == self.selected)
    }
    fn current_mut(&mut self) -> Option<&mut Media> {
        self.media.iter_mut().find(|m| Some(m.id) == self.selected)
    }
    fn select(&mut self, id: Option<u64>) {
        if self.selected != id {
            self.selected = id;
            self.player = None;
            self.before = None;
            self.after = None;
            self.asked = None;
            self.wanted = None;
            self.pan = Vec2::ZERO;
            self.zoom = None;
        }
    }
    fn remove(&mut self, id: u64) {
        if self.rendering.as_ref().is_some_and(|r| r.0 == id) {
            self.rendering.as_ref().unwrap().1.cancel.store(true, Relaxed);
        }
        let i = self.media.iter().position(|m| m.id == id);
        self.media.retain(|m| m.id != id);
        if self.selected == Some(id) {
            let n = i.and_then(|i| self.media.get(i).or(self.media.last())).map(|m| m.id);
            self.select(n);
        }
    }

    // ---------- mensagens das linhas de trabalho ----------

    fn messages(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Sample(Ok(p)) => {
                    self.importing -= 1;
                    self.import(vec![p], ctx);
                }
                Msg::Assistant(id, before, r) => {
                    self.helper.busy = None;
                    match r {
                        Ok(reply) => {
                            let who = self.prefs.assistant.provider.short();
                            let note = if reply.changed.is_empty() {
                                format!("{who} achou que os ajustes atuais já servem. {}", reply.explanation)
                            } else {
                                reply.explanation.clone()
                            };
                            if let Some(m) = self.media.iter_mut().find(|m| m.id == id) {
                                m.s = reply.settings;
                                m.preset = String::new();
                                self.helper.last = Some((id, note, before));
                            }
                            if !reply.ignored.is_empty() {
                                self.say(format!("Ajustes aplicados. Ignorei o que não existe no Nítido: {}", reply.ignored.join(", ")), false);
                            }
                        }
                        Err(e) => self.say(e, true),
                    }
                }
                Msg::Detected(found) => {
                    self.helper.detecting = false;
                    let cfg = &mut self.prefs.assistant;
                    // Escolhe sozinho só se a pessoa ainda não escolheu, e nunca uma API que cobra por uso.
                    crate::assistente::auto_choose(cfg, &found);
                    self.helper.found = found;
                }
                Msg::Models(r) => {
                    self.helper.fetching = false;
                    match r {
                        Ok(list) => {
                            if self.prefs.assistant.model.trim().is_empty() {
                                self.prefs.assistant.model = list[0].clone();
                            }
                            self.helper.note = Some((format!("{} modelos encontrados. A chave funciona.", list.len()), false));
                            self.helper.models = list;
                        }
                        Err(e) => self.helper.note = Some((e, true)),
                    }
                }
                Msg::Sample(Err(e)) => {
                    self.importing -= 1;
                    self.say(format!("Não consegui criar o vídeo de exemplo: {e}"), true);
                }
                Msg::Imported(path, Err(e)) => {
                    self.importing -= 1;
                    let n = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    self.say(format!("{n}: {e}"), true);
                }
                Msg::Imported(path, Ok((info, strip))) => {
                    self.importing -= 1;
                    let mut s = self.prefs.last.clone();
                    s.crop = [0.0; 4];
                    s.scan = if info.interlaced { Scan::Entrelacado } else { Scan::Progressivo };
                    s.fix();
                    let strip = strip.into_iter().enumerate().map(|(i, (w, h, b))| ctx.load_texture(format!("tira{i}"), ColorImage::from_rgb([w, h], &b), TextureOptions::LINEAR)).collect();
                    let id = self.next_id;
                    self.next_id += 1;
                    let m = Media {
                        id,
                        path,
                        trim: (0.0, info.duration),
                        pos: if self.test { info.duration * 0.3 } else { 0.0 },
                        analyzed_scan: (s.scan, s.crop),
                        info,
                        s,
                        preset: String::new(),
                        auto: Tune::default(),
                        health: None,
                        analyzed: false,
                        strip,
                        clip: None,
                    };
                    self.analyze(&m, ctx);
                    self.media.push(m);
                    self.select(Some(id));
                    self.tab_queue = false;
                }
                Msg::Analyzed(id, r) => {
                    if let Some(m) = self.media.iter_mut().find(|m| m.id == id) {
                        m.analyzed = true;
                        if let Some((h, t)) = r {
                            m.health = Some(h);
                            m.auto = t;
                        }
                    }
                }
                Msg::Still(id, r) => {
                    self.still_busy = false;
                    if Some(id) == self.selected && self.player.is_none() {
                        match r {
                            Ok((a, b)) => {
                                self.before = Some(ctx.load_texture("antes", a, TextureOptions::LINEAR));
                                self.after = Some(ctx.load_texture("depois", b, TextureOptions::LINEAR));
                            }
                            Err(e) => self.say(e, true),
                        }
                    }
                }
                Msg::Clip(id, r) => {
                    self.rendering = None;
                    match *r {
                        Ok(c) => {
                            let from = c.from;
                            if let Some(m) = self.media.iter_mut().find(|m| m.id == id) {
                                m.clip = Some(c);
                                m.pos = from;
                            }
                            if self.selected == Some(id) {
                                if self.view == View::Before {
                                    self.view = View::Split;
                                }
                                self.play();
                            }
                        }
                        Err(e) if e == pipeline::CANCELLED => {}
                        Err(e) => self.say(e, true),
                    }
                }
            }
        }
    }

    // ---------- prévia ----------

    fn want_still(&mut self, ctx: &egui::Context) {
        if self.player.is_some() || !self.prefs.auto_still && self.after.is_some() && self.asked.is_some() {
            return;
        }
        let Some(m) = self.current() else { return };
        if !m.analyzed && m.s.tuning != Tuning::Manual {
            return;
        }
        let key = StillKey(m.id, visual(&m.s), m.auto, m.pos);
        if self.asked.as_ref() == Some(&key) {
            self.wanted = None;
            return;
        }
        if self.wanted.as_ref().is_none_or(|w| w.0 != key) {
            self.wanted = Some((key, Instant::now()));
        }
        let wait = Duration::from_millis(if self.after.is_none() { 0 } else { 180 });
        let since = self.wanted.as_ref().unwrap().1.elapsed();
        if since < wait {
            ctx.request_repaint_after(wait - since);
            return;
        }
        let m = self.current().unwrap();
        let r = StillRequest { id: m.id, path: m.path.clone(), info: m.info.clone(), s: m.s.clone(), auto: m.auto, t: m.pos };
        *self.slot.next.lock().unwrap() = Some(r);
        self.slot.bell.notify_one();
        self.still_busy = true;
        self.asked = self.wanted.take().map(|w| w.0);
    }

    fn clip_is_current(m: &Media) -> bool {
        m.clip.as_ref().is_some_and(|c| c.made_with == picture_settings(&m.s))
    }

    fn play(&mut self) {
        let sound = self.prefs.sound && !self.test;
        let Some(m) = self.current() else { return };
        let end = m.trim.1;
        let start = if m.pos >= end - 0.05 || m.pos < m.trim.0 { m.trim.0 } else { m.pos };
        let inside = m.clip.as_ref().filter(|c| self.view != View::Before && start >= c.from - 0.01 && start < c.from + c.dur - 0.05);
        let (dur, slow) = inside.map_or((end - start, 1.0), |c| (c.from + c.dur - start, c.slow));
        let clip = inside.map(|c| Clip { path: &c.file, info: &c.info, offset: (start - c.from).max(0.0) * c.slow });
        let with_after = clip.is_some();
        let p = Player::start(&m.path, &m.info, &m.s, start, dur, clip, slow, sound);
        self.player = Some(p);
        self.player_has_after = with_after;
        if let Some(m) = self.current_mut() {
            m.pos = start;
        }
    }
    fn stop(&mut self) {
        if self.player.take().is_some() {
            self.asked = None;
        }
    }
    fn seek(&mut self, t: f64) {
        self.stop();
        if let Some(m) = self.current_mut() {
            // Cola na grade de quadros, para o mesmo ponto dar sempre a mesma imagem.
            let t = t.clamp(0.0, (m.info.duration - 1.0 / m.info.fps).max(0.0));
            m.pos = (t * m.info.fps).round() / m.info.fps;
        }
    }

    fn render_clip(&mut self, ctx: &egui::Context) {
        let Some(m) = self.current() else { return };
        let from = m.pos.clamp(m.trim.0, (m.trim.1 - 0.2).max(m.trim.0));
        let dur = (self.prefs.preview_secs as f64).min(m.trim.1 - from).max(1.0 / m.info.fps);
        let mut s = m.s.clone();
        s.codec = if s.hdr || m.info.is_hdr() { Codec::H265 } else { Codec::H264 };
        s.container = Container::Mp4;
        s.profile = 0;
        s.use_bitrate = false;
        s.quality = 88.0;
        s.audio = Audio::Nenhum;
        s.fix();
        let file = self.temp.join(format!("previa-{}-{}.mp4", m.id, self.next_id));
        let made_with = picture_settings(&m.s);
        let job = Job { src: m.path.clone(), info: m.info.clone(), settings: s, auto: m.auto, from, dur, out: file.clone(), gpu: self.prefs.use_gpu };
        let id = m.id;
        self.next_id += 1;
        self.stop();
        let p = Arc::new(Progress::default());
        self.rendering = Some((id, p.clone()));
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let slow = if job.settings.interp { job.settings.slow as f64 } else { 1.0 };
            let r = pipeline::run(&job, &p).and_then(|_| ffmpeg::probe(&file, &[])).map(|info| ClipFile { file, info, from, dur, slow, made_with });
            let _ = tx.send(Msg::Clip(id, Box::new(r)));
            ctx.request_repaint();
        });
    }

    // ---------- exportação ----------

    fn output_file(&self, m: &Media) -> PathBuf {
        let dir = self.prefs.out_dir.clone().or_else(|| m.path.parent().map(Path::to_path_buf)).unwrap_or_default();
        let raw = m.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let stem = match raw.find('%') {
            Some(i) => raw[..i].trim_end_matches(['_', '-', '.', ' ']).to_string(),
            None => raw,
        };
        let stem = if stem.is_empty() { "sequencia".into() } else { stem };
        let seq = m.s.codec.is_sequence();
        let ext = match m.s.codec {
            Codec::Png => "png",
            Codec::Tiff => "tif",
            Codec::Jpeg => "jpg",
            Codec::Exr => "exr",
            _ => match m.s.container {
                Container::Mp4 => "mp4",
                Container::Mov => "mov",
                Container::Mkv => "mkv",
            },
        };
        let taken: Vec<PathBuf> = self.queue.list().iter().map(|i| i.job.out.clone()).collect();
        for n in 1.. {
            let name = if n == 1 { format!("{stem}{}", self.prefs.suffix) } else { format!("{stem}{}_{n}", self.prefs.suffix) };
            let f = if seq { dir.join(&name).join(format!("{}_%06d.{ext}", name.replace('%', "%%"))) } else { dir.join(format!("{name}.{ext}")) };
            let busy = if seq { dir.join(&name).exists() } else { f.exists() };
            // Nunca sobrescreve um arquivo que já existe.
            if !busy && !taken.contains(&f) {
                return f;
            }
        }
        unreachable!()
    }

    fn export(&mut self, ids: Vec<u64>) {
        let mut n = 0;
        for id in ids {
            let Some(m) = self.media.iter().find(|m| m.id == id) else { continue };
            let out = self.output_file(m);
            let g = ffmpeg::geometry(&m.info, &m.s);
            let l = m.s.layout(g.w, g.h);
            let detail = format!("{} × {} · {}", l.canvas.0, l.canvas.1, m.s.codec.label());
            let job = Job { src: m.path.clone(), info: m.info.clone(), settings: m.s.clone(), auto: m.auto, from: m.trim.0, dur: m.trim.1 - m.trim.0, out, gpu: self.prefs.use_gpu };
            self.queue.add(m.name(), detail, job);
            n += 1;
        }
        if n > 0 {
            self.tab_queue = true;
            if let Some(s) = self.current().map(|m| m.s.clone()) {
                self.prefs.last = s;
            }
            if !self.test {
                self.prefs.save();
            }
        }
    }

    // ---------- partes da janela ----------

    fn top_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        ui.horizontal_centered(|ui| {
            ui.add_space(6.0);
            let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            mark(ui.painter(), r);
            ui.label(RichText::new("Nítido").font(FontId::new(16.0, bold())).color(TEXT));
            ui.add_space(10.0);
            ui.menu_button("Importar", |ui| {
                ui.set_min_width(220.0);
                if ui.button(format!("Vídeos…   {}O", os::CMD)).clicked() {
                    self.pick_files(&ctx);
                }
                if ui.button("Sequência de imagens…").clicked() {
                    self.pick_sequence(&ctx);
                }
                if ui.button("Vídeo de exemplo").clicked() {
                    self.make_sample(&ctx);
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                if ui.button("Preferências").clicked() {
                    self.show_prefs = true;
                }
                if self.current().is_some() {
                    let name = match self.zoom {
                        None => "Ajustar à janela".to_string(),
                        Some(z) => format!("{:.0}%", z * 100.0),
                    };
                    egui::ComboBox::from_id_salt("zoom").selected_text(name).width(130.0).show_ui(ui, |ui| {
                        for (v, l) in [(None, "Ajustar à janela"), (Some(0.5), "50%"), (Some(1.0), "100%"), (Some(2.0), "200%"), (Some(4.0), "400%")] {
                            if ui.selectable_label(self.zoom == v, l).clicked() {
                                self.zoom = v;
                                self.pan = Vec2::ZERO;
                            }
                        }
                    });
                }
            });
        });
        if self.current().is_some() {
            let r = Rect::from_center_size(full.center(), vec2(400.0, 28.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
                segmented(ui, &mut self.view, &[(View::Before, "Original"), (View::Split, "Dividido"), (View::Side, "Lado a lado"), (View::After, "Resultado")], 400.0);
            });
        }
    }

    fn left(&mut self, ui: &mut Ui) {
        let busy = self.queue.busy();
        let label = if busy > 0 { format!("Fila ({busy})") } else { "Fila".into() };
        let w = ui.available_width();
        segmented(ui, &mut self.tab_queue, &[(false, "Vídeos"), (true, &label)], w);
        ui.add_space(4.0);
        if self.tab_queue { self.queue_list(ui) } else { self.media_list(ui) }
    }

    fn media_list(&mut self, ui: &mut Ui) {
        let (mut pick, mut drop_it) = (None, None);
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for m in &self.media {
                let on = Some(m.id) == self.selected;
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, m.name()));
                let p = ui.painter_at(rect);
                if on || r.hovered() || r.has_focus() {
                    p.rect_filled(rect, CornerRadius::same(8), if on { FIELD } else { CARD });
                }
                let thumb = Rect::from_min_size(rect.min + vec2(7.0, 8.0), vec2(72.0, 46.0));
                p.rect_filled(thumb, CornerRadius::same(4), BG);
                if let Some(t) = m.strip.first() {
                    let k = (thumb.width() / t.resolution_vec2().x).min(thumb.height() / t.resolution_vec2().y);
                    egui::Image::new(t).corner_radius(CornerRadius::same(3)).paint_at(ui, Rect::from_center_size(thumb.center(), t.resolution_vec2() * k));
                }
                let x = thumb.right() + 9.0;
                let room = rect.right() - x - if r.hovered() { 30.0 } else { 8.0 };
                let title = one_line(ui, &m.name(), 12.5, TEXT, room);
                let p = ui.painter_at(rect);
                p.galley(pos2(x, rect.top() + 12.0), title, TEXT);
                p.text(pos2(x, rect.top() + 32.0), Align2::LEFT_TOP, format!("{} × {}  ·  {}", m.info.w, m.info.h, time(m.info.duration)), FontId::proportional(11.5), MUTED);
                let close = Rect::from_center_size(rect.right_top() + vec2(-16.0, 18.0), vec2(22.0, 22.0));
                let c = ui.interact(close, Id::unique(("fechar", m.id)), Sense::click());
                if r.hovered() || c.hovered() || c.has_focus() {
                    draw_icon(ui.painter(), close.center(), Icon::Close, if c.hovered() { TEXT } else { MUTED });
                }
                let rate = if m.info.bitrate > 0.0 { format!(" · {} Mb/s", num(m.info.bitrate / 1e6)) } else { String::new() };
                let r = r.dica(format!("{}\n{} · {} qps{rate}", m.path.display(), m.info.codec.to_uppercase(), num(m.info.fps)));
                if c.dica(format!("Tirar da lista (o arquivo continua no {})", os::NAME)).clicked() {
                    drop_it = Some(m.id);
                } else if r.clicked() {
                    pick = Some(m.id);
                }
            }
            if self.importing > 0 {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(muted("Abrindo…"));
                });
            }
            if self.media.is_empty() && self.importing == 0 {
                ui.add_space(8.0);
                ui.label(muted("Os vídeos que você importar aparecem aqui."));
            }
        });
        if let Some(id) = drop_it {
            self.remove(id);
        } else if pick.is_some() {
            self.select(pick);
        }
    }

    fn queue_list(&mut self, ui: &mut Ui) {
        let items = self.queue.list();
        if items.is_empty() {
            ui.add_space(8.0);
            ui.label(muted("Nada na fila. Use Exportar para colocar um vídeo aqui."));
            return;
        }
        let finished = items.iter().any(|i| !matches!(i.state(), State::Waiting | State::Running));
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (n, i) in items.iter().enumerate() {
                let state = i.state();
                egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(ui, |ui| {
                    ui.push_id(n, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 5.0;
                        let t = one_line(ui, &i.name, 12.5, TEXT, ui.available_width());
                        ui.label(t);
                        ui.label(RichText::new(&i.detail).size(11.5).color(MUTED));
                        match &state {
                            State::Waiting => {
                                ui.label(muted("Esperando a vez"));
                            }
                            State::Running => {
                                let f = i.progress.fraction();
                                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                                ui.painter().rect_filled(r, CornerRadius::same(2), HOVER);
                                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * f, r.height())), CornerRadius::same(2), ACCENT);
                                let paused = i.progress.pause.load(Relaxed);
                                let stage = if paused { "Em pausa" } else { i.progress.stage() };
                                ui.label(muted(format!("{stage} · {:.0}%", f * 100.0)));
                                if let Some((fps, left)) = i.progress.speed().filter(|_| !paused) {
                                    ui.label(muted(format!("{} qps · faltam {}", num((fps * 10.0).round() as f64 / 10.0), wait_text(left))));
                                }
                                ui.ctx().request_repaint_after(Duration::from_millis(200));
                            }
                            State::Done(t) => {
                                ui.label(RichText::new(format!("Pronto em {}", wait_text(t.max(1.0)))).size(12.0).color(GOOD));
                            }
                            State::Failed(e) => {
                                ui.label(RichText::new(e).size(12.0).color(BAD));
                            }
                            State::Cancelled => {
                                ui.label(muted("Cancelado"));
                            }
                        }
                        ui.horizontal(|ui| {
                            let small = |t: &str| egui::Button::new(RichText::new(t).size(12.0));
                            match &state {
                                State::Running => {
                                    let paused = i.progress.pause.load(Relaxed);
                                    if ui.add(small(if paused { "Continuar" } else { "Pausar" })).clicked() {
                                        i.progress.pause.store(!paused, Relaxed);
                                    }
                                    if ui.add(small("Cancelar")).clicked() {
                                        self.queue.cancel(i);
                                    }
                                }
                                State::Waiting => {
                                    if ui.add(small("Tirar da fila")).clicked() {
                                        self.queue.remove(i);
                                    }
                                }
                                State::Done(_) => {
                                    if ui.add(small("Abrir")).clicked() {
                                        open(&i.job.out, i.job.settings.codec.is_sequence(), false);
                                    }
                                    if ui.add(small(&format!("Mostrar no {}", os::FILES))).clicked() {
                                        open(&i.job.out, i.job.settings.codec.is_sequence(), true);
                                    }
                                }
                                _ => {
                                    if ui.add(small("Tentar de novo")).clicked() {
                                        self.queue.retry(i);
                                    }
                                }
                            }
                        });
                    });
                });
            }
            if finished && ui.button(muted("Limpar os terminados")).clicked() {
                self.queue.clear_finished();
            }
        });
    }

    fn welcome(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        let ctx = ui.ctx().clone();
        let hover = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let card = Rect::from_center_size(rect.center(), vec2((rect.width() - 80.0).min(620.0), 340.0));
        let edge = if hover { ACCENT } else { LINE };
        let pts = [card.left_top(), card.right_top(), card.right_bottom(), card.left_bottom(), card.left_top()];
        ui.painter().extend(egui::Shape::dashed_line(&pts, Stroke::new(1.5, edge), 7.0, 6.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(card.shrink(24.0)).layout(Layout::top_down(Align::Center)), |ui| {
            ui.add_space(26.0);
            let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
            mark(ui.painter(), r);
            ui.add_space(12.0);
            ui.label(RichText::new("Solte seus vídeos aqui").font(FontId::new(24.0, bold())).color(TEXT));
            ui.label(RichText::new(format!("Amplie até 8K, limpe ruído, estabilize e crie câmera lenta.\nTudo é feito neste {}, sem enviar nada para a internet.", os::NAME)).size(14.0).color(MUTED));
            ui.add_space(14.0);
            if ffmpeg::tool("ffmpeg").is_none() {
                ui.label(RichText::new(format!("Falta o FFmpeg, que lê e grava os vídeos.\n{}", os::FFMPEG_HINT)).color(BAD));
                return;
            }
            if self.importing > 0 {
                ui.spinner();
                ui.label(muted("Abrindo o vídeo…"));
                return;
            }
            if primary(ui, "Escolher vídeos", vec2(190.0, 38.0), true).clicked() {
                self.pick_files(&ctx);
            }
            ui.add_space(2.0);
            if ui.add(egui::Button::new(RichText::new("Experimentar com um vídeo de exemplo").color(MUTED)).frame(false)).clicked() {
                self.make_sample(&ctx);
            }
        });
    }

    fn viewer(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, CornerRadius::ZERO, BG);
        if self.current().is_none() {
            self.welcome(ui);
            return;
        }
        let m = self.current().unwrap();
        let g = ffmpeg::geometry(&m.info, &m.s);
        let l = m.s.layout(g.w, g.h);
        let canvas = vec2(l.canvas.0 as f32, l.canvas.1 as f32);
        let scaled = vec2(l.scaled.0 as f32, l.scaled.1 as f32);
        let clip_now = Self::clip_is_current(m);
        let has_clip = m.clip.is_some();
        let playing_after = self.player.is_some() && self.player_has_after;
        let ppp = ui.ctx().pixels_per_point();
        let area = ui.interact(rect, Id::unique("tela"), Sense::click_and_drag());

        let side = self.view == View::Side;
        let pane = if side { vec2((rect.width() - 2.0) / 2.0, rect.height()) } else { rect.size() };
        let fit = ((pane.x - 24.0) / canvas.x).min((pane.y - 24.0) / canvas.y).max(0.001);
        let k = self.zoom.map_or(fit, |z| z / ppp);

        // Roda do mouse ou pinça: zoom no ponto do cursor.
        if let Some(p) = area.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let f = pinch * (scroll * 0.004).exp();
            if (f - 1.0).abs() > 0.001 {
                let nk = (k * f).clamp(fit * 0.5, 8.0 / ppp);
                let center = if side && p.x > rect.center().x { rect.center().x + pane.x / 2.0 } else if side { rect.left() + pane.x / 2.0 } else { rect.center().x };
                let d = p - pos2(center, rect.center().y);
                self.pan = d - (d - self.pan) * (nk / k);
                self.zoom = Some(nk * ppp);
                if nk <= fit * 1.001 {
                    self.zoom = None;
                    self.pan = Vec2::ZERO;
                }
            }
        }
        let k = self.zoom.map_or(fit, |z| z / ppp);
        let size = canvas * k;
        let limit = ((size - pane) / 2.0).max(Vec2::ZERO) + vec2(20.0, 20.0);
        self.pan = self.pan.clamp(-limit, limit);

        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let draw = |tex: &Option<TextureHandle>, center: egui::Pos2, clip: Rect, before: bool| {
            let Some(t) = tex else { return };
            let frame = Rect::from_center_size(center + self.pan, size);
            // O original ocupa o mesmo lugar que terá no resultado, mesmo com corte ou barras.
            let r = if before { Rect::from_center_size(frame.center(), scaled * k) } else { frame };
            let p = ui.painter().with_clip_rect(clip.intersect(frame));
            p.rect_filled(frame, CornerRadius::ZERO, Color32::BLACK);
            p.image(t.id(), r, full, Color32::WHITE);
        };
        let chip = |at: egui::Pos2, align: Align2, text: &str| {
            let g = ui.painter().layout_no_wrap(text.into(), FontId::new(11.5, bold()), TEXT);
            let r = align.anchor_size(at, g.size() + vec2(14.0, 8.0));
            ui.painter().rect_filled(r, CornerRadius::same(5), Color32::from_black_alpha(170));
            ui.painter().galley(r.min + vec2(7.0, 4.0), g, TEXT);
        };
        let has_after = self.after.is_some();
        let c = rect.center();
        let mut moving_split = false;
        match self.view {
            View::Before => {
                draw(&self.before, c, rect, true);
                chip(rect.left_top() + vec2(12.0, 12.0), Align2::LEFT_TOP, "Original");
            }
            View::After => {
                draw(if has_after { &self.after } else { &self.before }, c, rect, !has_after);
                chip(rect.left_top() + vec2(12.0, 12.0), Align2::LEFT_TOP, if has_after { "Resultado" } else { "Original" });
            }
            View::Side => {
                let (a, b) = rect.split_left_right_at_fraction(0.5);
                draw(&self.before, a.center(), a, true);
                draw(&self.after, b.center(), b, false);
                ui.painter().vline(c.x, rect.y_range(), Stroke::new(2.0, PANEL));
                chip(a.left_top() + vec2(12.0, 12.0), Align2::LEFT_TOP, "Original");
                chip(b.right_top() + vec2(-12.0, 12.0), Align2::RIGHT_TOP, "Resultado");
            }
            View::Split => {
                let frame = Rect::from_center_size(c + self.pan, size).intersect(rect);
                let x = egui::lerp(frame.left()..=frame.right(), self.split);
                draw(&self.before, c, Rect::from_min_max(rect.min, pos2(x, rect.bottom())), true);
                draw(&self.after, c, Rect::from_min_max(pos2(x, rect.top()), rect.max), false);
                if has_after {
                    let grab = Rect::from_center_size(pos2(x, frame.center().y), vec2(26.0, frame.height()));
                    let r = ui.interact(grab, Id::unique("divisor"), Sense::drag()).on_hover_cursor(CursorIcon::ResizeHorizontal);
                    if let Some(p) = r.interact_pointer_pos().filter(|_| r.dragged()) {
                        self.split = ((p.x - frame.left()) / frame.width().max(1.0)).clamp(0.02, 0.98);
                        moving_split = true;
                    }
                    let p = ui.painter();
                    p.vline(x, frame.y_range(), Stroke::new(2.0, Color32::WHITE));
                    let h = pos2(x, frame.center().y);
                    p.circle(h, 14.0, Color32::WHITE, Stroke::new(1.0, Color32::from_black_alpha(60)));
                    draw_icon(p, h + vec2(-5.0, 0.0), Icon::Prev, BG);
                    draw_icon(p, h + vec2(5.0, 0.0), Icon::Next, BG);
                }
                chip(rect.left_top() + vec2(12.0, 12.0), Align2::LEFT_TOP, "Original");
                chip(rect.right_top() + vec2(-12.0, 12.0), Align2::RIGHT_TOP, "Resultado");
            }
        }
        if area.dragged() && !moving_split && self.zoom.is_some() {
            self.pan += area.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }

        let mut foot = None;
        if let Some((_, p)) = self.rendering.as_ref().filter(|r| Some(r.0) == self.selected) {
            let left = p.speed().map(|s| format!(" · faltam {}", wait_text(s.1))).unwrap_or_default();
            foot = Some((format!("{} · {:.0}%{left}", p.stage(), p.fraction() * 100.0), Some(p.fraction())));
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        } else if self.player.is_some() && !playing_after && self.view != View::Before {
            foot = Some((if has_clip { "Fora do trecho processado: mostrando o original" } else { "Mostrando o original. Use Processar prévia para ver o resultado em movimento" }.into(), None));
        } else if playing_after && !clip_now {
            foot = Some(("Esta prévia é de antes dos últimos ajustes".into(), None));
        } else if self.still_busy || self.after.is_none() {
            foot = Some(("Melhorando este quadro…".into(), None));
        }
        if let Some((text, bar)) = foot {
            let g = ui.painter().layout_no_wrap(text, FontId::proportional(12.5), TEXT);
            let extra = if bar.is_some() { 10.0 } else { 0.0 };
            let r = Align2::CENTER_BOTTOM.anchor_size(rect.center_bottom() - vec2(0.0, 16.0), g.size() + vec2(28.0, 16.0 + extra));
            ui.painter().rect_filled(r, CornerRadius::same(8), Color32::from_rgba_unmultiplied(0x1D, 0x1F, 0x23, 235));
            ui.painter().galley(r.min + vec2(14.0, 8.0), g, TEXT);
            if let Some(f) = bar {
                let b = Rect::from_min_max(pos2(r.left() + 14.0, r.bottom() - 11.0), pos2(r.right() - 14.0, r.bottom() - 7.0));
                ui.painter().rect_filled(b, CornerRadius::same(2), HOVER);
                ui.painter().rect_filled(Rect::from_min_size(b.min, vec2(b.width() * f, b.height())), CornerRadius::same(2), ACCENT);
            }
        }
    }

    fn timeline(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let Some(m) = self.current() else { return };
        let (id, pos, dur, fps, trim) = (m.id, m.pos, m.info.duration, m.info.fps, m.trim);
        let clip = m.clip.as_ref().map(|c| (c.from, c.dur));
        let fresh = Self::clip_is_current(m);
        let playing = self.player.is_some();
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Start, "Ir para o começo do trecho", true).clicked() {
                self.seek(trim.0);
            }
            if icon_button(ui, Icon::Prev, "Quadro anterior (←)", true).clicked() {
                self.seek(pos - 1.0 / fps);
            }
            if icon_button(ui, if playing { Icon::Pause } else { Icon::Play }, if playing { "Pausar (espaço)" } else { "Tocar (espaço)" }, true).clicked() {
                if playing { self.stop() } else { self.play() }
            }
            if icon_button(ui, Icon::Next, "Próximo quadro (→)", true).clicked() {
                self.seek(pos + 1.0 / fps);
            }
            let has_sound = self.current().is_some_and(|m| m.info.audio.is_some());
            if icon_button(ui, if self.prefs.sound && has_sound { Icon::Sound } else { Icon::Mute }, if has_sound { "Som da prévia" } else { "Este vídeo não tem som" }, has_sound).clicked() {
                self.prefs.sound = !self.prefs.sound;
                self.stop();
            }
            ui.add_space(4.0);
            ui.label(RichText::new(time(pos)).font(FontId::proportional(13.0)).color(TEXT));
            ui.label(muted(format!("de {}", time(dur))));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let running = self.rendering.is_some();
                if running {
                    if ui.add(egui::Button::new("Cancelar prévia").min_size(vec2(150.0, 28.0))).clicked() {
                        self.rendering.as_ref().unwrap().1.cancel.store(true, Relaxed);
                    }
                } else if ui.add(egui::Button::new(RichText::new("Processar prévia").color(TEXT)).stroke(Stroke::new(1.0, ACCENT)).min_size(vec2(150.0, 28.0))).dica(format!("Processa alguns segundos a partir do cursor, com todos os ajustes, e toca ({}P)", os::CMD)).clicked() {
                    self.render_clip(&ctx);
                }
                let secs = &mut self.prefs.preview_secs;
                egui::ComboBox::from_id_salt("segundos").selected_text(format!("{secs:.0} s")).width(60.0).show_ui(ui, |ui| {
                    for v in [1.0, 2.0, 3.0, 5.0, 10.0, 30.0] {
                        ui.selectable_value(secs, v, format!("{v:.0} s"));
                    }
                });
                if trim != (0.0, dur) {
                    ui.add_space(6.0);
                    if ui.button("Usar tudo").clicked() {
                        if let Some(m) = self.current_mut() {
                            m.trim = (0.0, dur);
                        }
                    }
                    ui.label(muted(format!("Trecho {} a {}", time(trim.0), time(trim.1))));
                }
            });
        });
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click_and_drag());
        let bar = rect.shrink2(vec2(8.0, 2.0));
        let x = |t: f64| egui::lerp(bar.left()..=bar.right(), (t / dur) as f32);
        let t_at = |x: f32| ((x - bar.left()) / bar.width()).clamp(0.0, 1.0) as f64 * dur;
        let p = ui.painter().clone();
        p.rect_filled(bar, CornerRadius::same(5), BG);
        if let Some(m) = self.media.iter().find(|m| m.id == id) {
            let n = m.strip.len().max(1);
            let w = bar.width() / n as f32;
            for (i, t) in m.strip.iter().enumerate() {
                let cell = Rect::from_min_size(bar.min + vec2(w * i as f32, 0.0), vec2(w, bar.height()));
                let s = t.resolution_vec2();
                // Preenche a célula cortando o que sobra da miniatura.
                let k = (cell.width() / s.x).max(cell.height() / s.y);
                let (u, v) = (cell.width() / (s.x * k), cell.height() / (s.y * k));
                let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(u, v));
                p.image(t.id(), cell, uv, Color32::from_gray(190));
            }
        }
        for (a, b) in [(bar.left(), x(trim.0)), (x(trim.1), bar.right())] {
            if b > a {
                p.rect_filled(Rect::from_min_max(pos2(a, bar.top()), pos2(b, bar.bottom())), CornerRadius::ZERO, Color32::from_black_alpha(190));
            }
        }
        if let Some((f, d)) = clip {
            let band = Rect::from_min_max(pos2(x(f), bar.bottom() - 5.0), pos2(x(f + d).max(x(f) + 3.0), bar.bottom()));
            p.rect_filled(band, CornerRadius::ZERO, if fresh { GOOD } else { MUTED });
        }
        let sel = Rect::from_min_max(pos2(x(trim.0), bar.top()), pos2(x(trim.1), bar.bottom()));
        p.rect_stroke(sel, CornerRadius::same(4), Stroke::new(1.5, ACCENT), StrokeKind::Outside);
        let mut on_handle = false;
        for (end, at) in [(false, sel.left()), (true, sel.right())] {
            let h = Rect::from_center_size(pos2(at + if end { 3.0 } else { -3.0 }, bar.center().y), vec2(8.0, bar.height() + 3.0));
            p.rect_filled(h, CornerRadius::same(3), ACCENT);
            p.vline(h.center().x, h.center().y - 7.0..=h.center().y + 7.0, Stroke::new(1.5, ON_ACCENT));
            let hr = ui.interact(h.expand(3.0), Id::unique(("alça", end)), Sense::drag()).on_hover_cursor(CursorIcon::ResizeHorizontal).dica(if end { "Fim do trecho (O)" } else { "Começo do trecho (I)" });
            if let Some(q) = hr.interact_pointer_pos().filter(|_| hr.dragged()) {
                on_handle = true;
                let t = t_at(q.x);
                self.set_trim(end, t);
            }
        }
        if let Some(q) = r.interact_pointer_pos().filter(|_| !on_handle && r.is_pointer_button_down_on()) {
            self.seek(t_at(q.x));
        }
        let at = x(self.current().map_or(0.0, |m| m.pos));
        p.vline(at, bar.top() - 2.0..=bar.bottom() + 2.0, Stroke::new(2.0, Color32::WHITE));
        p.circle_filled(pos2(at, bar.top() - 1.0), 4.0, Color32::WHITE);
    }

    fn set_trim(&mut self, end: bool, t: f64) {
        if let Some(m) = self.current_mut() {
            let gap = (4.0 / m.info.fps).min(m.info.duration);
            if end {
                m.trim.1 = t.clamp(m.trim.0 + gap, m.info.duration.max(m.trim.0 + gap));
            } else {
                m.trim.0 = t.clamp(0.0, (m.trim.1 - gap).max(0.0));
            }
        }
    }

    fn right(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let foot = 128.0;
        let h = ui.available_height() - foot;
        let mut s = self.current().map_or_else(|| self.prefs.last.clone(), |m| m.s.clone());
        let was = s.clone();
        ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), h))), |ui| {
            let mut area = ScrollArea::vertical().auto_shrink([false, false]);
            if let Some(y) = self.roll {
                area = area.vertical_scroll_offset(y);
            }
            area.show(ui, |ui| {
                ui.set_width(ui.available_width() - 8.0);
                self.presets(ui, &mut s);
                self.assistant_card(ui, &mut s);
                let m = self.current();
                let auto = m.map_or(Tune::default(), |m| m.auto);
                panels(ui, &mut s, m.map(|m| &m.info), &auto, m.is_some_and(|m| m.analyzed));
                self.file_panel(ui, &mut s);
                ui.add_space(8.0);
            });
        });
        s.fix();
        if s != was {
            let mut again = None;
            match self.current_mut() {
                Some(m) => {
                    m.s = s.clone();
                    if m.analyzed_scan != (s.scan, s.crop) && !ctx.input(|i| i.pointer.any_down()) {
                        m.analyzed_scan = (s.scan, s.crop);
                        again = Some(m.id);
                    }
                }
                None => self.prefs.last = s.clone(),
            }
            if let Some(m) = again.and_then(|id| self.media.iter().find(|m| m.id == id)) {
                self.analyze(m, &ctx);
            }
        }
        // Rodapé: resumo e exportação, sempre à vista.
        let r = ui.available_rect_before_wrap();
        ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, LINE));
        ui.add_space(10.0);
        let one = self.current().map(|m| m.id);
        if let Some(m) = self.current() {
            let g = ffmpeg::geometry(&m.info, &m.s);
            let l = m.s.layout(g.w, g.h);
            let d = m.trim.1 - m.trim.0;
            let (fps, n) = pipeline::output_rate(&m.info, &m.s, d);
            ui.label(RichText::new(format!("{} × {}  →  {} × {}", m.info.w, m.info.h, l.canvas.0, l.canvas.1)).font(FontId::new(13.0, bold())));
            ui.label(muted(format!("{} qps · {} · {} quadros", num(fps), time(n as f64 / fps), n)));
        } else {
            ui.label(heading("Nenhum vídeo aberto"));
            ui.label(muted("Estes ajustes valem para o próximo vídeo."));
        }
        let w = ui.available_width() - 8.0;
        if primary(ui, "Exportar", vec2(w, 36.0), one.is_some()).clicked() {
            self.export(one.into_iter().collect());
        }
        if self.media.len() > 1 {
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("Exportar todos").size(12.0))).clicked() {
                    self.export(self.media.iter().map(|m| m.id).collect());
                }
                if ui.add(egui::Button::new(RichText::new("Usar estes ajustes em todos").size(12.0))).clicked() {
                    for m in &mut self.media {
                        let (scan, crop) = (m.s.scan, m.s.crop);
                        m.s = Settings { scan, crop, ..s.clone() };
                    }
                    self.say("Ajustes copiados para todos os vídeos", false);
                }
            });
        }
    }

    /// Cartão do assistente: mostra a IA encontrada no computador e o campo do pedido.
    fn assistant_card(&mut self, ui: &mut Ui, s: &mut Settings) {
        use crate::assistente::Provider;
        let ctx = ui.ctx().clone();
        let id = self.current().map(|m| m.id);
        let (mut ask, mut search) = (false, false);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(heading("Assistente de IA")).dica("Uma IA olha três quadros do vídeo e escolhe os ajustes pelo seu pedido.");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Configurar").clicked() {
                        self.helper.show = true;
                    }
                });
            });
            // Qual IA: as encontradas neste computador, mais a escolhida à mão.
            let cfg = &mut self.prefs.assistant;
            let now = cfg.provider;
            let mut list: Vec<crate::assistente::Found> = self.helper.found.iter().filter(|f| f.usable).cloned().collect();
            if now != Provider::Nenhum && !list.iter().any(|f| f.provider == now) {
                list.push(crate::assistente::Found { provider: now, detail: "configurada por você".into(), model: cfg.model.clone(), usable: true });
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("IA").size(12.5));
                if self.helper.detecting {
                    ui.spinner();
                    ui.label(muted("Procurando IAs instaladas…"));
                } else if list.is_empty() {
                    ui.label(RichText::new("Nenhuma IA encontrada neste computador").size(12.0).color(MUTED));
                } else {
                    let shown = if now == Provider::Nenhum { "Escolha".to_string() } else { now.label().to_string() };
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("ia-do-assistente").width(250.0).selected_text(shown).show_ui(ui, |ui| {
                            for f in &list {
                                let color = if f.provider.cost().paid { ACCENT } else { GOOD };
                                let text = RichText::new(f.provider.label()).color(color);
                                if ui.selectable_label(f.provider == now, text).dica(&f.detail).clicked() {
                                    cfg.use_found(f);
                                    cfg.chosen = true;
                                }
                            }
                            ui.separator();
                            if ui.selectable_label(false, "Procurar de novo").clicked() {
                                search = true;
                            }
                            if ui.selectable_label(false, "Outra IA ou chave de API…").clicked() {
                                self.helper.show = true;
                            }
                        });
                    });
                }
            });
            let p = cfg.provider;
            if p != Provider::Nenhum {
                ui.label(RichText::new(p.cost().text).size(11.0).color(if p.cost().paid { ACCENT } else { MUTED }));
            } else if !self.helper.detecting {
                ui.label(muted("Instale o Claude Code, o Codex ou o Ollama e clique em Procurar de novo, ou use uma chave de API em Configurar."));
                if ui.small_button("Procurar de novo").clicked() {
                    search = true;
                }
            }
            ui.add_space(2.0);
            ui.label(RichText::new("O que você quer?").size(12.5));
            ui.add(egui::TextEdit::multiline(&mut self.helper.wish).desired_rows(2).desired_width(f32::INFINITY).hint_text("Ex.: tire o ruído sem perder a pele e deixe em 4K"));
            let busy = self.helper.busy.is_some();
            ui.horizontal(|ui| {
                let label = if busy { format!("{} está olhando o vídeo…", p.short()) } else if p == Provider::Nenhum { "Ajustar com IA".into() } else { format!("Ajustar com {}", p.short()) };
                ask = primary(ui, &label, vec2(196.0, 30.0), id.is_some() && !busy && p != Provider::Nenhum).clicked();
                if busy {
                    ui.spinner();
                }
                if let Some((who, _, before)) = &self.helper.last {
                    if Some(*who) == id && !busy && ui.button("Desfazer").dica("Volta aos ajustes de antes do pedido.").clicked() {
                        *s = before.clone();
                        self.helper.last = None;
                    }
                }
            });
            if id.is_none() {
                ui.label(muted("Abra um vídeo para pedir ajustes."));
            }
            if let Some((who, note, _)) = &self.helper.last {
                if Some(*who) == id && !note.is_empty() {
                    ui.label(RichText::new(note).size(12.0).color(TEXT));
                }
            }
        });
        if search {
            self.detect(&ctx);
        }
        if ask {
            self.ask_assistant(&ctx);
        }
    }

    fn presets(&mut self, ui: &mut Ui, s: &mut Settings) {
        let now = self.current().map(|m| m.preset.clone()).unwrap_or_default();
        let all: Vec<(Preset, bool)> = built_in().into_iter().map(|p| (p, false)).chain(self.prefs.user.iter().cloned().map(|p| (p, true))).collect();
        let still = all.iter().find(|(p, _)| p.name == now).is_some_and(|(p, _)| {
            let mut t = s.clone();
            t.apply(&p.settings);
            t == *s
        });
        let shown = if still { now.clone() } else { "Personalizado".into() };
        let mut chosen = None;
        let mut erase = None;
        ui.horizontal(|ui| {
            ui.label(heading("Preset"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("Salvar").size(12.5))).dica("Guardar estes ajustes com um nome").clicked() {
                    self.naming = Some(String::new());
                }
                egui::ComboBox::from_id_salt("preset").width(ui.available_width() - 4.0).height(420.0).selected_text(egui::WidgetText::from(shown)).truncate().show_ui(ui, |ui| {
                    for (i, (p, mine)) in all.iter().enumerate() {
                        if *mine && (i == 0 || !all[i - 1].1) {
                            ui.separator();
                        }
                        ui.horizontal(|ui| {
                            if ui.selectable_label(still && p.name == now, &p.name).clicked() {
                                chosen = Some(p.clone());
                            }
                            if *mine && ui.small_button("Apagar").clicked() {
                                erase = Some(p.name.clone());
                            }
                        });
                    }
                });
            });
        });
        if let Some(p) = chosen {
            s.apply(&p.settings);
            if let Some(m) = self.current_mut() {
                m.preset = p.name;
            }
        }
        if let Some(n) = erase {
            self.prefs.user.retain(|p| p.name != n);
            if !self.test {
                self.prefs.save();
            }
        }
        ui.add_space(2.0);
    }

    fn file_panel(&mut self, ui: &mut Ui, s: &mut Settings) {
        fold(ui, "Arquivo de saída", true, |ui| {
            if pick(ui, "Formato", &mut s.codec, Codec::ALL, |c| c.label()) {
                s.profile = s.codec.usual_profile();
            }
            s.fix();
            let names = s.codec.profiles();
            if !names.is_empty() {
                let all: Vec<usize> = (0..names.len()).collect();
                pick(ui, "Perfil", &mut s.profile, &all, |i| names[i.min(names.len() - 1)]);
            }
            if !s.codec.is_sequence() {
                pick(ui, "Recipiente", &mut s.container, s.codec.containers(), |c| c.label());
            }
            if s.codec.has_quality() {
                let w = ui.available_width();
                segmented(ui, &mut s.use_bitrate, &[(false, "Qualidade"), (true, "Taxa fixa")], w);
                if s.use_bitrate {
                    slider(ui, "Taxa de bits", "Megabits por segundo. Mais é melhor e ocupa mais espaço.", &mut s.bitrate, 1.0..=400.0, 40.0, true, |v| format!("{v:.0} Mb/s"));
                } else {
                    slider(ui, "Qualidade", "Mais qualidade, arquivo maior.", &mut s.quality, 10.0..=100.0, 70.0, true, |v| format!("{v:.0}"));
                }
            }
            if !s.codec.is_sequence() {
                pick(ui, "Áudio", &mut s.audio, Audio::ALL, |a| a.label());
                if s.interp && s.slow > 1.0 {
                    ui.label(muted("Em câmera lenta o arquivo sai sem áudio."));
                }
            }
            ui.label(RichText::new("Pasta").size(12.5));
            let place = self.prefs.out_dir.as_ref().map_or("A mesma pasta do vídeo".into(), |d| d.display().to_string());
            let t = one_line(ui, &place, 12.0, MUTED, ui.available_width());
            ui.label(t);
            ui.horizontal(|ui| {
                if ui.button("Escolher…").clicked() {
                    if let Some(d) = rfd::FileDialog::new().set_title("Onde salvar os vídeos").pick_folder() {
                        self.prefs.out_dir = Some(d);
                    }
                }
                if self.prefs.out_dir.is_some() && ui.button("Mesma do vídeo").clicked() {
                    self.prefs.out_dir = None;
                }
            });
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.show_prefs {
            let r = dialog(Id::unique("preferencias")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.label(RichText::new("Preferências").font(FontId::new(18.0, bold())));
                ui.add_space(6.0);
                toggle_row(ui, "Usar também a placa de vídeo", "O processador e a placa dividem os quadros e a exportação termina antes.", &mut self.prefs.use_gpu);
                toggle_row(ui, "Melhorar o quadro a cada ajuste", "Desligado, a imagem da prévia só é refeita quando você processa a prévia ou muda de vídeo.", &mut self.prefs.auto_still);
                toggle_row(ui, "Tocar o som na prévia", "", &mut self.prefs.sound);
                toggle_row(ui, &format!("Mostrar no {} ao terminar", os::FILES), "", &mut self.prefs.open_when_done);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Final do nome dos arquivos").size(12.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(egui::TextEdit::singleline(&mut self.prefs.suffix).desired_width(150.0));
                    });
                });
                self.prefs.suffix.retain(|c| !"/:\\%".contains(c));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Créditos e licenças").clicked() {
                        self.show_credits = true;
                    }
                    if ui.button("Assistente de IA…").clicked() {
                        self.helper.show = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| primary(ui, "Pronto", vec2(90.0, 30.0), true).clicked()).inner
                })
                .inner
            });
            if r.inner || r.should_close() && !self.show_credits {
                self.show_prefs = false;
                if !self.test {
                    self.prefs.save();
                }
            }
        }
        if self.helper.show {
            self.assistant_dialog(ctx);
        }
        if self.show_credits {
            let r = dialog(Id::unique("creditos")).show(ctx, |ui| {
                ui.set_width(640.0);
                ui.label(RichText::new("Créditos e licenças").font(FontId::new(18.0, bold())));
                crate::creditos::show(ui, &mut self.credits_search);
                ui.add_space(6.0);
                primary(ui, "Fechar", vec2(90.0, 30.0), true).clicked()
            });
            if r.inner || r.should_close() {
                self.show_credits = false;
            }
        }
        if let Some(mut name) = self.naming.take() {
            let mut save = false;
            let r = dialog(Id::unique("nome")).show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(heading("Nome do preset"));
                let e = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY));
                if !e.has_focus() && !e.lost_focus() {
                    e.request_focus();
                }
                save = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.horizontal(|ui| {
                    save |= primary(ui, "Salvar", vec2(90.0, 30.0), !name.trim().is_empty()).clicked();
                    ui.button("Cancelar").clicked()
                })
                .inner
            });
            if save && !name.trim().is_empty() {
                let name = name.trim().to_string();
                let settings = self.current().map_or_else(|| self.prefs.last.clone(), |m| m.s.clone());
                self.prefs.user.retain(|p| p.name != name);
                self.prefs.user.push(Preset { name: name.clone(), settings });
                if let Some(m) = self.current_mut() {
                    m.preset = name;
                }
                if !self.test {
                    self.prefs.save();
                }
            } else if !r.inner && !r.should_close() {
                self.naming = Some(name);
            }
        }
        if self.closing {
            let r = dialog(Id::unique("sair")).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(heading("Ainda há vídeos na fila"));
                ui.label(muted("Se você sair agora, a exportação para e o arquivo incompleto é descartado."));
                ui.add_space(6.0);
                ui.horizontal(|ui| (primary(ui, "Continuar exportando", vec2(170.0, 30.0), true).clicked(), ui.button("Sair mesmo assim").clicked())).inner
            });
            if r.inner.1 {
                self.queue.cancel_all();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if r.inner.0 || r.should_close() {
                self.closing = false;
            }
        }
        if let Some((text, bad, at)) = &self.toast {
            let life = if *bad { 8.0 } else { 3.0 };
            if at.elapsed().as_secs_f32() > life {
                self.toast = None;
            } else {
                egui::Area::new(Id::unique("aviso")).anchor(Align2::CENTER_TOP, vec2(0.0, 60.0)).order(egui::Order::Foreground).show(ctx, |ui| {
                    egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, if *bad { BAD } else { GOOD })).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                        ui.set_max_width(520.0);
                        ui.label(text);
                    });
                });
                ctx.request_repaint_after(Duration::from_millis(300));
            }
        }
    }

    fn assistant_dialog(&mut self, ctx: &egui::Context) {
        use crate::assistente::{self as a, Provider};
        let (mut fetch, mut search) = (false, false);
        let r = dialog(Id::unique("assistente")).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.label(RichText::new("Assistente de IA").font(FontId::new(18.0, bold())));
            ui.label(muted("Você escreve o que quer e a IA escolhida olha o vídeo e muda os ajustes. Você pode desfazer."));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Encontradas neste computador").font(FontId::new(13.0, bold())));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!self.helper.detecting, egui::Button::new("Procurar de novo")).clicked() {
                        search = true;
                    }
                    if self.helper.detecting {
                        ui.spinner();
                    }
                });
            });
            if self.helper.found.is_empty() && !self.helper.detecting {
                ui.label(muted("Nenhuma. O Nítido procura o Claude Code, o Codex, o Ollama rodando e chaves de API guardadas."));
            }
            let mut pick = None;
            for f in &self.helper.found {
                ui.horizontal(|ui| {
                    let color = if !f.usable { MUTED } else if f.provider.cost().paid { ACCENT } else { GOOD };
                    ui.label(RichText::new(f.provider.label()).size(12.5).color(color)).dica(&f.detail);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let on = self.prefs.assistant.provider == f.provider;
                        if f.usable && ui.add_enabled(!on, egui::Button::new(if on { "Em uso" } else { "Usar" }).small()).clicked() {
                            pick = Some(f.clone());
                        }
                    });
                });
                ui.label(RichText::new(&f.detail).size(11.0).color(MUTED));
            }
            if let Some(f) = pick {
                self.prefs.assistant.use_found(&f);
                self.prefs.assistant.chosen = true;
                self.helper.models.clear();
                self.helper.note = None;
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Escolher à mão").font(FontId::new(13.0, bold())));
            let cfg = &mut self.prefs.assistant;
            let before = cfg.provider;
            egui::ComboBox::from_label("Provedor").width(300.0).selected_text(cfg.provider.label()).show_ui(ui, |ui| {
                for p in Provider::ALL {
                    ui.selectable_value(&mut cfg.provider, *p, p.label());
                }
            });
            if cfg.provider != before {
                cfg.chosen = true;
                cfg.model.clear();
                cfg.url.clear();
                self.helper.models.clear();
                self.helper.note = None;
                self.helper.key.clear();
            }
            let p = cfg.provider;
            let cost = p.cost();
            let color = if cost.paid { ACCENT } else { GOOD };
            ui.label(RichText::new(cost.text).size(12.0).color(color));
            if p == Provider::Nenhum {
                return primary(ui, "Pronto", vec2(90.0, 30.0), true).clicked();
            }
            ui.add_space(4.0);
            if p.is_cli() {
                match a::cli_path(p) {
                    Some(f) => ui.label(RichText::new(format!("Encontrado: {}", f.display())).size(11.5).color(GOOD)),
                    None => ui.label(RichText::new(if p == Provider::ClaudeCode {
                        "Não encontrei o Claude Code. Instale pelo site da Anthropic e entre na sua conta uma vez no Terminal."
                    } else {
                        "Não encontrei o Codex. Instale pelo site da OpenAI e entre na sua conta uma vez no Terminal."
                    }).size(11.5).color(BAD)),
                };
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new("Modelo").size(12.5));
                let hint = if p.is_cli() { "o padrão da sua conta" } else if p == Provider::Anthropic { "ex.: claude-opus-5-5" } else { "escolha na lista" };
                ui.add(egui::TextEdit::singleline(&mut cfg.model).desired_width(220.0).hint_text(hint));
                if !p.is_cli() && ui.add_enabled(!self.helper.fetching, egui::Button::new("Buscar modelos")).dica("Lista os modelos da sua conta. Não gasta crédito.").clicked() {
                    fetch = true;
                }
            });
            if !self.helper.models.is_empty() {
                egui::ComboBox::from_id_salt("modelos").width(300.0).selected_text("Escolher da lista").show_ui(ui, |ui| {
                    for m in &self.helper.models {
                        if ui.selectable_label(cfg.model == *m, m).clicked() {
                            cfg.model = m.clone();
                        }
                    }
                });
            }
            if !p.is_cli() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Endereço").size(12.5));
                    ui.add(egui::TextEdit::singleline(&mut cfg.url).desired_width(300.0).hint_text(if p == Provider::Compativel { "https://…/v1" } else { p.default_url() }));
                });
            }
            if p.needs_key() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Chave da API").size(12.5));
                    ui.add(egui::TextEdit::singleline(&mut self.helper.key).password(true).desired_width(200.0).hint_text("cole aqui"));
                    if ui.add_enabled(!self.helper.key.trim().is_empty(), egui::Button::new("Guardar")).clicked() {
                        self.helper.note = Some(match a::save_key(p, &self.helper.key) {
                            Ok(()) => ("Chave guardada no cofre de senhas do sistema.".into(), false),
                            Err(e) => (e, true),
                        });
                        self.helper.key.clear();
                    }
                });
                ui.horizontal(|ui| {
                    match a::key_source(p) {
                        Some(w) => ui.label(RichText::new(format!("Chave {w}.")).size(11.5).color(GOOD)),
                        None => ui.label(RichText::new("Nenhuma chave ainda.").size(11.5).color(MUTED)),
                    };
                    if ui.small_button("Apagar chave").clicked() {
                        self.helper.note = Some(match a::delete_key(p) {
                            Ok(()) => ("Chave apagada.".into(), false),
                            Err(e) => (e, true),
                        });
                    }
                });
            }
            if let Some((t, bad)) = &self.helper.note {
                ui.label(RichText::new(t).size(11.5).color(if *bad { BAD } else { GOOD }));
            }
            ui.add_space(6.0);
            ui.label(muted("O que é enviado: 3 quadros reduzidos do vídeo, os dados técnicos e o seu pedido, só quando você clica em Ajustar. Se o provedor falhar, o Nítido avisa e não troca por outro."));
            ui.add_space(4.0);
            primary(ui, "Pronto", vec2(90.0, 30.0), true).clicked()
        });
        if fetch {
            self.fetch_models(ctx);
        }
        if search {
            self.detect(ctx);
        }
        if r.inner || r.should_close() {
            self.helper.show = false;
            self.helper.key.clear();
            if !self.test {
                self.prefs.save();
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.show_prefs || self.show_credits || self.helper.show || self.naming.is_some() || self.closing {
            return;
        }
        let (open, preview, export) = ctx.input_mut(|i| {
            let mut k = |key| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key));
            (k(Key::O), k(Key::P), k(Key::E))
        });
        if open {
            self.pick_files(ctx);
        }
        let Some((pos, fps)) = self.current().map(|m| (m.pos, m.info.fps)) else { return };
        if preview && self.rendering.is_none() {
            self.render_clip(ctx);
        }
        if export {
            self.export(self.selected.into_iter().collect());
        }
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let hit = |k| ctx.input(|i| i.key_pressed(k) && i.modifiers.is_none());
        if hit(Key::Space) {
            if self.player.is_some() { self.stop() } else { self.play() }
        }
        if hit(Key::ArrowLeft) {
            self.seek(pos - 1.0 / fps);
        }
        if hit(Key::ArrowRight) {
            self.seek(pos + 1.0 / fps);
        }
        if hit(Key::I) {
            self.set_trim(false, pos);
        }
        if hit(Key::O) {
            self.set_trim(true, pos);
        }
        for (k, v) in [(Key::Num1, View::Before), (Key::Num2, View::Split), (Key::Num3, View::Side), (Key::Num4, View::After)] {
            if hit(k) {
                self.view = v;
            }
        }
    }

    fn playback(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.player else { return };
        let (a, b) = p.tick();
        let (pos, over) = (p.position(), p.finished());
        let show = |slot: &mut Option<TextureHandle>, pic: Picture, name: &str| {
            let img = ColorImage::from_rgb(pic.size, &pic.rgb);
            match slot {
                Some(t) => t.set(img, TextureOptions::LINEAR),
                None => *slot = Some(ctx.load_texture(name, img, TextureOptions::LINEAR)),
            }
        };
        if let Some(a) = a {
            // Sem trecho processado, os dois lados mostram o original em movimento.
            if !self.player_has_after {
                self.after = None;
            }
            show(&mut self.before, a, "antes");
        }
        if let Some(b) = b {
            show(&mut self.after, b, "depois");
        }
        if let Some(m) = self.current_mut() {
            m.pos = pos.clamp(0.0, m.info.duration);
        }
        if over {
            let (id, again) = (self.selected, self.player_has_after);
            self.stop();
            if let Some(m) = self.media.iter_mut().find(|m| Some(m.id) == id) {
                m.pos = match &m.clip {
                    Some(c) if again => c.from,
                    _ => m.trim.0,
                };
            }
            // O trecho processado fica em repetição, para comparar com calma.
            if again {
                self.play();
            }
        }
        ctx.request_repaint();
    }

    /// Passos automáticos para conferir a tela nas fotos de teste.
    fn run_script(&mut self, ctx: &egui::Context) {
        if self.script.first().is_some_and(|s| s == "exemplo") {
            self.script.remove(0);
            self.make_sample(ctx);
        }
        if self.script.is_empty() || self.after.is_none() || self.still_busy || self.rendering.is_some() || self.importing > 0 {
            return;
        }
        let step = self.script.remove(0);
        self.last_step = Instant::now();
        let (k, v) = step.split_once('=').unwrap_or((&step, ""));
        match k {
            "ver" => self.view = [View::Before, View::Split, View::Side, View::After][v.parse::<usize>().unwrap_or(1).min(3)],
            "zoom" => self.zoom = v.parse().ok(),
            "previa" => self.render_clip(ctx),
            "exportar" => {
                self.prefs.out_dir = Some(self.temp.clone());
                self.export(self.media.iter().map(|m| m.id).collect());
            }
            "preferencias" => self.show_prefs = true,
            "rolar" => self.roll = v.parse().ok(),
            "apontar" => {
                self.pointer = v.split_once(',').and_then(|(x, y)| Some(egui::pos2(x.parse().ok()?, y.parse().ok()?)));
            }
            "creditos" => {
                self.show_credits = true;
                self.credits_search = v.into();
            }
            "assistente" => {
                if let Ok(p) = serde_json::from_value(serde_json::Value::String(v.into())) {
                    self.prefs.assistant.provider = p;
                    self.prefs.assistant.chosen = true;
                }
            }
            "assistente_tela" => self.helper.show = true,
            "pedido" => {
                self.helper.wish = v.into();
                self.ask_assistant(ctx);
            }
            "esperar_ia" => {
                if self.helper.busy.is_some() {
                    self.script.insert(0, step);
                }
            }
            "altura" => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(1440.0, v.parse().unwrap_or(900.0)))),
            "preset" => {
                if let (Some(m), Some(p)) = (self.current_mut(), built_in().get(v.parse::<usize>().unwrap_or(0))) {
                    m.s.apply(&p.settings);
                    m.preset = p.name.clone();
                }
            }
            "esperar" => {
                if self.queue.busy() > 0 {
                    self.script.insert(0, step);
                }
            }
            "ajuste" => {
                if let (Some(m), Some((f, x))) = (self.current_mut(), v.split_once(':')) {
                    let mut j = serde_json::to_value(&m.s).unwrap_or_default();
                    j[f] = serde_json::from_str(x).unwrap_or_else(|_| x.into());
                    if let Ok(s) = serde_json::from_value(j) {
                        m.s = s;
                        m.s.fix();
                    }
                }
            }
            _ => {}
        }
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(p) = self.pointer.take() {
            raw.events.push(egui::Event::PointerMoved(p));
        }
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.messages(ctx);
        if self.prefs.open_when_done {
            // Cada item terminado é mostrado uma única vez.
            for i in self.queue.list() {
                if matches!(i.state(), State::Done(_)) && !i.progress.pause.swap(true, Relaxed) {
                    open(&i.job.out, i.job.settings.codec.is_sequence(), true);
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            self.import(dropped, &ctx);
        }
        self.keys(&ctx);
        self.playback(&ctx);
        self.want_still(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.queue.busy() > 0 && !self.closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.closing = true;
        }

        let panel = |m: Margin| egui::Frame::new().fill(PANEL).inner_margin(m);
        egui::Panel::top("topo").exact_size(48.0).frame(panel(Margin::symmetric(8, 0))).show(ui, |ui| self.top_bar(ui));
        egui::Panel::left("esquerda").exact_size(248.0).resizable(false).frame(panel(Margin::same(10))).show(ui, |ui| self.left(ui));
        egui::Panel::right("direita").exact_size(344.0).resizable(false).frame(panel(Margin { left: 12, right: 8, top: 10, bottom: 8 })).show(ui, |ui| self.right(ui));
        if self.current().is_some() {
            egui::Panel::bottom("tempo").exact_size(104.0).frame(panel(Margin::symmetric(10, 8))).show(ui, |ui| self.timeline(ui));
        }
        egui::CentralPanel::no_frame().show(ui, |ui| self.viewer(ui));
        self.dialogs(&ctx);

        if self.shot.is_some() {
            self.run_script(&ctx);
            // Depois do último passo, espera as animações assentarem.
            let ready = self.last_step.elapsed() > Duration::from_millis(700) && self.importing == 0 && self.script.is_empty() && self.rendering.is_none() && self.helper.busy.is_none() && (self.media.is_empty() || self.after.is_some() && (self.player.is_some() || !self.still_busy));
            let late = self.born.elapsed() > Duration::from_secs(90);
            let (file, n, sent) = self.shot.as_mut().unwrap();
            *n += 1;
            // Cerca de 120 quadros; com um vídeo aberto, espera a prévia ficar pronta.
            if (*n >= 120 && (ready || late)) && !*sent {
                *sent = true;
                let file = file.clone();
                ctx.request_screenshot(move |img| {
                    let px: Vec<u8> = img.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
                    if let Some(d) = file.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let ok = image::save_buffer(&file, &px, img.resolution()[0] as u32, img.resolution()[1] as u32, image::ColorType::Rgb8);
                    std::process::exit(if ok.is_ok() { 0 } else { 1 });
                });
            }
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if !self.test {
            if let Some(s) = self.current().map(|m| m.s.clone()) {
                self.prefs.last = s;
            }
            self.prefs.save();
        }
        self.player = None;
        self.queue.cancel_all();
        if let Some((_, p)) = &self.rendering {
            p.cancel.store(true, Relaxed);
        }
        // Dá um instante para as gravações interrompidas apagarem o arquivo incompleto.
        let t = Instant::now();
        while self.queue.busy() > 0 && t.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_dir_all(&self.temp);
    }
}

fn dialog(id: Id) -> egui::Modal {
    let f = egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::same(20));
    egui::Modal::new(id).frame(f)
}

/// Símbolo do aplicativo: um quadro pequeno que cresce e fica nítido.
pub fn mark(p: &egui::Painter, r: Rect) {
    let u = r.width() / 22.0;
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(r.min + vec2(x, y) * u, vec2(w, h) * u);
    p.rect_filled(at(0.0, 0.0, 22.0, 22.0), CornerRadius::same((5.0 * u) as u8), ACCENT);
    for (x, y) in [(4.0, 12.0), (4.0, 15.5), (7.5, 15.5)] {
        p.rect_filled(at(x, y, 2.7, 2.7), CornerRadius::ZERO, ON_ACCENT);
    }
    p.add(egui::Shape::convex_polygon(vec![r.min + vec2(8.0, 4.0) * u, r.min + vec2(18.0, 4.0) * u, r.min + vec2(18.0, 14.0) * u], ON_ACCENT, Stroke::NONE));
}

fn one_line(ui: &Ui, text: &str, size: f32, color: Color32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(20.0));
    ui.painter().layout_job(job)
}

/// Abre o arquivo, ou mostra onde ele está.
fn open(f: &Path, seq: bool, reveal: bool) {
    let target = if seq { f.parent().unwrap_or(f) } else { f };
    os::open(target, reveal && !seq);
}

/// Bloco com chave de ligar; o conteúdo só aparece quando está ligado.
fn section(ui: &mut Ui, title: &str, hint: &str, on: &mut bool, body: impl FnOnce(&mut Ui)) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(heading(title)).dica(hint);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| switch(ui, on, title));
        });
        if *on {
            body(ui);
        }
    });
}

/// Bloco que abre e fecha com um clique no título.
fn fold(ui: &mut Ui, title: &str, open: bool, body: impl FnOnce(&mut Ui)) {
    card(ui, |ui| {
        let id = Id::unique(("bloco", title));
        let mut on = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(open);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, true, on, title));
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, title, FontId::new(13.0, bold()), TEXT);
        let c = r.right_center() - vec2(12.0, 0.0);
        let s = Stroke::new(1.6, if resp.hovered() || resp.has_focus() { TEXT } else { MUTED });
        let d = if on { 2.5 } else { -2.5 };
        ui.painter().line_segment([c + vec2(-5.0, d), c - vec2(0.0, d)], s);
        ui.painter().line_segment([c - vec2(0.0, d), c + vec2(5.0, d)], s);
        if resp.clicked() {
            on = !on;
            ui.data_mut(|m| m.insert_temp(id, on));
        }
        if on {
            body(ui);
        }
    });
}

fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

/// Modelo de melhoria.
fn model_pick(ui: &mut Ui, name: &str, model: &mut Model) {
    pick(ui, name, model, &[Model::Realista, Model::Animacao, Model::Rapido], |m| m.label());
}

/// Os blocos de ajuste.
fn panels(ui: &mut Ui, s: &mut Settings, info: Option<&Info>, auto: &Tune, analyzed: bool) {
    let pct = |v: f32| format!("{v:.0}");
    let signed = |v: f32| if v > 0.5 { format!("+{v:.0}") } else { format!("{v:.0}") };

    fold(ui, "Resolução", true, |ui| {
        pick(ui, "Tamanho", &mut s.size, Size::ALL, |v| v.label());
        if s.size == Size::Livre {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Largura × altura").size(12.5));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(egui::DragValue::new(&mut s.custom[1]).range(16..=8192));
                    ui.label("×");
                    ui.add(egui::DragValue::new(&mut s.custom[0]).range(16..=8192));
                });
            });
        }
        if !matches!(s.size, Size::Original | Size::X2 | Size::X4) {
            pick(ui, "Enquadramento", &mut s.fit, Fit::ALL, |v| v.label());
        }
    });

    let mut on = s.enhance;
    section(ui, "Melhoria de imagem", "Recria detalhe e limpa defeitos com redes neurais.", &mut on, |ui| {
        model_pick(ui, "Modelo", &mut s.model);
        let w = ui.available_width();
        segmented(ui, &mut s.tuning, &Tuning::ALL.iter().map(|t| (*t, t.label())).collect::<Vec<_>>(), w);
        if s.tuning != Tuning::Manual {
            ui.label(muted(match (info.is_some(), analyzed, s.tuning) {
                (false, ..) => "Os valores são medidos quando você abre um vídeo.",
                (_, false, _) => "Medindo ruído, blocos e nitidez do vídeo…",
                (_, _, Tuning::Auto) => "Valores medidos neste vídeo.",
                _ => "Some ou tire do valor medido neste vídeo.",
            }));
        }
        let rows: [(&str, &str, fn(&mut Tune) -> &mut f32); 7] = [
            ("Corrigir compressão", "Apaga quadradinhos e sujeira de vídeo muito comprimido.", |t| &mut t.compression),
            ("Realçar detalhes", "Quanto do detalhe criado pela IA aparece. 50 é o natural.", |t| &mut t.detail),
            ("Nitidez", "Reforça as bordas no final.", |t| &mut t.sharpen),
            ("Reduzir ruído", "Remove granulado. Alto demais deixa a pele lisa.", |t| &mut t.noise),
            ("Tirar halos", "Remove o contorno claro em volta de objetos.", |t| &mut t.dehalo),
            ("Suavizar serrilhado", "Alisa degraus em linhas inclinadas.", |t| &mut t.antialias),
            ("Recuperar original", "Traz de volta a textura da gravação.", |t| &mut t.recover),
        ];
        let mut shown = *auto;
        for (name, hint, get) in rows {
            match s.tuning {
                Tuning::Auto => {
                    slider(ui, name, hint, get(&mut shown), 0.0..=100.0, 0.0, false, pct);
                }
                Tuning::Relativo => {
                    slider(ui, name, hint, get(&mut s.relative), -100.0..=100.0, 0.0, true, signed);
                }
                Tuning::Manual => {
                    let d = *get(&mut Tune::default());
                    slider(ui, name, hint, get(&mut s.manual), 0.0..=100.0, d, true, pct);
                }
            }
        }
        if s.tuning == Tuning::Manual && ui.button("Copiar os valores medidos").clicked() {
            s.manual = *auto;
        }
        if s.tuning == Tuning::Relativo && s.relative != Tune::ZERO && ui.button("Zerar").clicked() {
            s.relative = Tune::ZERO;
        }
        ui.separator();
        toggle_row(ui, "Segunda passada", "Limpa primeiro e amplia depois, com outro modelo. Demora o dobro.", &mut s.second);
        if s.second {
            model_pick(ui, "Segundo modelo", &mut s.second_model);
            slider(ui, "Força da segunda passada", "", &mut s.second_strength, 0.0..=100.0, 50.0, true, pct);
        }
    });
    s.enhance = on;

    let mut on = s.interp;
    section(ui, "Câmera lenta e quadros", "Cria quadros novos entre os que existem.", &mut on, |ui| {
        pick(ui, "Modelo", &mut s.interp_model, Interp::ALL, |v| v.label());
        let w = ui.available_width();
        segmented(ui, &mut s.slow, &[(1.0, "Normal"), (2.0, "2×"), (4.0, "4×"), (8.0, "8×"), (16.0, "16×")], w);
        pick(ui, "Taxa de quadros", &mut s.fps, &[0.0, 23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0, 100.0, 120.0], |v| match v {
            0.0 => "Igual ao original",
            23.976 => "23,976",
            24.0 => "24",
            25.0 => "25",
            29.97 => "29,97",
            30.0 => "30",
            50.0 => "50",
            59.94 => "59,94",
            60.0 => "60",
            100.0 => "100",
            _ => "120",
        });
        toggle_row(ui, "Trocar quadros repetidos", "Encontra quadros iguais e recria o movimento que falta.", &mut s.dedupe);
        if s.dedupe {
            slider(ui, "Sensibilidade", "Mais alto: quadros só parecidos também contam como repetidos.", &mut s.dedupe_sens, 1.0..=100.0, 10.0, true, pct);
        }
    });
    s.interp = on;

    let mut on = s.stab;
    section(ui, "Estabilização", "Tira o tremor da câmera.", &mut on, |ui| {
        let w = ui.available_width();
        segmented(ui, &mut s.stab_mode, &StabMode::ALL.iter().map(|t| (*t, t.label())).collect::<Vec<_>>(), w);
        slider(ui, "Força", "Mais força deixa a câmera mais parada e corta mais as bordas.", &mut s.stab_strength, 0.0..=100.0, 50.0, true, pct);
        toggle_row(ui, "Corrigir inclinação do sensor", "Desentorta linhas em movimentos rápidos de câmera.", &mut s.stab_rolling);
        pick(ui, "Tremor fino", &mut s.stab_passes, &[1, 2, 3, 4, 5], |v| ["1 passada", "2 passadas", "3 passadas", "4 passadas", "5 passadas"][v as usize - 1]);
        ui.label(muted("Aparece quando você processa a prévia."));
    });
    s.stab = on;

    let mut on = s.deblur;
    section(ui, "Borrão de movimento", "Reduz o borrão causado pelo movimento da câmera.", &mut on, |ui| {
        slider(ui, "Força", "", &mut s.deblur_amount, 0.0..=100.0, 50.0, true, pct);
        ui.label(muted("Corrige só o borrão da câmera, não o de pessoas ou objetos. Aparece quando você processa a prévia."));
    });
    s.deblur = on;

    let mut on = s.hdr;
    let source_hdr = info.is_some_and(|i| i.is_hdr());
    section(ui, "Converter para HDR", "Aumenta o brilho das partes claras para telas HDR.", &mut on, |ui| {
        if source_hdr {
            ui.label(muted("Este vídeo já é HDR e continua assim."));
            return;
        }
        slider(ui, "Brilho máximo", "", &mut s.hdr_peak, 400.0..=4000.0, 1000.0, true, |v| format!("{v:.0} nits"));
        slider(ui, "Exposição", "", &mut s.hdr_exposure, -2.0..=2.0, 0.0, true, |v| num(v as f64));
        slider(ui, "Saturação", "", &mut s.hdr_saturation, -50.0..=50.0, 10.0, true, signed);
        ui.label(muted("Grava em 10 bits. A prévia é uma aproximação na tela comum."));
    });
    s.hdr = on;

    let mut on = s.grain;
    section(ui, "Grão de filme", "Textura fina que tira o aspecto liso demais.", &mut on, |ui| {
        slider(ui, "Quantidade", "", &mut s.grain_amount, 0.0..=100.0, 20.0, true, pct);
        slider(ui, "Tamanho", "", &mut s.grain_size, 1.0..=5.0, 1.5, true, |v| num((v * 10.0).round() as f64 / 10.0));
    });
    s.grain = on;

    let special = s.scan != Scan::Progressivo || s.crop != [0.0; 4];
    fold(ui, "Entrada e corte", special, |ui| {
        pick(ui, "Tipo de vídeo", &mut s.scan, Scan::ALL, |v| v.label());
        if s.scan == Scan::Entrelacado {
            toggle_row(ui, "Dobrar os quadros", "Cada campo vira um quadro: movimento duas vezes mais suave.", &mut s.double_rate);
        }
        for (i, n) in ["Cortar esquerda", "Cortar topo", "Cortar direita", "Cortar base"].into_iter().enumerate() {
            let mut v = s.crop[i] * 100.0;
            if slider(ui, n, "", &mut v, 0.0..=45.0, 0.0, true, |v| format!("{}%", num((v * 10.0).round() as f64 / 10.0))) {
                s.crop[i] = (v * 10.0).round() / 1000.0;
            }
        }
        if s.crop != [0.0; 4] && ui.button("Desfazer o corte").clicked() {
            s.crop = [0.0; 4];
        }
    });
}
