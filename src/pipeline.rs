//! Processa um vídeo do começo ao fim: ler, estabilizar, criar quadros, melhorar, gravar.
use crate::ai::{Flow, Upscaler};
use crate::effects;
use crate::ffmpeg::{self, Geometry, Info, Output, Reader, Writer};
use crate::img::Frame;
use crate::settings::*;
use crate::stab::{self, Plan};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

pub const CANCELLED: &str = "Cancelado";
/// Diferença média entre quadros a partir da qual é outra cena (estimado).
const CUT: f32 = 0.12;

pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
    pub pause: AtomicBool,
    /// A placa de vídeo entrou no time (para o modo sem janela informar).
    pub gpu: AtomicBool,
    stage: Mutex<(&'static str, Instant, Duration, Option<Instant>)>,
}
impl Default for Progress {
    fn default() -> Self {
        Progress {
            done: 0.into(),
            total: 0.into(),
            cancel: false.into(),
            pause: false.into(),
            gpu: false.into(),
            stage: Mutex::new(("Na fila", Instant::now(), Duration::ZERO, None)),
        }
    }
}
impl Progress {
    fn begin(&self, name: &'static str, total: u64) {
        self.done.store(0, Relaxed);
        self.total.store(total, Relaxed);
        *self.stage.lock().unwrap() = (name, Instant::now(), Duration::ZERO, None);
    }
    pub fn stage(&self) -> &'static str {
        self.stage.lock().unwrap().0
    }
    pub fn fraction(&self) -> f32 {
        (self.done.load(Relaxed) as f32 / self.total.load(Relaxed).max(1) as f32).min(1.0)
    }
    /// (quadros por segundo, segundos que faltam), sem contar o tempo em pausa.
    pub fn speed(&self) -> Option<(f32, f32)> {
        let s = self.stage.lock().unwrap();
        let paused = s.2 + s.3.map(|p| p.elapsed()).unwrap_or_default();
        let t = s.1.elapsed().saturating_sub(paused).as_secs_f32();
        let d = self.done.load(Relaxed);
        if d < 2 || t < 0.2 {
            return None;
        }
        let fps = d as f32 / t;
        Some((fps, self.total.load(Relaxed).saturating_sub(d) as f32 / fps))
    }
    /// Espera enquanto estiver pausado. Falso quando foi cancelado.
    fn go(&self) -> bool {
        while self.pause.load(Relaxed) && !self.cancel.load(Relaxed) {
            self.stage.lock().unwrap().3.get_or_insert_with(Instant::now);
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut s = self.stage.lock().unwrap();
        if let Some(p) = s.3.take() {
            s.2 += p.elapsed();
        }
        !self.cancel.load(Relaxed)
    }
}

#[derive(Clone)]
pub struct Job {
    pub src: PathBuf,
    pub info: Info,
    pub settings: Settings,
    pub auto: Tune,
    pub from: f64,
    pub dur: f64,
    pub out: PathBuf,
    pub gpu: bool,
}

/// Taxa de quadros e quantidade de quadros do resultado.
pub fn output_rate(info: &Info, s: &Settings, dur: f64) -> (f64, u64) {
    let g = ffmpeg::geometry(info, s);
    let fps = if s.interp && s.fps > 0.0 { s.fps } else { g.fps };
    let slow = if s.interp { s.slow as f64 } else { 1.0 };
    (fps, (dur * slow * fps).round().max(1.0) as u64)
}

/// Melhora um quadro já pronto e o coloca na tela final. Reaproveita as redes carregadas.
pub struct Enhancer {
    first: Option<Upscaler>,
    second: Option<Upscaler>,
    gpu: bool,
}

