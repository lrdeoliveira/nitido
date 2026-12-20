//! Redes neurais rodando no próprio computador: ampliação (Real-ESRGAN compacta ou uma IA adicionada) e movimento (RIFE).
use crate::extra::Added;
use crate::img::{Frame, Region, resample};
use crate::settings::Model;
use ort::environment::Environment;
#[cfg(target_os = "macos")]
use ort::ep::{self, coreml::{ComputeUnits, ModelFormat}};
use ort::session::{Session, builder::GraphOptimizationLevel};
use ort::value::{TensorElementType, TensorRef, ValueType};
use rayon::prelude::*;
use std::sync::OnceLock;

static ANIME: &[u8] = include_bytes!("../models/anime.onnx");
static GENERAL: &[u8] = include_bytes!("../models/general.onnx");
static GENERAL_WDN: &[u8] = include_bytes!("../models/general_wdn.onnx");
static BLOCKS: &str = include_str!("../models/general_blocks.json");
static RIFE: &[u8] = include_bytes!("../models/rife.onnx");

/// As redes que vêm com o Nítido sempre ampliam 4 vezes; depois o resultado é levado ao tamanho pedido.
pub const NET_SCALE: usize = 4;
/// Sobra em volta de cada bloco, para não aparecer emenda.
const OVERLAP: usize = 16;
const TILE_W: usize = 1024;
const TILE_H: usize = 640;
/// IAs adicionadas costumam ser bem maiores: blocos menores cabem na memória.
const ADDED_TILE: usize = 512;

fn err<T: std::fmt::Display>(e: T) -> String {
    format!("A IA não conseguiu iniciar: {e}")
}

#[cfg(windows)]
const RUNTIME: &str = "onnxruntime.dll";
#[cfg(all(unix, not(target_os = "macos")))]
const RUNTIME: &str = "libonnxruntime.so.1";

/// Como o complemento da placa de vídeo carregou (Linux).
static GPU_PLUGIN: OnceLock<String> = OnceLock::new();

