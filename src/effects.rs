//! Acabamento por quadro: os sete controles, desfoque de movimento, grão, HDR e a análise automática.
use crate::img::{Frame, gauss, min_max, sample};
use crate::settings::Tune;
use rayon::prelude::*;

/// Junta o resultado da IA com a ampliação fiel (`base`) conforme os controles.
pub fn finish(mut ai: Frame, base: &Frame, t: &Tune, scale: f32) -> Frame {
    let n = ai.w * ai.h;
    keep_color(&mut ai, base);
    // Detalhe: 50 usa a IA como ela é; acima disso reforça o que ela acrescentou.
    let gain = (0.5 + t.detail / 100.0) * (1.0 - 0.8 * t.recover / 100.0);
    if (gain - 1.0).abs() > 0.004 {
        ai.d.par_iter_mut().zip(&base.d).for_each(|(a, b)| *a = b + (*a - b) * gain);
    }
    if t.antialias > 0.5 {
        antialias(&mut ai, t.antialias / 100.0, scale);
    }
    if t.sharpen > 0.5 {
        let y = ai.luma();
        let soft = gauss(&y, ai.w, ai.h, (0.7 * scale).clamp(0.7, 4.0));
        let k = 1.6 * t.sharpen / 100.0;
        let delta: Vec<f32> = y.par_iter().zip(&soft).map(|(a, b)| (k * (a - b)).clamp(-0.12, 0.12)).collect();
        ai.add_luma(&delta);
    }
    if t.dehalo > 0.5 {
        let k = t.dehalo / 100.0;
        let r = scale.round().clamp(1.0, 6.0) as usize;
        for c in 0..3 {
            let (lo, hi) = min_max(base.plane(c), ai.w, ai.h, r);
            ai.d[c * n..(c + 1) * n].par_iter_mut().zip(&lo).zip(&hi).for_each(|((v, lo), hi)| {
                *v += (v.clamp(*lo, *hi) - *v) * k;
            });
        }
    }
    ai
}

/// As redes desviam um pouco a cor. Devolve a cor média local do original, sem mexer no detalhe.
fn keep_color(ai: &mut Frame, base: &Frame) {
    const CELL: usize = 24;
    let (w, h) = (ai.w, ai.h);
    let (cw, ch) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let n = w * h;
    for c in 0..3 {
        let bp = base.plane(c);
        let plane = &mut ai.d[c * n..(c + 1) * n];
        let mut cells = vec![0f32; cw * ch];
        cells.par_chunks_mut(cw).enumerate().for_each(|(cy, row)| {
            let mut count = vec![0u32; cw];
            for y in cy * CELL..((cy + 1) * CELL).min(h) {
                for x in 0..w {
                    row[x / CELL] += bp[y * w + x] - plane[y * w + x];
                    count[x / CELL] += 1;
                }
            }
            row.iter_mut().zip(&count).for_each(|(v, n)| *v /= *n as f32);
        });
        let cells = gauss(&cells, cw, ch, 1.0);
        plane.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            let fy = (y as f32 + 0.5) / CELL as f32 - 0.5;
            for (x, v) in row.iter_mut().enumerate() {
                *v += sample(&cells, cw, ch, (x as f32 + 0.5) / CELL as f32 - 0.5, fy);
            }
        });
    }
}

/// Suaviza serrilhado ao longo das bordas, sem borrar através delas.
fn antialias(f: &mut Frame, amount: f32, scale: f32) {
    let (w, h) = (f.w, f.h);
    let y = gauss(&f.luma(), w, h, (0.6 * scale).max(0.8));
    let src = f.clone();
    let n = w * h;
    for c in 0..3 {
        let p = src.plane(c);
        f.d[c * n..(c + 1) * n].par_chunks_mut(w).enumerate().for_each(|(j, row)| {
            for (i, o) in row.iter_mut().enumerate() {
                let g = |x: i64, yy: i64| y[yy.clamp(0, h as i64 - 1) as usize * w + x.clamp(0, w as i64 - 1) as usize];
                let (xi, yi) = (i as i64, j as i64);
                let (gx, gy) = (g(xi + 1, yi) - g(xi - 1, yi), g(xi, yi + 1) - g(xi, yi - 1));
                let m = (gx * gx + gy * gy).sqrt();
                if m < 0.01 {
                    continue;
                }
                let (tx, ty) = (-gy / m * scale, gx / m * scale);
                let (x, yy) = (i as f32, j as f32);
                let a = (sample(p, w, h, x + tx, yy + ty) + sample(p, w, h, x - tx, yy - ty)) * 0.25
                    + (sample(p, w, h, x + tx * 0.5, yy + ty * 0.5) + sample(p, w, h, x - tx * 0.5, yy - ty * 0.5)) * 0.25;
                *o += (a - *o) * amount * (m * 12.0).min(1.0);
            }
        });
    }
}