impl Enhancer {
    pub fn new(gpu: bool) -> Self {
        Enhancer { first: None, second: None, gpu }
    }
    fn load<'a>(slot: &'a mut Option<Upscaler>, model: Model, added: &str, noise: f32, w: usize, h: usize, gpu: bool) -> Result<&'a mut Upscaler, String> {
        let added = (model == Model::Adicionada).then(|| crate::extra::find(added)).flatten();
        if !slot.as_ref().is_some_and(|u| u.matches(model, added.as_ref(), noise, w, h, gpu)) {
            *slot = None;
            *slot = Some(Upscaler::new(model, added.as_ref(), noise, w, h, gpu)?);
        }
        Ok(slot.as_mut().unwrap())
    }
    pub fn prepare(&mut self, s: &Settings, t: &Tune, w: usize, h: usize) -> Result<(), String> {
        if s.enhance {
            if s.model != Model::Rapido {
                Self::load(&mut self.first, s.model, &s.added, t.noise, w, h, self.gpu)?;
            }
            if s.second && s.second_model != Model::Rapido {
                Self::load(&mut self.second, s.second_model, &s.second_added, t.noise * 0.5, w, h, self.gpu)?;
            }
        }
        Ok(())
    }
    /// A placa de vídeo dá o mesmo resultado que o processador? Confere um bloco de teste.
    pub fn agrees_with(&mut self, cpu: &mut Enhancer) -> bool {
        let (Some(a), Some(b)) = (self.first.as_mut(), cpu.first.as_mut()) else { return true };
        match (a.probe(), b.probe()) {
            (Ok(x), Ok(y)) => x.len() == y.len() && x.iter().zip(&y).map(|(p, q)| (p - q).abs()).sum::<f32>() / (x.len().max(1) as f32) < 0.01,
            _ => false,
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn pass(slot: &mut Option<Upscaler>, gpu: bool, model: Model, added: &str, t: &Tune, f: &Frame, w: usize, h: usize) -> Result<Frame, String> {
        let base = f.resized(w, h);
        let ai = if model == Model::Rapido { base.clone() } else { Self::load(slot, model, added, t.noise, f.w, f.h, gpu)?.run(f, w, h)? };
        Ok(effects::finish(ai, &base, t, w as f32 / f.w as f32))
    }
    pub fn run(&mut self, f: Frame, s: &Settings, t: &Tune, index: u64, source_hdr: bool) -> Result<Frame, String> {
        let l = s.layout(f.w, f.h);
        let (w, h) = l.scaled;
        let mut o = if !s.enhance {
            f.resized(w, h)
        } else if s.second {
            let clean = Self::pass(&mut self.first, self.gpu, s.model, &s.added, t, &f, f.w, f.h)?;
            let k = s.second_strength / 100.0;
            let t2 = Tune { noise: t.noise * 0.5, detail: 50.0, sharpen: t.sharpen * 0.5 * k, recover: 100.0 * (1.0 - k), compression: 0.0, ..*t };
            Self::pass(&mut self.second, self.gpu, s.second_model, &s.second_added, &t2, &clean, w, h)?
        } else {
            Self::pass(&mut self.first, self.gpu, s.model, &s.added, t, &f, w, h)?
        };
        if l.canvas != l.scaled {
            o = place(&o, l.canvas.0, l.canvas.1);
        }
        if s.grain {
            let size = s.grain_size * (o.h as f32 / 1080.0).max(1.0);
            effects::grain(&mut o, s.grain_amount, size, index + 1);
        }
        if s.hdr && !source_hdr {
            effects::to_hdr(&mut o, s.hdr_peak, s.hdr_exposure, s.hdr_saturation);
        }
        Ok(o)
    }
}

/// Centraliza o quadro na tela final: corta o que sobra, completa com preto o que falta.
fn place(f: &Frame, w: usize, h: usize) -> Frame {
    let mut o = Frame::new(w, h);
    let (cw, ch) = (w.min(f.w), h.min(f.h));
    let (sx, sy, dx, dy) = ((f.w - cw) / 2, (f.h - ch) / 2, (w - cw) / 2, (h - ch) / 2);
    for c in 0..3 {
        for y in 0..ch {
            let a = c * f.w * f.h + (sy + y) * f.w + sx;
            let b = c * w * h + (dy + y) * w + dx;
            o.d[b..b + cw].copy_from_slice(&f.d[a..a + cw]);
        }
    }
    o
}

fn measure(job: &Job, g: Geometry, p: &Progress) -> Result<Plan, String> {
    p.begin("Medindo o movimento", (job.dur * g.fps).round() as u64);
    let w = stab::MEASURE_W;
    let h = ((w as f64 * g.h as f64 / g.w as f64 / 2.0).round() as usize * 2).max(32);
    let mut r = Reader::gray(&job.src, &job.info, &job.settings, job.from, job.dur, w, h)?;
    let mut steps = vec![];
    let mut last: Option<Vec<u8>> = None;
    while let Some(f) = r.next() {
        if !p.go() {
            return Err(CANCELLED.into());
        }
        let m = match &last {
            Some(l) => {
                let d: u64 = l.iter().zip(f).map(|(a, b)| a.abs_diff(*b) as u64).sum();
                // Numa troca de cena não existe movimento para medir.
                if d as f32 / l.len() as f32 > 45.0 { Default::default() } else { stab::measure(l, f, w, h) }
            }
            None => Default::default(),
        };
        steps.push(m);
        last = Some(f.to_vec());
        p.done.fetch_add(1, Relaxed);
    }
    Ok(stab::plan(steps, g.fps, g.w as f32 / g.h as f32, &job.settings))
}

/// Entrega os quadros de origem já estabilizados, com o tempo de cada um.
struct Source<'a> {
    reader: Reader,
    g: Geometry,
    i: usize,
    plan: Option<Plan>,
    s: &'a Settings,
}
impl Source<'_> {
    fn next(&mut self) -> Option<(f64, Frame)> {
        let b = self.reader.next()?;
        let mut f = Frame::from_rgb48(self.g.w, self.g.h, b);
        if let Some(p) = &self.plan {
            if self.s.deblur {
                if let Some(m) = p.step.get(self.i) {
                    let w = f.w as f32;
                    effects::deblur(&mut f, m.x * w, m.y * w, self.s.deblur_amount / 50.0);
                }
            }
            f = p.apply(&f, self.i);
        }
        let t = self.i as f64 / self.g.fps;
        self.i += 1;
        Some((t, f))
    }
    /// Pula quadros repetidos (no máximo quatro seguidos, para não apagar uma pausa de verdade).
    fn next_new(&mut self, last: &Frame) -> Option<(f64, Frame)> {
        let limit = self.s.dedupe_sens / 100.0 * 0.02;
        for _ in 0..4 {
            let n = self.next()?;
            if !self.s.dedupe || n.1.diff(last) > limit {
                return Some(n);
            }
        }
        self.next()
    }
}