fn environment() -> Result<&'static Environment, String> {
    static E: OnceLock<Result<Environment, String>> = OnceLock::new();
    E.get_or_init(|| {
        #[cfg(target_os = "macos")]
        let b = ort::init();
        #[cfg(windows)]
        crate::os::library_folder(&crate::os::ai_dir());
        #[cfg(not(target_os = "macos"))]
        let b = ort::init_from(crate::os::ai_dir().join(RUNTIME)).map_err(|e| format!("A IA não foi encontrada na pasta do Nítido. Instale o Nítido de novo. ({e})"))?;
        let env = b.with_telemetry(false).build().map_err(err)?;
        // No Linux a placa de vídeo entra por um complemento (WebGPU sobre Vulkan), quando ele está presente.
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let lib = crate::os::ai_dir().join("libonnxruntime_providers_webgpu.so");
            let status = if !lib.is_file() {
                "complemento WebGPU ausente".to_string()
            } else {
                match env.register_ep_library("webgpu", &lib) {
                    Ok(()) => "complemento WebGPU carregado".into(),
                    Err(e) => format!("complemento WebGPU recusado ({e})"),
                }
            };
            let _ = GPU_PLUGIN.set(status);
        }
        Ok(env)
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Prepara uma rede. `gpu` pede a placa de vídeo; se ela não aceitar, devolve erro e quem chamou usa só o processador.
fn session(bytes: &[u8], dims: &[(&str, usize)], gpu: bool) -> Result<Session, String> {
    let mut b = Session::builder(environment()?).map_err(err)?.with_optimization_level(GraphOptimizationLevel::All).map_err(err)?;
    for (n, v) in dims {
        b = b.with_dimension_override(*n, *v as i64).map_err(err)?;
    }
    if gpu {
        #[cfg(target_os = "macos")]
        {
            let core = ep::CoreML::default()
                .with_model_format(ModelFormat::MLProgram)
                .with_static_input_shapes(true)
                .with_compute_units(ComputeUnits::CPUAndGPU)
                .build()
                .error_on_failure();
            b = b.with_execution_providers([core]).map_err(err)?;
        }
        #[cfg(windows)]
        {
            // DirectML funciona em qualquer placa com DirectX 12 e pede execução em sequência.
            b = b.with_memory_pattern(false).map_err(err)?.with_parallel_execution(false).map_err(err)?;
            b = b.with_execution_providers([ort::ep::DirectML::default().build().error_on_failure()]).map_err(err)?;
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let env = environment()?;
            let cards: Vec<_> = env.devices().filter(|d| d.ep().is_ok_and(|n| n.to_lowercase().contains("webgpu"))).collect();
            if cards.is_empty() {
                return Err("Nenhuma placa de vídeo compatível com Vulkan.".into());
            }
            b = b.with_devices(cards, None).map_err(err)?;
        }
    }
    b.commit_from_memory(bytes).map_err(err)
}

/// Relatório para quem precisa saber o que a IA encontrou neste computador (`--diagnostico`).
pub fn diagnose() -> Vec<String> {
    let mut r = vec![];
    match environment() {
        Ok(env) => {
            r.push("IA: carregada".into());
            if let Some(p) = GPU_PLUGIN.get() {
                r.push(format!("  {p}"));
            }
            for d in env.devices() {
                r.push(format!("  dispositivo: {} ({:?}, {})", d.ep().unwrap_or("?"), d.hardware_device().ty(), d.hardware_device().vendor().unwrap_or("?")));
            }
        }
        Err(e) => {
            r.push(format!("IA: {e}"));
            return r;
        }
    }
    let cpu = Upscaler::new(Model::Animacao, None, 0.0, 128, 96, false);
    let gpu = Upscaler::new(Model::Animacao, None, 0.0, 128, 96, true);
    match (cpu, gpu) {
        (Ok(mut c), Ok(mut g)) => match (c.probe(), g.probe()) {
            (Ok(a), Ok(b)) => {
                let d = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len().max(1) as f32;
                r.push(format!("Placa de vídeo: respondeu; diferença média para o processador {d:.5} ({})", if d < 0.01 { "aprovada" } else { "reprovada" }));
            }
            (_, Err(e)) | (Err(e), _) => r.push(format!("Placa de vídeo: falhou ao rodar ({e})")),
        },
        (Err(e), _) => r.push(format!("Processador: {e}")),
        (_, Err(e)) => r.push(format!("Placa de vídeo: não disponível ({e})")),
    }
    r
}

/// Nome das dimensões de largura e altura da entrada, quando a rede as declara.
fn size_names(s: &Session) -> Option<(String, String)> {
    match s.inputs().first()?.dtype() {
        ValueType::Tensor { dimension_symbols, .. } if dimension_symbols.len() == 4 => {
            let (h, w) = (dimension_symbols[2].clone(), dimension_symbols[3].clone());
            (!w.is_empty() && !h.is_empty() && w != h).then_some((w, h))
        }
        _ => None,
    }
}

/// Imagem de teste: ondas suaves e um quadrado de bordas nítidas.
fn pattern(w: usize, h: usize) -> Vec<f32> {
    let mut v = vec![0f32; 3 * w * h];
    for c in 0..3 {
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32, y as f32);
                let wave = 0.5 + 0.3 * ((fx * 0.21 + c as f32).sin() * (fy * 0.17).cos());
                let square = (w / 3..2 * w / 3).contains(&x) && (h / 3..2 * h / 3).contains(&y);
                v[(c * h + y) * w + x] = if square { 0.9 - 0.2 * c as f32 } else { wave };
            }
        }
    }
    v
}

/// O que se descobre ao testar uma IA de imagem.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Quantas vezes ela amplia (1 = só limpa).
    pub scale: usize,
    /// Faixa dos valores: 1 (0 a 1) ou 255 (0 a 255).
    pub range: f32,
    /// Largura e altura precisam ser múltiplos deste número.
    pub multiple: usize,
}