/// Desfaz o borrão deixado pelo movimento da câmera. `dx`, `dy` em pixels por quadro.
pub fn deblur(f: &mut Frame, dx: f32, dy: f32, amount: f32) {
    // Obturador de 180°: o borrão cobre metade do movimento entre quadros.
    let (bx, by) = (dx * 0.5 * amount, dy * 0.5 * amount);
    let len = (bx * bx + by * by).sqrt().min(40.0);
    if len < 0.8 {
        return;
    }
    let (w, h) = (f.w, f.h);
    let taps = (len.ceil() as usize * 2 + 1).min(41);
    let blur = |p: &[f32]| -> Vec<f32> {
        let mut o = vec![0f32; w * h];
        o.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, v) in row.iter_mut().enumerate() {
                let mut s = 0.0;
                for i in 0..taps {
                    let t = i as f32 / (taps - 1) as f32 - 0.5;
                    s += sample(p, w, h, x as f32 + bx * t, y as f32 + by * t);
                }
                *v = s / taps as f32;
            }
        });
        o
    };
    // Inversão gradual do borrão no brilho, com impulso para convergir em poucas voltas.
    let y0 = f.luma();
    let mut est = y0.clone();
    let mut look = y0.clone();
    for k in 0..10 {
        let b = blur(&look);
        let miss: Vec<f32> = y0.par_iter().zip(&b).map(|(a, b)| a - b).collect();
        let back = blur(&miss);
        let next: Vec<f32> = look.par_iter().zip(&back).map(|(e, c)| (e + c).clamp(0.0, 1.0)).collect();
        let m = k as f32 / (k as f32 + 3.0);
        look = next.par_iter().zip(&est).map(|(n, o)| n + (n - o) * m).collect();
        est = next;
    }
    let delta: Vec<f32> = est.par_iter().zip(&y0).map(|(a, b)| (a - b).clamp(-0.3, 0.3)).collect();
    f.add_luma(&delta);
}

pub fn grain(f: &mut Frame, amount: f32, size: f32, seed: u64) {
    let (w, h) = (f.w, f.h);
    let mut g = vec![0f32; w * h];
    g.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let mut s = (seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (y as u64 + 1).wrapping_mul(0xD1B5_4A32_D192_ED03)) | 1;
        let mut rnd = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 40) as f32 / (1u64 << 24) as f32
        };
        (0..8).for_each(|_| {
            rnd();
        });
        row.iter_mut().for_each(|v| *v = (rnd() + rnd() + rnd() + rnd() - 2.0) * 1.732);
    });
    let sigma = (size - 1.0) * 0.6;
    if sigma > 0.15 {
        g = gauss(&g, w, h, sigma);
        let sd = (g.par_iter().map(|v| v * v).sum::<f32>() / g.len() as f32).sqrt().max(1e-4);
        g.par_iter_mut().for_each(|v| *v /= sd);
    }
    let y = f.luma();
    let k = amount / 100.0 * 0.14;
    // Mais forte nos meios-tons, como em filme.
    g.par_iter_mut().zip(&y).for_each(|(g, y)| {
        let y = y.clamp(0.0, 1.0);
        *g *= k * (0.3 + 2.8 * y * (1.0 - y));
    });
    f.add_luma(&g);
}

/// Curva PQ (SMPTE ST 2084): brilho em nits vira sinal 0..1.
pub fn pq(nits: f32) -> f32 {
    let y = (nits / 10000.0).max(0.0).powf(0.159_301_76);
    ((0.835_937_5 + 18.851_562 * y) / (1.0 + 18.6875 * y)).powf(78.84375)
}