fn produce(job: &Job, plan: Option<Plan>, g: Geometry, n_out: u64, fps: f64, tx: mpsc::SyncSender<(u64, Frame)>, p: &Progress) -> Result<(), String> {
    let s = &job.settings;
    let tune = s.tune(&job.auto);
    let reader = Reader::full(&job.src, &job.info, s, s.enhance.then_some(&tune), job.from, job.dur)?;
    let mut src = Source { reader, g, i: 0, plan, s };
    let gone = |_| CANCELLED.to_string();
    let Some(mut a) = src.next() else {
        std::thread::sleep(Duration::from_millis(100));
        return Err(format!("Não consegui ler os quadros deste vídeo. {}", src.reader.error()));
    };
    if !s.interp {
        let mut k = 0;
        loop {
            if !p.go() {
                return Err(CANCELLED.into());
            }
            tx.send((k, a.1)).map_err(gone)?;
            k += 1;
            match src.next() {
                Some(n) => a = n,
                None => return Ok(()),
            }
        }
    }
    let step = 1.0 / (fps * s.slow as f64);
    let mut flow = if s.interp_model == Interp::Fluxo { Some(Flow::new(g.w, g.h)?) } else { None };
    let mut b = src.next_new(&a.1);
    let mut cut = b.as_ref().is_some_and(|b| b.1.diff(&a.1) > CUT);
    for k in 0..n_out {
        if !p.go() {
            return Err(CANCELLED.into());
        }
        let t = k as f64 * step;
        let near = 0.02 / g.fps;
        while b.as_ref().is_some_and(|b| b.0 <= t + near) {
            a = b.take().unwrap();
            b = src.next_new(&a.1);
            cut = b.as_ref().is_some_and(|b| b.1.diff(&a.1) > CUT);
        }
        let f = match &b {
            Some(b) if !cut && t - a.0 > near => {
                let x = ((t - a.0) / (b.0 - a.0)) as f32;
                match (&mut flow, s.interp_model) {
                    (Some(flow), _) => flow.between(&a.1, &b.1, x)?,
                    (_, Interp::Mistura) => {
                        let mut m = a.1.clone();
                        m.d.iter_mut().zip(&b.1.d).for_each(|(u, v)| *u += (v - *u) * x);
                        m
                    }
                    _ => if x < 0.5 { a.1.clone() } else { b.1.clone() },
                }
            }
            _ => a.1.clone(),
        };
        tx.send((k, f)).map_err(gone)?;
    }
    Ok(())
}