/// Testa um arquivo ONNX com imagens pequenas para saber se ele é uma IA de imagem e como usá-la.
pub fn inspect(bytes: &[u8]) -> Result<Shape, String> {
    // As tentativas que a IA recusa são esperadas: não precisam aparecer como erro no terminal.
    let mut s = Session::builder(environment()?)
        .map_err(err)?
        .with_log_level(ort::logging::LogLevel::Fatal)
        .map_err(err)?
        .commit_from_memory(bytes)
        .map_err(|e| format!("Este arquivo não abriu como IA ({e})."))?;
    if s.inputs().len() != 1 {
        return Err("Esta IA pede mais de uma entrada. O Nítido usa IAs que recebem uma imagem só.".into());
    }
    let ValueType::Tensor { ty, shape, .. } = s.inputs()[0].dtype().clone() else {
        return Err("A entrada desta IA não é uma imagem.".into());
    };
    match ty {
        TensorElementType::Float32 => {}
        TensorElementType::Float16 => return Err("Esta IA usa meia precisão (fp16). Use a versão de precisão normal (fp32) do mesmo arquivo.".into()),
        other => return Err(format!("Esta IA usa números do tipo {other:?}; o Nítido aceita só fp32.")),
    }
    if shape.len() != 4 || !(shape[1] == 3 || shape[1] < 0) {
        return Err("A entrada desta IA não é uma imagem colorida (precisa ser 1 × 3 × altura × largura).".into());
    }
    if shape[2] > 0 && shape[3] > 0 {
        return Err(format!("Esta IA só aceita imagens de {} × {} pontos. O Nítido precisa de uma que aceite qualquer tamanho.", shape[3], shape[2]));
    }
    let mut tried = vec![];
    let mut last = String::new();
    for m in [1usize, 2, 4, 8, 16, 32, 64] {
        let (w, h) = ((61usize).div_ceil(m) * m, (45usize).div_ceil(m) * m);
        if tried.contains(&(w, h)) {
            continue;
        }
        tried.push((w, h));
        let input = pattern(w, h);
        let mut best: Option<(f32, Shape)> = None;
        for range in [1.0f32, 255.0] {
            let scaled: Vec<f32> = input.iter().map(|v| v * range).collect();
            let t = TensorRef::from_array_view(([1usize, 3, h, w], &scaled[..])).map_err(err)?;
            let out = match s.run(ort::inputs![t]) {
                Ok(o) => o,
                Err(e) => {
                    last = e.to_string();
                    break;
                }
            };
            let Ok((dims, data)) = out[0].try_extract_tensor::<f32>() else {
                return Err("A saída desta IA não é uma imagem em fp32.".into());
            };
            let d: Vec<usize> = dims.iter().map(|v| *v as usize).collect();
            if d.len() != 4 || d[1] != 3 || d[3] % w != 0 || d[2] % h != 0 || d[3] / w != d[2] / h {
                return Err("A saída desta IA não é uma imagem colorida ampliada por igual nos dois sentidos.".into());
            }
            let k = d[3] / w;
            if !(1..=8).contains(&k) {
                return Err(format!("Esta IA amplia {k} vezes; o Nítido aceita de 1 a 8."));
            }
            // Reduz a saída ao tamanho da entrada e mede a diferença.
            let mut e = 0f32;
            for c in 0..3 {
                for y in 0..h {
                    for x in 0..w {
                        let mut acc = 0f32;
                        for dy in 0..k {
                            for dx in 0..k {
                                acc += data[(c * h * k + y * k + dy) * w * k + x * k + dx];
                            }
                        }
                        e += (acc / (k * k) as f32 / range - input[(c * h + y) * w + x]).abs();
                    }
                }
            }
            e /= input.len() as f32;
            // 0 a 1 é o comum: 0 a 255 só vence se for claramente melhor (redes lineares dão o mesmo nos dois).
            if best.is_none_or(|(b, _)| e < b * 0.5) {
                best = Some((e, Shape { scale: k, range, multiple: m }));
            }
        }
        if let Some((e, shape)) = best {
            if e < 0.12 {
                return Ok(shape);
            }
            return Err("Esta IA não devolve a mesma imagem melhorada. Ela não parece ser de ampliação ou limpeza.".into());
        }
    }
    Err(format!("Esta IA não aceitou as imagens de teste ({last})."))
}

