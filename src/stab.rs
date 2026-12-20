//! Estabilização: mede o movimento da câmera, suaviza o caminho e reposiciona cada quadro.
use crate::img::Frame;
use crate::settings::{Settings, StabMode};
use rayon::prelude::*;

/// Largura dos quadros usados para medir movimento.
pub const MEASURE_W: usize = 384;
const BLOCK: usize = 16;
/// Parte do tempo de um quadro que o sensor leva para ler a imagem (estimado).
const READOUT: f32 = 0.5;
const MAX_ZOOM: f32 = 1.35;

/// Movimento do conteúdo: deslocamento em fração da largura, rotação em radianos e zoom em log.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub x: f32,
    pub y: f32,
    pub rot: f32,
    pub zoom: f32,
}
impl Motion {
    fn map(self, o: Motion, f: impl Fn(f32, f32) -> f32) -> Motion {
        Motion { x: f(self.x, o.x), y: f(self.y, o.y), rot: f(self.rot, o.rot), zoom: f(self.zoom, o.zoom) }
    }
}

fn half(p: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (hw, hh) = (w / 2, h / 2);
    let mut o = vec![0u8; hw * hh];
    for y in 0..hh {
        for x in 0..hw {
            let i = y * 2 * w + x * 2;
            o[y * hw + x] = ((p[i] as u32 + p[i + 1] as u32 + p[i + w] as u32 + p[i + w + 1] as u32 + 2) / 4) as u8;
        }
    }
    o
}

/// Soma das diferenças entre o bloco em `a` e o mesmo bloco deslocado em `b`. None se sai da imagem.
fn sad(a: &[u8], b: &[u8], w: usize, h: usize, x: usize, y: usize, n: usize, d: (i32, i32)) -> Option<u32> {
    let (bx, by) = (x as i32 + d.0, y as i32 + d.1);
    if bx < 0 || by < 0 || bx as usize + n > w || by as usize + n > h {
        return None;
    }
    let mut s = 0;
    for r in 0..n {
        let p = &a[(y + r) * w + x..][..n];
        let q = &b[(by as usize + r) * w + bx as usize..][..n];
        s += p.iter().zip(q).map(|(u, v)| u.abs_diff(*v) as u32).sum::<u32>();
    }
    Some(s)
}

/// Movimento do quadro `a` para o seguinte `b`.
pub fn measure(a: &[u8], b: &[u8], w: usize, h: usize) -> Motion {
    let (ha, hb) = (half(a, w, h), half(b, w, h));
    let (hw, hh) = (w / 2, h / 2);
    let mut blocks = vec![];
    for y in (BLOCK..h.saturating_sub(BLOCK * 2)).step_by(BLOCK + 4) {
        for x in (BLOCK..w.saturating_sub(BLOCK * 2)).step_by(BLOCK + 4) {
            blocks.push((x, y));
        }
    }
    let vecs: Vec<(f32, f32, f32, f32)> = blocks
        .par_iter()
        .filter_map(|&(x, y)| {
            let px: Vec<f32> = (0..BLOCK).flat_map(|r| a[(y + r) * w + x..][..BLOCK].iter().map(|v| *v as f32)).collect();
            let m = px.iter().sum::<f32>() / px.len() as f32;
            if px.iter().map(|v| (v - m).powi(2)).sum::<f32>() / (px.len() as f32) < 20.0 {
                return None; // liso demais para medir
            }
            let mut best = (u32::MAX, (0, 0));
            for dy in -12..=12 {
                for dx in -12..=12 {
                    if let Some(s) = sad(&ha, &hb, hw, hh, x / 2, y / 2, BLOCK / 2, (dx, dy)) {
                        let s = s * 16 + (dx * dx + dy * dy) as u32;
                        if s < best.0 {
                            best = (s, (dx, dy));
                        }
                    }
                }
            }
            let c = (best.1.0 * 2, best.1.1 * 2);
            let mut fine = (u32::MAX, c);
            for dy in -2..=2 {
                for dx in -2..=2 {
                    let d = (c.0 + dx, c.1 + dy);
                    if let Some(s) = sad(a, b, w, h, x, y, BLOCK, d) {
                        if s < fine.0 {
                            fine = (s, d);
                        }
                    }
                }
            }
            let d = fine.1;
            let sub = |ox: i32, oy: i32| -> f32 {
                let l = sad(a, b, w, h, x, y, BLOCK, (d.0 - ox, d.1 - oy));
                let r = sad(a, b, w, h, x, y, BLOCK, (d.0 + ox, d.1 + oy));
                match (l, r) {
                    (Some(l), Some(r)) => {
                        let (l, m, r) = (l as f32, fine.0 as f32, r as f32);
                        // As diferenças absolutas formam um V, não uma parábola.
                        let k = l.max(r) - m;
                        if k > 0.0 { ((l - r) / (2.0 * k)).clamp(-0.5, 0.5) } else { 0.0 }
                    }
                    _ => 0.0,
                }
            };
            let n = BLOCK as f32 / 2.0;
            Some((x as f32 + n - w as f32 / 2.0, y as f32 + n - h as f32 / 2.0, d.0 as f32 + sub(1, 0), d.1 as f32 + sub(0, 1)))
        })
        .collect();
    fit(&vecs, w as f32)
}