pub fn run(job: &Job, p: &Progress) -> Result<(), String> {
    let s = &job.settings;
    let g = ffmpeg::geometry(&job.info, s);
    let plan = if s.stab || s.deblur { Some(measure(job, g, p)?) } else { None };
    let tune = s.tune(&job.auto);
    let (fps, n_out) = output_rate(&job.info, s, job.dur);
    p.begin("Preparando a IA", n_out);

    let mut team = vec![Enhancer::new(false)];
    team[0].prepare(s, &tune, g.w, g.h)?;
    if job.gpu && s.enhance && s.model != Model::Rapido {
        // A placa de vídeo entra como reforço; se não aceitar a rede, o processador faz tudo.
        let mut e = Enhancer::new(true);
        // Fora do Mac a placa é conferida contra o processador antes de entrar no time.
        if e.prepare(s, &tune, g.w, g.h).is_ok() && (cfg!(target_os = "macos") || e.agrees_with(&mut team[0])) {
            team.push(e);
            p.gpu.store(true, Relaxed);
        }
    }
    if !p.go() {
        return Err(CANCELLED.into());
    }
    let canvas = s.layout(g.w, g.h).canvas;
    let slow = s.interp && s.slow > 1.0;
    let o = Output { file: &job.out, w: canvas.0, h: canvas.1, fps, from: job.from, dur: job.dur, with_audio: !slow };
    let mut writer = Writer::new(&job.src, &job.info, s, &o)?;
    p.begin("Processando", n_out);

    let (tx, rx) = mpsc::sync_channel::<(u64, Frame)>(2);
    let rx = Mutex::new(rx);
    let (dtx, drx) = mpsc::sync_channel::<Result<(u64, Vec<u8>), String>>(3);
    let hdr_in = job.info.is_hdr();
    let result = std::thread::scope(|sc| {
        let feeder = sc.spawn(|| produce(job, plan, g, n_out, fps, tx, p));
        for mut e in team {
            let (dtx, rx, tune) = (dtx.clone(), &rx, &tune);
            sc.spawn(move || {
                loop {
                    let next = rx.lock().unwrap().recv();
                    let Ok((k, f)) = next else { break };
                    let r = e.run(f, s, tune, k, hdr_in).map(|o| {
                        let mut b = vec![];
                        o.to_rgb48(&mut b);
                        (k, b)
                    });
                    if dtx.send(r).is_err() {
                        break;
                    }
                }
            });
        }
        drop(dtx);
        let mut waiting = BTreeMap::new();
        let mut next = 0;
        let mut outcome = Ok(());
        while let Ok(r) = drx.recv() {
            match r {
                Ok((k, b)) => {
                    waiting.insert(k, b);
                    while let Some(b) = waiting.remove(&next) {
                        if outcome.is_ok() {
                            outcome = writer.write(&b);
                        }
                        next += 1;
                        p.done.store(next, Relaxed);
                    }
                }
                Err(e) => outcome = Err(e),
            }
            if outcome.is_err() {
                p.cancel.store(true, Relaxed);
            }
        }
        let fed = feeder.join().unwrap_or_else(|_| Err("O processamento parou de repente.".into()));
        outcome.and(fed)
    });
    if let Err(e) = result {
        drop(writer);
        if !s.codec.is_sequence() {
            let _ = std::fs::remove_file(&job.out);
        }
        return Err(e);
    }
    p.begin("Finalizando o arquivo", 1);
    writer.finish()?;
    p.done.store(1, Relaxed);
    Ok(())
}

/// Olha três pontos do vídeo e sugere os controles.
pub fn analyze(src: &Path, info: &Info, s: &Settings) -> Option<(effects::Health, Tune)> {
    let g = ffmpeg::geometry(info, s);
    let mut all = vec![];
    for at in [0.15, 0.5, 0.8] {
        let mut r = Reader::full(src, info, s, None, info.duration * at, 1.5 / g.fps).ok()?;
        if let Some(b) = r.next() {
            all.push(effects::inspect(&Frame::from_rgb48(g.w, g.h, b)));
        }
    }
    let n = all.len() as f32;
    if all.is_empty() {
        return None;
    }
    let avg = |f: fn(&effects::Health) -> f32| all.iter().map(f).sum::<f32>() / n;
    let h = effects::Health { noise: avg(|h| h.noise), blocks: avg(|h| h.blocks), crisp: avg(|h| h.crisp) };
    Some((h, effects::recommend(&h)))
}