/// De SDR para HDR10: o branco normal vai a 203 nits e só os pontos mais claros sobem até o pico.
pub fn to_hdr(f: &mut Frame, peak: f32, exposure: f32, saturation: f32) {
    let n = f.w * f.h;
    let ev = 2f32.powf(exposure);
    let sat = 1.0 + saturation / 100.0;
    let (r, gb) = f.d.split_at_mut(n);
    let (g, b) = gb.split_at_mut(n);
    r.par_iter_mut().zip(g).zip(b).for_each(|((r, g), b)| {
        let lin = [*r, *g, *b].map(|v| v.clamp(0.0, 1.0).powf(2.4) * ev);
        let y = 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
        let top = lin[0].max(lin[1]).max(lin[2]).min(1.0);
        let t = ((top - 0.5) / 0.5).clamp(0.0, 1.0);
        let boost = 203.0 * (1.0 + (peak / 203.0 - 1.0) * t * t * (3.0 - 2.0 * t) * t);
        let c = lin.map(|v| ((y + (v - y) * sat).max(0.0) * boost).min(peak));
        *r = pq(0.6274 * c[0] + 0.3293 * c[1] + 0.0433 * c[2]);
        *g = pq(0.0691 * c[0] + 0.9195 * c[1] + 0.0114 * c[2]);
        *b = pq(0.0164 * c[0] + 0.0880 * c[1] + 0.8956 * c[2]);
    });
}

/// Aproxima um quadro HDR para uma tela comum, só para a prévia.
pub fn hdr_to_screen(f: &mut Frame) {
    f.d.par_iter_mut().for_each(|v| {
        let e = v.clamp(0.0, 1.0).powf(1.0 / 78.84375);
        let y = ((e - 0.835_937_5).max(0.0) / (18.851_562 - 18.6875 * e)).powf(1.0 / 0.159_301_76) * 10000.0;
        let l = y / 203.0;
        *v = (l * (1.0 + l / 25.0) / (1.0 + l * 0.55)).clamp(0.0, 1.0).powf(1.0 / 2.4);
    });
}

/// O que a análise mediu no vídeo.
#[derive(Clone, Copy, Debug, Default)]
pub struct Health {
    /// Ruído, em níveis de 0 a 255.
    pub noise: f32,
    /// Quanto as divisas de blocos 8×8 aparecem (0 = nada).
    pub blocks: f32,
    /// Detalhe fino em relação ao médio: perto de 1 é nítido.
    pub crisp: f32,
}

pub fn inspect(f: &Frame) -> Health {
    let (w, h) = (f.w, f.h);
    let y = f.luma();
    let (mut edges, mut inside) = ((0.0f64, 0u32), (0.0f64, 0u32));
    let mut lap: Vec<(f32, f32)> = Vec::with_capacity(w * h / 4);
    for j in (1..h - 1).step_by(2) {
        for i in 1..w - 1 {
            let p = |dx: i64, dy: i64| y[((j as i64 + dy) as usize) * w + (i as i64 + dx) as usize];
            let d = (p(1, 0) - p(0, 0)).abs() as f64;
            // Diferença acima da vizinhança, para uma borda real não contar como bloco.
            let around = ((p(0, 0) - p(-1, 0)).abs() as f64 + if i + 2 < w { (p(2, 0) - p(1, 0)).abs() as f64 } else { 0.0 }) / 2.0;
            let e = (d - around).clamp(-0.05, 0.05);
            if i % 8 == 7 {
                edges = (edges.0 + e, edges.1 + 1);
            } else {
                inside = (inside.0 + e, inside.1 + 1);
            }
            if i % 2 == 0 {
                let l = p(-1, -1) - 2.0 * p(0, -1) + p(1, -1) - 2.0 * p(-1, 0) + 4.0 * p(0, 0) - 2.0 * p(1, 0) + p(-1, 1) - 2.0 * p(0, 1) + p(1, 1);
                let g = (p(1, 0) - p(-1, 0)).abs() + (p(0, 1) - p(0, -1)).abs();
                let v = p(0, 0);
                if (0.04..0.96).contains(&v) {
                    lap.push((g, l.abs()));
                }
            }
        }
    }
    // Só a metade mais lisa da imagem entra na medida de ruído.
    let noise = if lap.len() < 100 {
        0.0
    } else {
        lap.sort_by(|a, b| a.0.total_cmp(&b.0));
        let half = &lap[..lap.len() / 2];
        (std::f32::consts::FRAC_PI_2).sqrt() * half.iter().map(|v| v.1).sum::<f32>() / half.len() as f32 / 6.0 * 255.0
    };
    let blocks = ((edges.0 / edges.1.max(1) as f64 - inside.0 / inside.1.max(1) as f64) * 255.0).max(0.0) as f32;
    let (a, b) = (gauss(&y, w, h, 1.0), gauss(&y, w, h, 2.0));
    let energy = |p: &[f32], q: &[f32]| p.iter().zip(q).map(|(u, v)| (u - v).abs()).sum::<f32>() / p.len() as f32 * 255.0;
    let crisp = (energy(&y, &a) - 0.6 * noise).max(0.0) / energy(&a, &b).max(0.05);
    Health { noise, blocks, crisp }
}