/// Ajusta deslocamento + rotação + zoom aos vetores, ignorando objetos que se movem sozinhos.
fn fit(v: &[(f32, f32, f32, f32)], w: f32) -> Motion {
    if v.len() < 6 {
        return Motion::default();
    }
    let median = |f: &dyn Fn(&(f32, f32, f32, f32)) -> f32| {
        let mut a: Vec<f32> = v.iter().map(f).collect();
        a.sort_by(f32::total_cmp);
        a[a.len() / 2]
    };
    // dx = k*x - r*y + tx ; dy = r*x + k*y + ty
    let (mut k, mut r, mut tx, mut ty) = (0.0f32, 0.0f32, median(&|p| p.2), median(&|p| p.3));
    for round in 0..12 {
        let soft = if round < 4 { 3.0 } else { 1.0 };
        let (mut sw, mut sx, mut sy, mut sdx, mut sdy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let ws: Vec<f32> = v
            .iter()
            .map(|p| {
                let e = ((k * p.0 - r * p.1 + tx - p.2).powi(2) + (r * p.0 + k * p.1 + ty - p.3).powi(2)) / (soft * soft);
                1.0 / (1.0 + e).powi(2)
            })
            .collect();
        for (p, c) in v.iter().zip(&ws) {
            sw += c;
            sx += c * p.0;
            sy += c * p.1;
            sdx += c * p.2;
            sdy += c * p.3;
        }
        let (mx, my, mdx, mdy) = (sx / sw, sy / sw, sdx / sw, sdy / sw);
        let (mut q, mut sk, mut sr) = (1e-3, 0.0, 0.0);
        for (p, c) in v.iter().zip(&ws) {
            let (x, y, dx, dy) = (p.0 - mx, p.1 - my, p.2 - mdx, p.3 - mdy);
            q += c * (x * x + y * y);
            sk += c * (x * dx + y * dy);
            sr += c * (x * dy - y * dx);
        }
        k = sk / q;
        r = sr / q;
        tx = mdx - k * mx + r * my;
        ty = mdy - r * mx - k * my;
    }
    Motion { x: tx / w, y: ty / w, rot: r.clamp(-0.1, 0.1), zoom: k.clamp(-0.1, 0.1) }
}

/// Correção de cada quadro e o zoom único que esconde as bordas.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub fix: Vec<Motion>,
    pub step: Vec<Motion>,
    pub zoom: f32,
    pub mirror: bool,
    pub rolling: bool,
}