/// Mistura os pesos das duas versões da rede realista: 0 preserva a textura, 1 limpa todo o ruído.
fn general_mix(clean: f32) -> Vec<u8> {
    let blocks: Vec<[usize; 2]> = serde_json::from_str(BLOCKS).expect("tabela de blocos");
    let mut out = GENERAL.to_vec();
    for [at, len] in blocks {
        let r = at..at + len;
        for (o, (a, b)) in out[r.clone()].chunks_exact_mut(4).zip(GENERAL[r.clone()].chunks_exact(4).zip(GENERAL_WDN[r].chunks_exact(4))) {
            let v = |s: &[u8]| f32::from_le_bytes(s.try_into().unwrap());
            o.copy_from_slice(&(v(a) * clean + v(b) * (1.0 - clean)).to_le_bytes());
        }
    }
    out
}

/// Início de cada bloco num eixo, e o tamanho comum dos blocos.
/// `multiple`: o tamanho do bloco é arredondado para cima; o que passa da imagem repete a borda.
fn split(n: usize, max: usize, multiple: usize) -> (Vec<usize>, usize) {
    let up = |v: usize| v.div_ceil(multiple) * multiple;
    if n <= max {
        return (vec![0], up(n));
    }
    let count = (n - 2 * OVERLAP).div_ceil(max - 2 * OVERLAP);
    let size = up((n + (count - 1) * 2 * OVERLAP).div_ceil(count));
    ((0..count).map(|i| (i * (size - 2 * OVERLAP)).min(n.saturating_sub(size))).collect(), size)
}

/// Faixa de destino que pertence a cada bloco: a divisa fica no meio da sobra.
fn owned(starts: &[usize], size: usize, n: usize, out: usize) -> Vec<(usize, usize)> {
    let cut = |i: usize| -> usize {
        if i == 0 {
            return 0;
        }
        if i == starts.len() {
            return out;
        }
        let middle = (starts[i - 1] + size + starts[i]) as f64 / 2.0;
        (middle * out as f64 / n as f64).round() as usize
    };
    (0..starts.len()).map(|i| (cut(i), cut(i + 1))).collect()
}

pub struct Upscaler {
    session: Session,
    xs: Vec<usize>,
    ys: Vec<usize>,
    tile: (usize, usize),
    shape: Shape,
    key: Key,
}

type Key = (Model, String, i32, usize, usize, bool);