/// Transforma a medida em valores para os controles (regra própria, estimada).
pub fn recommend(h: &Health) -> Tune {
    let soft = (1.0 - h.crisp).clamp(0.0, 1.0);
    let noise = ((h.noise - 0.5) * 9.0).clamp(0.0, 85.0);
    let compression = (h.blocks * 45.0).clamp(0.0, 80.0);
    Tune {
        compression,
        detail: (50.0 + 20.0 * soft - 0.15 * noise).clamp(30.0, 75.0),
        sharpen: (6.0 + 28.0 * soft - 0.1 * noise).clamp(0.0, 40.0),
        noise,
        dehalo: 8.0 + 10.0 * (1.0 - soft),
        antialias: if h.crisp > 1.4 { 12.0 } else { 0.0 },
        recover: if h.noise < 2.0 && h.blocks < 0.3 { 15.0 } else { 5.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Frame {
        let mut f = Frame::new(320, 240);
        for i in 0..f.d.len() {
            let p = i % (320 * 240);
            let (x, y) = ((p % 320) as f32, (p / 320) as f32);
            f.d[i] = 0.5 + 0.2 * (x * 0.05).sin() + 0.15 * (y * 0.04).cos();
        }
        f
    }

    #[test]
    fn pq_reference_points() {
        assert!((pq(100.0) - 0.508).abs() < 0.001);
        assert!((pq(1000.0) - 0.752).abs() < 0.001);
        assert!((pq(10000.0) - 1.0).abs() < 0.001);
    }
    #[test]
    fn noise_is_measured_and_raises_the_slider() {
        let clean = scene();
        let mut noisy = clean.clone();
        // Grão conhecido: desvio de 0,14 * 0,5 * ~0,9 em meios-tons.
        grain(&mut noisy, 50.0, 1.0, 7);
        let (a, b) = (inspect(&clean), inspect(&noisy));
        assert!(a.noise < 0.5, "{a:?}");
        assert!(b.noise > 10.0 && b.noise < 25.0, "{b:?}");
        assert!(recommend(&b).noise > recommend(&a).noise + 30.0);
    }
    #[test]
    fn deblur_recovers_a_camera_blur() {
        let sharp = {
            let mut f = Frame::new(200, 120);
            for i in 0..f.d.len() {
                let x = i % 200;
                f.d[i] = if (x / 20) % 2 == 0 { 0.25 } else { 0.75 };
            }
            f
        };
        let mut blurred = sharp.clone();
        for (i, v) in blurred.d.iter_mut().enumerate() {
            let (c, p) = (i / 24000, i % 24000);
            *v = (-4..=4).map(|k| sample(sharp.plane(c), 200, 120, (p % 200) as f32 + k as f32, (p / 200) as f32)).sum::<f32>() / 9.0;
        }
        let err = |a: &Frame| a.d.iter().zip(&sharp.d).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
        let before = err(&blurred);
        deblur(&mut blurred, 16.0, 0.0, 1.0);
        assert!(err(&blurred) < before * 0.7, "{} {before}", err(&blurred));
    }
}