fn smooth(path: &[Motion], sigma: f32) -> Vec<Motion> {
    let rad = (sigma * 2.5).ceil() as i64;
    let k: Vec<f32> = (-rad..=rad).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let n = path.len() as i64;
    (0..n)
        .map(|i| {
            let (mut s, mut t) = (Motion::default(), 0.0);
            for (j, c) in k.iter().enumerate() {
                let at = i + j as i64 - rad;
                if at < 0 || at >= n {
                    continue;
                }
                // Janela simétrica: perto das pontas usa só os pares que existem dos dois lados.
                let twin = 2 * i - at;
                if twin < 0 || twin >= n {
                    continue;
                }
                s = s.map(path[at as usize], |a, b| a + b * c);
                t += c;
            }
            s.map(s, |a, _| a / t)
        })
        .collect()
}

/// Ponto de origem para um ponto de saída, ambos medidos a partir do centro e em fração da largura.
fn source(p: (f32, f32), m: &Motion, zoom: f32) -> (f32, f32) {
    let (x, y) = (p.0 / zoom - m.x, p.1 / zoom - m.y);
    let (s, c) = (-m.rot).sin_cos();
    let k = (-m.zoom).exp();
    ((x * c - y * s) * k, (x * s + y * c) * k)
}

pub fn plan(steps: Vec<Motion>, fps: f64, aspect: f32, s: &Settings) -> Plan {
    let mut at = Motion::default();
    let path: Vec<Motion> = steps
        .iter()
        .map(|m| {
            at = at.map(*m, |a, b| a + b);
            at
        })
        .collect();
    // De 0,1 s a 1,5 s de suavização, conforme a força.
    let sigma = ((0.1 + 1.4 * s.stab_strength / 100.0) * fps as f32).max(0.8);
    let mut soft = path.clone();
    for _ in 0..s.stab_passes.max(1) {
        soft = smooth(&soft, sigma);
    }
    let mut fix: Vec<Motion> = soft.iter().zip(&path).map(|(a, b)| a.map(*b, |a, b| a - b)).collect();
    if !s.stab {
        fix.iter_mut().for_each(|m| *m = Motion::default());
    }
    let mirror = s.stab_mode == StabMode::QuadroInteiro;
    let mut zoom = 1.0;
    if !mirror && s.stab {
        let (hx, hy) = (0.5, 0.5 / aspect);
        let covers = |fix: &[Motion], z: f32| {
            fix.iter().all(|m| {
                [(-hx, -hy), (hx, -hy), (-hx, hy), (hx, hy)].iter().all(|p| {
                    let q = source(*p, m, z);
                    q.0.abs() <= hx + 1e-3 && q.1.abs() <= hy + 1e-3
                })
            })
        };
        loop {
            zoom = 1.0;
            while zoom < MAX_ZOOM && !covers(&fix, zoom) {
                zoom += 0.005;
            }
            if zoom < MAX_ZOOM {
                break;
            }
            // Tremor grande demais: corrige menos em vez de cortar quase tudo.
            fix.iter_mut().for_each(|m| *m = m.map(*m, |a, _| a * 0.85));
        }
    }
    Plan { fix, step: steps, zoom, mirror, rolling: s.stab && s.stab_rolling }
}

fn cubic(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [-0.5 * t3 + t2 - 0.5 * t, 1.5 * t3 - 2.5 * t2 + 1.0, -1.5 * t3 + 2.0 * t2 + 0.5 * t, 0.5 * t3 - 0.5 * t2]
}