/// Um único quadro, antes e depois, para a prévia parada.
pub fn still(src: &Path, info: &Info, s: &Settings, auto: &Tune, t: f64, e: &mut Enhancer) -> Result<(Frame, Frame), String> {
    let g = ffmpeg::geometry(info, s);
    let tune = s.tune(auto);
    let read = |from: f64, n: usize, tune: Option<&Tune>| -> Result<Frame, String> {
        let mut r = Reader::full(src, info, s, tune, from, (n as f64 + 0.5) / g.fps)?;
        let mut last = None;
        for _ in 0..n {
            match r.next() {
                Some(b) => last = Some(Frame::from_rgb48(g.w, g.h, b)),
                None => break,
            }
        }
        last.ok_or_else(|| "Não consegui ler este ponto do vídeo.".into())
    };
    let t = t.min(info.duration - 1.5 / info.fps).max(0.0);
    let before = read(t, 1, None)?;
    // A redução de ruído olha para trás: lê alguns quadros antes.
    let lead = ((t * g.fps) as usize).min(4);
    let input = if s.enhance && (tune.noise > 0.5 || tune.compression > 0.5) { read(t - lead as f64 / g.fps, lead + 1, Some(&tune))? } else { before.clone() };
    let mut after = e.run(input, s, &tune, (t * g.fps) as u64, info.is_hdr())?;
    let mut before = before;
    if s.hdr && !info.is_hdr() || info.is_hdr() {
        effects::hdr_to_screen(&mut after);
    }
    if info.is_hdr() {
        effects::hdr_to_screen(&mut before);
    }
    Ok((before, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nitido-teste-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn trimmed_slow_motion_and_image_sequence_round_trip() {
        let d = folder("seq");
        let src = d.join("a.mp4");
        ffmpeg::make_sample(&src).unwrap();
        let info = ffmpeg::probe(&src, &[]).unwrap();
        assert_eq!((info.w, info.h, info.fps.round()), (480, 360, 24.0));
        let s = Settings { enhance: false, size: Size::Hd, interp: true, slow: 2.0, codec: Codec::Png, ..Settings::default() };
        let out = d.join("seq").join("q_%06d.png");
        let job = Job { src, info, settings: s, auto: Tune::default(), from: 1.0, dur: 0.5, out, gpu: false };
        run(&job, &Progress::default()).unwrap();
        assert_eq!(std::fs::read_dir(d.join("seq")).unwrap().count(), 24);
        let (pattern, args) = ffmpeg::sequence(&d.join("seq/q_000005.png"), 24.0).unwrap();
        let back = ffmpeg::probe(&pattern, &args).unwrap();
        assert_eq!((back.w, back.h), (960, 720));
        assert!((back.duration - 1.0).abs() < 0.05);
        let mut r = Reader::full(&pattern, &back, &Settings::default(), None, 0.0, 1.0).unwrap();
        assert!(r.next().is_some());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn cancel_stops_and_leaves_no_broken_file() {
        let d = folder("cancela");
        let src = d.join("a.mp4");
        ffmpeg::make_sample(&src).unwrap();
        let info = ffmpeg::probe(&src, &[]).unwrap();
        let out = d.join("b.mp4");
        let job = Job { src, info, settings: Settings::default(), auto: Tune::default(), from: 0.0, dur: 6.0, out: out.clone(), gpu: false };
        let p = Progress::default();
        let r = std::thread::scope(|s| {
            let h = s.spawn(|| run(&job, &p));
            while p.done.load(Relaxed) < 3 || p.stage() != "Processando" {
                std::thread::sleep(Duration::from_millis(10));
            }
            p.pause.store(true, Relaxed);
            std::thread::sleep(Duration::from_millis(700));
            let held = p.done.load(Relaxed);
            std::thread::sleep(Duration::from_millis(400));
            assert_eq!(held, p.done.load(Relaxed), "a pausa não segurou");
            p.cancel.store(true, Relaxed);
            h.join().unwrap()
        });
        assert_eq!(r, Err(CANCELLED.to_string()));
        assert!(!out.exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
