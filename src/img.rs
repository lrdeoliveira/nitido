//! Quadros em ponto flutuante (planos R, G, B em 0..1) e operações básicas.
use rayon::prelude::*;

#[derive(Clone, Default)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    /// R, depois G, depois B, cada plano com w*h valores.
    pub d: Vec<f32>,
}

impl Frame {
    pub fn new(w: usize, h: usize) -> Self {
        Self { w, h, d: vec![0.0; w * h * 3] }
    }
    pub fn plane(&self, c: usize) -> &[f32] {
        let n = self.w * self.h;
        &self.d[c * n..(c + 1) * n]
    }
    pub fn from_rgb48(w: usize, h: usize, b: &[u8]) -> Self {
        let mut f = Frame::new(w, h);
        let n = w * h;
        let (r, gb) = f.d.split_at_mut(n);
        let (g, bl) = gb.split_at_mut(n);
        r.par_chunks_mut(w).zip(g.par_chunks_mut(w)).zip(bl.par_chunks_mut(w)).zip(b.par_chunks(w * 6)).for_each(|(((r, g), bl), s)| {
            for (x, p) in s.chunks_exact(6).enumerate() {
                let v = |i: usize| u16::from_le_bytes([p[i], p[i + 1]]) as f32 / 65535.0;
                r[x] = v(0);
                g[x] = v(2);
                bl[x] = v(4);
            }
        });
        f
    }
    pub fn to_rgb48(&self, out: &mut Vec<u8>) {
        out.resize(self.w * self.h * 6, 0);
        let (r, g, b) = (self.plane(0), self.plane(1), self.plane(2));
        out.par_chunks_mut(self.w * 6).enumerate().for_each(|(y, row)| {
            let o = y * self.w;
            for (x, p) in row.chunks_exact_mut(6).enumerate() {
                for (c, pl) in [r, g, b].iter().enumerate() {
                    let v = (pl[o + x].clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
                    p[c * 2..c * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
            }
        });
    }
    pub fn to_rgb8(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.w * self.h * 3];
        let (r, g, b) = (self.plane(0), self.plane(1), self.plane(2));
        out.par_chunks_mut(self.w * 3).enumerate().for_each(|(y, row)| {
            let o = y * self.w;
            for (x, p) in row.chunks_exact_mut(3).enumerate() {
                for (c, pl) in [r, g, b].iter().enumerate() {
                    p[c] = (pl[o + x].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
        });
        out
    }
    pub fn luma(&self) -> Vec<f32> {
        let (r, g, b) = (self.plane(0), self.plane(1), self.plane(2));
        r.par_iter().zip(g).zip(b).map(|((r, g), b)| 0.2126 * r + 0.7152 * g + 0.0722 * b).collect()
    }
    /// Soma um ajuste de brilho (por pixel) aos três canais.
    pub fn add_luma(&mut self, delta: &[f32]) {
        let n = self.w * self.h;
        self.d.par_chunks_mut(n).for_each(|p| p.iter_mut().zip(delta).for_each(|(v, d)| *v += d));
    }
    /// Média de diferença absoluta numa grade esparsa: barata e suficiente para detectar cortes e repetidos.
    pub fn diff(&self, o: &Frame) -> f32 {
        if self.w != o.w || self.h != o.h {
            return 1.0;
        }
        let (a, b) = (self.plane(1), o.plane(1));
        let step = (self.w * self.h / 20000).max(1) | 1;
        let (mut s, mut n) = (0.0, 0);
        let mut i = 0;
        while i < a.len() {
            s += (a[i] - b[i]).abs();
            n += 1;
            i += step;
        }
        s / n as f32
    }
    pub fn resized(&self, w: usize, h: usize) -> Frame {
        if w == self.w && h == self.h {
            return self.clone();
        }
        let mut out = Frame::new(w, h);
        let full = Region { x0: 0, y0: 0, x1: w, y1: h };
        resample(&self.d, self.w, self.h, (0.0, 0.0), (self.w as f64 / w as f64, self.h as f64 / h as f64), &mut out, full);
        out
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

fn lanczos(x: f64) -> f64 {
    let x = x.abs();
    if x < 1e-8 {
        1.0
    } else if x >= 3.0 {
        0.0
    } else {
        let p = std::f64::consts::PI * x;
        3.0 * p.sin() * (p / 3.0).sin() / (p * p)
    }
}

/// Pesos por pixel de destino: (primeiro índice de origem, pesos). Bordas repetem o último pixel.
fn weights(d0: usize, d1: usize, ratio: f64, origin: f64, n: usize) -> Vec<(Vec<usize>, Vec<f32>)> {
    let wide = ratio.max(1.0);
    (d0..d1)
        .map(|d| {
            let c = (d as f64 + 0.5) * ratio - 0.5 - origin;
            let lo = (c - 3.0 * wide).ceil() as i64;
            let hi = (c + 3.0 * wide).floor() as i64;
            let mut w: Vec<f64> = (lo..=hi).map(|i| lanczos((i as f64 - c) / wide)).collect();
            let s: f64 = w.iter().sum();
            w.iter_mut().for_each(|v| *v /= s);
            ((lo..=hi).map(|i| i.clamp(0, n as i64 - 1) as usize).collect(), w.iter().map(|v| *v as f32).collect())
        })
        .collect()
}

/// Reamostra (Lanczos) os três planos de `src` para a região `r` de `out`.
/// `origin` é onde `src` começa dentro da imagem de origem completa; `ratio` é origem/destino.
pub fn resample(src: &[f32], sw: usize, sh: usize, origin: (f64, f64), ratio: (f64, f64), out: &mut Frame, r: Region) {
    let wx = weights(r.x0, r.x1, ratio.0, origin.0, sw);
    let wy = weights(r.y0, r.y1, ratio.1, origin.1, sh);
    let rw = r.x1 - r.x0;
    let (ow, n) = (out.w, out.w * out.h);
    let y_min = wy.iter().map(|(i, _)| i[0]).min().unwrap_or(0);
    let y_max = wy.iter().map(|(i, _)| *i.last().unwrap()).max().unwrap_or(0);
    for c in 0..3 {
        let sp = &src[c * sw * sh..(c + 1) * sw * sh];
        let mut tmp = vec![0f32; rw * (y_max - y_min + 1)];
        tmp.par_chunks_mut(rw).enumerate().for_each(|(i, row)| {
            let s = &sp[(y_min + i) * sw..(y_min + i + 1) * sw];
            for (x, (idx, w)) in wx.iter().enumerate() {
                let contiguous = idx[idx.len() - 1] - idx[0] + 1 == idx.len();
                row[x] = if contiguous {
                    s[idx[0]..idx[0] + w.len()].iter().zip(w).map(|(a, b)| a * b).sum()
                } else {
                    idx.iter().zip(w).map(|(i, b)| s[*i] * b).sum()
                };
            }
        });
        let op = &mut out.d[c * n..(c + 1) * n];
        op[r.y0 * ow..r.y1 * ow].par_chunks_mut(ow).enumerate().for_each(|(y, row)| {
            let dst = &mut row[r.x0..r.x1];
            dst.fill(0.0);
            let (idx, w) = &wy[y];
            for (i, k) in idx.iter().zip(w) {
                let s = &tmp[(i - y_min) * rw..(i - y_min + 1) * rw];
                dst.iter_mut().zip(s).for_each(|(d, s)| *d += s * k);
            }
        });
    }
}

/// Desfoque gaussiano separável de um plano.
pub fn gauss(p: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    let rad = (sigma * 2.6).ceil().max(1.0) as i64;
    let mut k: Vec<f32> = (-rad..=rad).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let s: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= s);
    let mut a = vec![0f32; w * h];
    a.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let s = &p[y * w..(y + 1) * w];
        for (x, o) in row.iter_mut().enumerate() {
            let mut v = 0.0;
            for (j, c) in k.iter().enumerate() {
                let i = (x as i64 + j as i64 - rad).clamp(0, w as i64 - 1) as usize;
                v += s[i] * c;
            }
            *o = v;
        }
    });
    let mut b = vec![0f32; w * h];
    b.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (j, c) in k.iter().enumerate() {
            let i = (y as i64 + j as i64 - rad).clamp(0, h as i64 - 1) as usize;
            row.iter_mut().zip(&a[i * w..(i + 1) * w]).for_each(|(o, s)| *o += s * c);
        }
    });
    b
}

/// Mínimo e máximo locais numa janela quadrada de raio `r`.
pub fn min_max(p: &[f32], w: usize, h: usize, r: usize) -> (Vec<f32>, Vec<f32>) {
    let pass = |src: &[f32], horizontal: bool, f: fn(f32, f32) -> f32| {
        let mut out = vec![0f32; w * h];
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            if horizontal {
                let s = &src[y * w..(y + 1) * w];
                for (x, o) in row.iter_mut().enumerate() {
                    *o = s[x.saturating_sub(r)..(x + r + 1).min(w)].iter().copied().reduce(f).unwrap();
                }
            } else {
                let (a, b) = (y.saturating_sub(r), (y + r + 1).min(h));
                row.copy_from_slice(&src[a * w..(a + 1) * w]);
                for i in a + 1..b {
                    row.iter_mut().zip(&src[i * w..(i + 1) * w]).for_each(|(o, s)| *o = f(*o, *s));
                }
            }
        });
        out
    };
    let lo = pass(&pass(p, true, f32::min), false, f32::min);
    let hi = pass(&pass(p, true, f32::max), false, f32::max);
    (lo, hi)
}

/// Amostra bilinear com borda repetida.
pub fn sample(p: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let x = x.clamp(0.0, w as f32 - 1.0);
    let y = y.clamp(0.0, h as f32 - 1.0);
    let (xi, yi) = (x as usize, y as usize);
    let (x1, y1) = ((xi + 1).min(w - 1), (yi + 1).min(h - 1));
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    let a = p[yi * w + xi] * (1.0 - fx) + p[yi * w + x1] * fx;
    let b = p[y1 * w + xi] * (1.0 - fx) + p[y1 * w + x1] * fx;
    a * (1.0 - fy) + b * fy
}