impl Plan {
    pub fn apply(&self, f: &Frame, i: usize) -> Frame {
        let i = i.min(self.fix.len().saturating_sub(1));
        let Some(m) = self.fix.get(i) else { return f.clone() };
        if *m == Motion::default() && self.zoom == 1.0 && !self.rolling {
            return f.clone();
        }
        let (w, h) = (f.w, f.h);
        let (cx, cy, wf) = ((w as f32 - 1.0) / 2.0, (h as f32 - 1.0) / 2.0, w as f32);
        let step = self.step[i];
        let fold = |v: i64, n: i64| -> usize {
            if self.mirror {
                let p = (2 * n - 2).max(1);
                let v = v.rem_euclid(p);
                (if v >= n { p - v } else { v }) as usize
            } else {
                v.clamp(0, n - 1) as usize
            }
        };
        let mut out = Frame::new(w, h);
        let n = w * h;
        let (r, gb) = out.d.split_at_mut(n);
        let (g, b) = gb.split_at_mut(n);
        r.par_chunks_mut(w).zip(g.par_chunks_mut(w)).zip(b.par_chunks_mut(w)).enumerate().for_each(|(y, ((r, g), b))| {
            for x in 0..w {
                let (mut sx, mut sy) = source(((x as f32 - cx) / wf, (y as f32 - cy) / wf), m, self.zoom);
                if self.rolling {
                    let late = READOUT * (sy * wf / h as f32);
                    sx += step.x * late;
                    sy += step.y * late;
                }
                let (px, py) = (sx * wf + cx, sy * wf + cy);
                let (x0, y0) = (px.floor(), py.floor());
                let (kx, ky) = (cubic(px - x0), cubic(py - y0));
                let xs: [usize; 4] = std::array::from_fn(|j| fold(x0 as i64 - 1 + j as i64, w as i64));
                let ys: [usize; 4] = std::array::from_fn(|j| fold(y0 as i64 - 1 + j as i64, h as i64));
                let mut v = [0f32; 3];
                for (yy, ky) in ys.iter().zip(&ky) {
                    for (xx, kx) in xs.iter().zip(&kx) {
                        let (i, k) = (yy * w + xx, kx * ky);
                        v[0] += f.d[i] * k;
                        v[1] += f.d[n + i] * k;
                        v[2] += f.d[2 * n + i] * k;
                    }
                }
                r[x] = v[0];
                g[x] = v[1];
                b[x] = v[2];
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(x: f32, y: f32) -> f32 {
        let n = |a: f32, b: f32, c: f32| (x * a + y * b + c).sin();
        128.0 + 30.0 * (n(0.21, 0.13, 0.0) + n(-0.17, 0.29, 1.0) + n(0.08, -0.05, 2.0)) + 20.0 * n(0.61, 0.4, 0.5) * n(-0.3, 0.55, 0.2)
    }
    fn gray(w: usize, h: usize, m: Motion) -> Vec<u8> {
        // Conteúdo que se moveu por `m`: cada ponto vem da posição anterior.
        (0..w * h)
            .map(|i| {
                let p = (((i % w) as f32 - w as f32 / 2.0) / w as f32, ((i / w) as f32 - h as f32 / 2.0) / w as f32);
                let q = source(p, &m, 1.0);
                texture(q.0 * w as f32, q.1 * w as f32).clamp(0.0, 255.0) as u8
            })
            .collect()
    }

    #[test]
    fn measures_camera_motion() {
        let (w, h) = (384, 216);
        let m = Motion { x: 5.3 / 384.0, y: -3.6 / 384.0, rot: 0.01, zoom: 0.005 };
        let got = measure(&gray(w, h, Motion::default()), &gray(w, h, m), w, h);
        assert!((got.x - m.x).abs() * 384.0 < 0.25 && (got.y - m.y).abs() * 384.0 < 0.25, "{got:?}");
        assert!((got.rot - m.rot).abs() < 0.002 && (got.zoom - m.zoom).abs() < 0.002, "{got:?}");
    }

    #[test]
    fn shake_goes_away_and_borders_stay_hidden() {
        let shake: Vec<Motion> = (0..120)
            .map(|i| Motion { x: if i == 0 { 0.0 } else { 0.004 + 0.01 * (i as f32 * 2.1).sin() }, y: 0.008 * (i as f32 * 1.7).cos(), ..Motion::default() })
            .collect();
        let s = Settings { stab: true, ..Settings::default() };
        let p = plan(shake.clone(), 30.0, 16.0 / 9.0, &s);
        assert!(p.zoom > 1.0 && p.zoom < MAX_ZOOM);
        let mut jitter = (0.0, 0.0);
        for i in 41..80 {
            let moved = shake[i].x + p.fix[i].x - p.fix[i - 1].x;
            jitter.0 += (shake[i].x - 0.004).abs();
            jitter.1 += (moved - 0.004).abs();
        }
        assert!(jitter.1 < jitter.0 * 0.1, "{jitter:?}");
    }
}
