//! Toca o original e, quando existe, o trecho processado, lado a lado no mesmo relógio.
use crate::ffmpeg::{self, Info, Reader};
use crate::settings::Settings;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};
use std::time::Instant;

pub struct Picture {
    pub at: f64,
    pub size: [usize; 2],
    pub rgb: Vec<u8>,
}

struct Track {
    rx: Receiver<Picture>,
    next: Option<Picture>,
    over: bool,
}

/// Tamanho de tela: no máximo 1600 × 900, sempre par.
fn fit(w: usize, h: usize) -> (usize, usize) {
    let k = (1600.0 / w as f64).min(900.0 / h as f64).min(1.0);
    let e = |v: usize| ((v as f64 * k / 2.0).round() as usize * 2).max(2);
    (e(w), e(h))
}

impl Track {
    /// `stretch`: quanto o tempo deste vídeo é esticado no relógio (câmera lenta).
    fn start(path: &Path, info: &Info, s: &Settings, from: f64, dur: f64, stretch: f64) -> Option<Track> {
        let g = ffmpeg::geometry(info, s);
        let (w, h) = fit(g.w, g.h);
        let fps = g.fps.min(60.0);
        let mut r = Reader::screen(path, info, s, from, dur, w, h, fps).ok()?;
        let (tx, rx) = sync_channel(6);
        let hdr = info.is_hdr();
        std::thread::spawn(move || {
            let mut i = 0u64;
            while let Some(b) = r.next() {
                let mut rgb = b.to_vec();
                if hdr {
                    let mut f = crate::img::Frame::new(w, h);
                    let n = w * h;
                    for (k, p) in rgb.chunks_exact(3).enumerate() {
                        for c in 0..3 {
                            f.d[c * n + k] = p[c] as f32 / 255.0;
                        }
                    }
                    crate::effects::hdr_to_screen(&mut f);
                    rgb = f.to_rgb8();
                }
                if tx.send(Picture { at: i as f64 / fps * stretch, size: [w, h], rgb }).is_err() {
                    break;
                }
                i += 1;
            }
        });
        Some(Track { rx, next: None, over: false })
    }
    /// Última imagem que já deveria estar na tela.
    fn advance(&mut self, now: f64) -> Option<Picture> {
        let mut show = None;
        loop {
            if self.next.is_none() {
                match self.rx.try_recv() {
                    Ok(p) => self.next = Some(p),
                    Err(TryRecvError::Disconnected) => {
                        self.over = true;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            if self.next.as_ref().is_some_and(|p| p.at <= now) { show = self.next.take() } else { break }
        }
        show
    }
}

pub struct Player {
    a: Option<Track>,
    b: Option<Track>,
    sound: Option<Child>,
    clock: Option<Instant>,
    from: f64,
    slow: f64,
    length: f64,
}

pub struct Clip<'a> {
    pub path: &'a Path,
    pub info: &'a Info,
    /// Segundos dentro do trecho processado onde começar.
    pub offset: f64,
}

impl Player {
    pub fn start(src: &Path, info: &Info, s: &Settings, from: f64, dur: f64, clip: Option<Clip>, slow: f64, sound: bool) -> Player {
        let slow = if clip.is_some() { slow } else { 1.0 };
        let a = Track::start(src, info, s, from, dur, slow);
        let plain = Settings::default();
        let b = clip.and_then(|c| Track::start(c.path, c.info, &plain, c.offset, dur * slow, 1.0));
        let sound = (sound && slow == 1.0 && info.audio.is_some())
            .then(|| ffmpeg::command("ffplay").ok())
            .flatten()
            .and_then(|mut c| {
                c.args(["-v", "quiet", "-nodisp", "-vn", "-autoexit", "-ss", &format!("{from:.3}"), "-t", &format!("{dur:.3}"), "-i"])
                    .arg(src)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            });
        Player { a, b, sound, clock: None, from, slow, length: dur * slow }
    }
    /// Novas imagens (original, processado) para agora.
    pub fn tick(&mut self) -> (Option<Picture>, Option<Picture>) {
        // O relógio só começa quando os dois lados têm a primeira imagem.
        if self.clock.is_none() {
            let ready = [&mut self.a, &mut self.b].into_iter().flatten().all(|t| {
                if t.next.is_none() {
                    match t.rx.try_recv() {
                        Ok(p) => t.next = Some(p),
                        Err(TryRecvError::Disconnected) => t.over = true,
                        Err(TryRecvError::Empty) => {}
                    }
                }
                t.next.is_some() || t.over
            });
            if !ready {
                return (None, None);
            }
            self.clock = Some(Instant::now());
        }
        let now = self.now();
        (self.a.as_mut().and_then(|t| t.advance(now)), self.b.as_mut().and_then(|t| t.advance(now)))
    }
    fn now(&self) -> f64 {
        self.clock.map_or(0.0, |c| c.elapsed().as_secs_f64())
    }
    /// Posição no vídeo original.
    pub fn position(&self) -> f64 {
        self.from + self.now().min(self.length) / self.slow
    }
    pub fn finished(&self) -> bool {
        let over = |t: &Option<Track>| t.as_ref().is_none_or(|t| t.over && t.next.is_none());
        self.now() >= self.length || over(&self.a) && over(&self.b)
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        if let Some(mut c) = self.sound.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