impl Upscaler {
    /// `noise` (0..100) só muda a rede realista.
    fn key(model: Model, added: Option<&Added>, noise: f32, w: usize, h: usize, gpu: bool) -> Key {
        let mix = if model == Model::Realista { (noise / 5.0).round() as i32 } else { 0 };
        (model, added.map_or(String::new(), |a| a.id.clone()), mix, w, h, gpu)
    }
    pub fn matches(&self, model: Model, added: Option<&Added>, noise: f32, w: usize, h: usize, gpu: bool) -> bool {
        self.key == Self::key(model, added, noise, w, h, gpu)
    }
    pub fn new(model: Model, added: Option<&Added>, noise: f32, w: usize, h: usize, gpu: bool) -> Result<Self, String> {
        let key = Self::key(model, added, noise, w, h, gpu);
        let (bytes, shape, max) = match (model, added) {
            (Model::Animacao, _) => (ANIME.to_vec(), Shape { scale: NET_SCALE, range: 1.0, multiple: 1 }, (TILE_W, TILE_H)),
            (Model::Adicionada, Some(a)) => (crate::extra::bytes(a)?, a.shape(), (ADDED_TILE, ADDED_TILE)),
            (Model::Adicionada, None) => return Err("A IA escolhida não está mais instalada. Escolha outra.".into()),
            _ => (general_mix((key.2 as f32 * 0.05).clamp(0.0, 1.0)), Shape { scale: NET_SCALE, range: 1.0, multiple: 1 }, (TILE_W, TILE_H)),
        };
        let (xs, tw) = split(w, max.0, shape.multiple);
        let (ys, th) = split(h, max.1, shape.multiple);
        let session = if model == Model::Adicionada {
            // Fixar o tamanho ajuda a placa de vídeo; só dá quando a rede dá nome às dimensões.
            let probe = Session::builder(environment()?).map_err(err)?.commit_from_memory(&bytes).map_err(err)?;
            let names = size_names(&probe);
            drop(probe);
            let dims: Vec<(&str, usize)> = names.as_ref().map_or(vec![], |(nw, nh)| vec![(nw.as_str(), tw), (nh.as_str(), th)]);
            session(&bytes, &dims, gpu)?
        } else {
            session(&bytes, &[("w", tw), ("h", th)], gpu)?
        };
        Ok(Upscaler { session, xs, ys, tile: (tw, th), shape, key })
    }
    fn infer(&mut self, input: &[f32]) -> Result<Vec<f32>, String> {
        let (tw, th) = self.tile;
        let t = TensorRef::from_array_view(([1usize, 3, th, tw], input)).map_err(err)?;
        let res = self.session.run(ort::inputs![t]).map_err(err)?;
        let (_, data) = res[0].try_extract_tensor::<f32>().map_err(err)?;
        let need = 3 * tw * th * self.shape.scale * self.shape.scale;
        if data.len() != need {
            return Err("A IA devolveu uma imagem de tamanho inesperado.".into());
        }
        Ok(if self.shape.range == 1.0 { data.to_vec() } else { data.par_iter().map(|v| v / self.shape.range).collect() })
    }
    /// Um bloco de teste, para conferir a placa de vídeo contra o processador.
    pub fn probe(&mut self) -> Result<Vec<f32>, String> {
        let (tw, th) = self.tile;
        let input: Vec<f32> = pattern(tw, th).into_iter().map(|v| v * self.shape.range).collect();
        self.infer(&input)
    }
    pub fn run(&mut self, src: &Frame, ow: usize, oh: usize) -> Result<Frame, String> {
        let (tw, th) = self.tile;
        let mut out = Frame::new(ow, oh);
        let (ox, oy) = (owned(&self.xs, tw, src.w, ow), owned(&self.ys, th, src.h, oh));
        let k = self.shape.scale as f64;
        let ratio = (src.w as f64 * k / ow as f64, src.h as f64 * k / oh as f64);
        let mut tile = vec![0f32; 3 * tw * th];
        let range = self.shape.range;
        for (iy, y0) in self.ys.clone().into_iter().enumerate() {
            for (ix, x0) in self.xs.clone().into_iter().enumerate() {
                let data = if (tw, th) == (src.w, src.h) && range == 1.0 {
                    self.infer(&src.d)?
                } else {
                    tile.par_chunks_mut(tw).enumerate().for_each(|(i, row)| {
                        // Fora da imagem, repete a última linha e a última coluna.
                        let (c, y) = (i / th, (y0 + i % th).min(src.h - 1));
                        let at = c * src.w * src.h + y * src.w + x0;
                        let n = src.w.saturating_sub(x0).min(tw);
                        row[..n].copy_from_slice(&src.d[at..at + n]);
                        let last = row[n - 1];
                        row[n..].fill(last);
                        if range != 1.0 {
                            row.iter_mut().for_each(|v| *v *= range);
                        }
                    });
                    self.infer(&tile)?
                };
                let region = Region { x0: ox[ix].0, x1: ox[ix].1, y0: oy[iy].0, y1: oy[iy].1 };
                let s = self.shape.scale;
                resample(&data, tw * s, th * s, (x0 as f64 * k, y0 as f64 * k), ratio, &mut out, region);
            }
        }
        Ok(out)
    }
}

/// Cria quadros intermediários seguindo o movimento entre dois quadros.
pub struct Flow {
    session: Session,
    w: usize,
    h: usize,
    pw: usize,
    ph: usize,
    grid: Vec<f32>,
}

impl Flow {
    pub fn new(w: usize, h: usize) -> Result<Self, String> {
        let (pw, ph) = (w.div_ceil(32) * 32, h.div_ceil(32) * 32);
        let session = session(RIFE, &[("width", pw), ("height", ph)], false)?;
        let mut grid = vec![0f32; 2 * pw * ph];
        for y in 0..ph {
            for x in 0..pw {
                grid[y * pw + x] = -1.0 + 2.0 * x as f32 / (pw as f32 - 1.0);
                grid[pw * ph + y * pw + x] = -1.0 + 2.0 * y as f32 / (ph as f32 - 1.0);
            }
        }
        Ok(Flow { session, w, h, pw, ph, grid })
    }
    fn pad(&self, f: &Frame) -> Vec<f32> {
        let mut p = vec![0f32; 3 * self.pw * self.ph];
        p.par_chunks_mut(self.pw).enumerate().for_each(|(i, row)| {
            let (c, y) = (i / self.ph, (i % self.ph).min(self.h - 1));
            let at = c * self.w * self.h + y * self.w;
            row[..self.w].copy_from_slice(&f.d[at..at + self.w]);
            let last = row[self.w - 1];
            row[self.w..].fill(last);
        });
        p
    }
    pub fn between(&mut self, a: &Frame, b: &Frame, t: f32) -> Result<Frame, String> {
        let (pa, pb) = (self.pad(a), self.pad(b));
        let shape = [1usize, 3, self.ph, self.pw];
        let (ts, div) = ([t], [(self.pw as f32 - 1.0) / 2.0, (self.ph as f32 - 1.0) / 2.0]);
        let res = self
            .session
            .run(ort::inputs![
                "img0" => TensorRef::from_array_view((shape, &pa[..])).map_err(err)?,
                "img1" => TensorRef::from_array_view((shape, &pb[..])).map_err(err)?,
                "timestep" => TensorRef::from_array_view(([1usize, 1, 1, 1], &ts[..])).map_err(err)?,
                "tenFlow_div" => TensorRef::from_array_view(([2usize], &div[..])).map_err(err)?,
                "backwarp_tenGrid" => TensorRef::from_array_view(([1usize, 2, self.ph, self.pw], &self.grid[..])).map_err(err)?,
            ])
            .map_err(err)?;
        let (_, data) = res[0].try_extract_tensor::<f32>().map_err(err)?;
        let mut out = Frame::new(self.w, self.h);
        out.d.par_chunks_mut(self.w).enumerate().for_each(|(i, row)| {
            let at = ((i / self.h) * self.ph + i % self.h) * self.pw;
            row.copy_from_slice(&data[at..at + self.w]);
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(w: usize, h: usize, shift: f32) -> Frame {
        let mut f = Frame::new(w, h);
        for c in 0..3 {
            for y in 0..h {
                for x in 0..w {
                    let (fx, fy) = (x as f32 - shift, y as f32);
                    f.d[(c * h + y) * w + x] = 0.5 + 0.22 * ((fx * 0.05 + c as f32).sin() + (fy * 0.07 + fx * 0.02).cos());
                }
            }
        }
        f
    }
    fn mean_err(a: &Frame, b: &Frame) -> f32 {
        a.d.iter().zip(&b.d).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.d.len() as f32
    }

    #[test]
    fn upscale_keeps_the_picture_and_tiles_have_no_seams() {
        let f = scene(1200, 700, 0.0);
        let mut u = Upscaler::new(Model::Animacao, None, 0.0, f.w, f.h, false).unwrap();
        assert!(u.xs.len() * u.ys.len() > 1);
        let o = u.run(&f, 1800, 1050).unwrap();
        let small = scene(400, 300, 0.0);
        let one = Upscaler::new(Model::Animacao, None, 0.0, 400, 300, false).unwrap().run(&small, 800, 600).unwrap();
        let e = (mean_err(&one, &small.resized(800, 600)), mean_err(&o, &f.resized(1800, 1050)));
        assert!(e.1 < 0.03 && (e.0 - e.1).abs() < 0.002, "{e:?}");
        for x in 1..o.w - 1 {
            let i = 500 * o.w + x;
            assert!((o.d[i] - (o.d[i - 1] + o.d[i + 1]) / 2.0).abs() < 0.02, "emenda em {x}");
        }
    }
    #[test]
    fn flow_follows_motion() {
        let (a, b, m) = (scene(320, 200, 0.0), scene(320, 200, 12.0), scene(320, 200, 6.0));
        let o = Flow::new(320, 200).unwrap().between(&a, &b, 0.5).unwrap();
        let mut blend = a.clone();
        blend.d.iter_mut().zip(&b.d).for_each(|(x, y)| *x = (*x + y) / 2.0);
        let (e, eb) = (mean_err(&o, &m), mean_err(&blend, &m));
        assert!(e < eb, "fluxo {e} mistura {eb}");
    }
}
