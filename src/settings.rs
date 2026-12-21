//! Tudo que a pessoa pode ajustar, os presets e o cálculo do tamanho de saída.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

macro_rules! options {
    ($name:ident { $($v:ident = $label:expr),+ $(,)? }) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
        pub enum $name { $($v),+ }
        #[allow(dead_code)]
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn label(self) -> &'static str { match self { $($name::$v => $label),+ } }
        }
    };
}

options!(Scan { Progressivo = "Progressivo", Entrelacado = "Entrelaçado", Telecine = "Telecinado (filme em TV)" });
/// Modelo de melhoria. Preferências antigas com "Adicionada" (recurso retirado na 1.3) voltam para Realista.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Model {
    #[serde(alias = "Adicionada")]
    Realista,
    Animacao,
    Rapido,
}
impl Model {
    pub fn label(self) -> &'static str {
        match self {
            Model::Realista => "Realista (IA)",
            Model::Animacao => "Animação (IA)",
            Model::Rapido => "Rápido (sem IA)",
        }
    }
}
options!(Tuning { Auto = "Auto", Relativo = "Relativo", Manual = "Manual" });
options!(StabMode { AutoCorte = "Corte automático", QuadroInteiro = "Quadro inteiro" });
options!(Interp { Fluxo = "Fluxo (IA)", Mistura = "Mistura", Repetir = "Repetir quadros" });
options!(Size {
    Original = "Original", X2 = "2× ampliar", X4 = "4× ampliar", Hd = "HD 1280 × 720", Fhd = "Full HD 1920 × 1080",
    Qhd = "QHD 2560 × 1440", Uhd = "4K 3840 × 2160", Dci = "4K cinema 4096 × 2160", K8 = "8K 7680 × 4320", Livre = "Personalizado",
});
options!(Fit { Manter = "Manter proporção", Barras = "Barras pretas", Preencher = "Preencher cortando", Esticar = "Esticar" });
options!(Codec {
    H264 = "H.264", H265 = "H.265 (HEVC)", H264Sw = "H.264 qualidade máxima", H265Sw = "H.265 qualidade máxima",
    ProRes = "ProRes", Av1 = "AV1", Vp9 = "VP9", DnxHr = "DNxHR", Ffv1 = "FFV1 (sem perdas)",
    Png = "Sequência PNG", Tiff = "Sequência TIFF", Jpeg = "Sequência JPEG", Exr = "Sequência EXR",
});
options!(Container { Mp4 = "MP4", Mov = "MOV", Mkv = "MKV" });
options!(Audio { Copiar = "Copiar original", Aac = "Converter para AAC", Pcm = "Converter para PCM", Nenhum = "Sem áudio" });

impl Codec {
    pub fn is_sequence(self) -> bool {
        matches!(self, Codec::Png | Codec::Tiff | Codec::Jpeg | Codec::Exr)
    }
    pub fn containers(self) -> &'static [Container] {
        use Container::*;
        match self {
            Codec::ProRes | Codec::DnxHr => &[Mov, Mkv],
            Codec::Ffv1 => &[Mkv],
            Codec::Vp9 | Codec::Av1 => &[Mp4, Mkv],
            _ => &[Mp4, Mov, Mkv],
        }
    }
    pub fn profiles(self) -> &'static [&'static str] {
        match self {
            Codec::ProRes => &["422 Proxy", "422 LT", "422", "422 HQ", "4444", "4444 XQ"],
            Codec::DnxHr => &["LB", "SQ", "HQ", "HQX (10 bits)", "444 (10 bits)"],
            Codec::H265 | Codec::H265Sw => &["Main (8 bits)", "Main10 (10 bits)"],
            _ => &[],
        }
    }
    /// Perfil mais comum para quem acabou de escolher o formato.
    pub fn usual_profile(self) -> usize {
        match self {
            Codec::ProRes => 3,
            Codec::DnxHr => 2,
            _ => 0,
        }
    }
    pub fn has_quality(self) -> bool {
        matches!(self, Codec::H264 | Codec::H265 | Codec::H264Sw | Codec::H265Sw | Codec::Av1 | Codec::Vp9)
    }
    pub fn ten_bit(self) -> bool {
        matches!(self, Codec::H265 | Codec::H265Sw | Codec::ProRes | Codec::Av1)
    }
}

/// Os sete controles de melhoria, de 0 a 100 (ou -100 a 100 no modo relativo).
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Tune {
    pub compression: f32,
    pub detail: f32,
    pub sharpen: f32,
    pub noise: f32,
    pub dehalo: f32,
    pub antialias: f32,
    pub recover: f32,
}
impl Default for Tune {
    fn default() -> Self {
        Tune { compression: 20.0, detail: 50.0, sharpen: 15.0, noise: 30.0, dehalo: 10.0, antialias: 0.0, recover: 10.0 }
    }
}
impl Tune {
    pub const ZERO: Tune = Tune { compression: 0.0, detail: 0.0, sharpen: 0.0, noise: 0.0, dehalo: 0.0, antialias: 0.0, recover: 0.0 };
    pub fn plus(&self, o: &Tune) -> Tune {
        let a = |x: f32, y: f32| (x + y).clamp(0.0, 100.0);
        Tune {
            compression: a(self.compression, o.compression),
            detail: a(self.detail, o.detail),
            sharpen: a(self.sharpen, o.sharpen),
            noise: a(self.noise, o.noise),
            dehalo: a(self.dehalo, o.dehalo),
            antialias: a(self.antialias, o.antialias),
            recover: a(self.recover, o.recover),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub scan: Scan,
    pub double_rate: bool,
    /// Corte em fração do quadro: esquerda, topo, direita, base.
    pub crop: [f32; 4],

    pub stab: bool,
    pub stab_mode: StabMode,
    pub stab_strength: f32,
    pub stab_rolling: bool,
    pub stab_passes: u32,

    pub deblur: bool,
    pub deblur_amount: f32,

    pub interp: bool,
    pub interp_model: Interp,
    pub slow: f32,
    /// 0 = manter a taxa original.
    pub fps: f64,
    pub dedupe: bool,
    pub dedupe_sens: f32,

    pub enhance: bool,
    pub model: Model,
    pub tuning: Tuning,
    pub manual: Tune,
    pub relative: Tune,
    pub second: bool,
    pub second_model: Model,
    pub second_strength: f32,

    pub grain: bool,
    pub grain_amount: f32,
    pub grain_size: f32,

    pub hdr: bool,
    pub hdr_peak: f32,
    pub hdr_exposure: f32,
    pub hdr_saturation: f32,

    pub size: Size,
    pub custom: [u32; 2],
    pub fit: Fit,

    pub codec: Codec,
    pub container: Container,
    pub profile: usize,
    pub use_bitrate: bool,
    pub quality: f32,
    pub bitrate: f32,
    pub audio: Audio,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            scan: Scan::Progressivo,
            double_rate: true,
            crop: [0.0; 4],
            stab: false,
            stab_mode: StabMode::AutoCorte,
            stab_strength: 50.0,
            stab_rolling: false,
            stab_passes: 1,
            deblur: false,
            deblur_amount: 50.0,
            interp: false,
            interp_model: Interp::Fluxo,
            slow: 1.0,
            fps: 0.0,
            dedupe: false,
            dedupe_sens: 10.0,
            enhance: true,
            model: Model::Realista,
            tuning: Tuning::Auto,
            manual: Tune::default(),
            relative: Tune::ZERO,
            second: false,
            second_model: Model::Realista,
            second_strength: 50.0,
            grain: false,
            grain_amount: 20.0,
            grain_size: 1.5,
            hdr: false,
            hdr_peak: 1000.0,
            hdr_exposure: 0.0,
            hdr_saturation: 10.0,
            size: Size::X2,
            custom: [1920, 1080],
            fit: Fit::Manter,
            codec: Codec::H265,
            container: Container::Mp4,
            profile: 0,
            use_bitrate: false,
            quality: 70.0,
            bitrate: 40.0,
            audio: Audio::Copiar,
        }
    }
}

fn even(v: f64) -> usize {
    ((v / 2.0).round() as usize * 2).max(2)
}

/// Como o quadro processado entra na tela final.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Tamanho para o qual o quadro inteiro é ampliado.
    pub scaled: (usize, usize),
    /// Tamanho do vídeo final (pode cortar ou ganhar barras).
    pub canvas: (usize, usize),
}

impl Settings {
    pub fn tune(&self, auto: &Tune) -> Tune {
        match self.tuning {
            Tuning::Auto => *auto,
            Tuning::Relativo => auto.plus(&self.relative),
            Tuning::Manual => self.manual,
        }
    }
    pub fn layout(&self, w: usize, h: usize) -> Layout {
        let (wf, hf) = (w as f64, h as f64);
        let target = match self.size {
            Size::Original => return Layout { scaled: (even(wf), even(hf)), canvas: (even(wf), even(hf)) },
            Size::X2 => return Layout { scaled: (even(wf * 2.0), even(hf * 2.0)), canvas: (even(wf * 2.0), even(hf * 2.0)) },
            Size::X4 => return Layout { scaled: (even(wf * 4.0), even(hf * 4.0)), canvas: (even(wf * 4.0), even(hf * 4.0)) },
            Size::Hd => (1280.0, 720.0),
            Size::Fhd => (1920.0, 1080.0),
            Size::Qhd => (2560.0, 1440.0),
            Size::Uhd => (3840.0, 2160.0),
            Size::Dci => (4096.0, 2160.0),
            Size::K8 => (7680.0, 4320.0),
            Size::Livre => (self.custom[0].clamp(16, 8192) as f64, self.custom[1].clamp(16, 8192) as f64),
        };
        // Vídeo em pé usa a mesma resolução virada, menos no tamanho personalizado.
        let (tw, th) = if h > w && self.size != Size::Livre { (target.1, target.0) } else { target };
        let contain = (tw / wf).min(th / hf);
        let cover = (tw / wf).max(th / hf);
        match self.fit {
            Fit::Manter => {
                let s = (even(wf * contain), even(hf * contain));
                Layout { scaled: s, canvas: s }
            }
            Fit::Barras => Layout { scaled: (even(wf * contain), even(hf * contain)), canvas: (even(tw), even(th)) },
            Fit::Preencher => Layout { scaled: (even(wf * cover), even(hf * cover)), canvas: (even(tw), even(th)) },
            Fit::Esticar => Layout { scaled: (even(tw), even(th)), canvas: (even(tw), even(th)) },
        }
    }
    pub fn fix(&mut self) {
        if !self.codec.containers().contains(&self.container) {
            self.container = self.codec.containers()[0];
        }
        let n = self.codec.profiles().len();
        if n == 0 {
            self.profile = 0;
        } else if self.profile >= n {
            self.profile = n - 1;
        }
        if self.hdr && !self.codec.ten_bit() {
            self.codec = Codec::H265;
        }
        if self.hdr && matches!(self.codec, Codec::H265 | Codec::H265Sw) {
            self.profile = 1;
        }
    }
    /// Copia os ajustes de imagem de um preset, preservando entrada e exportação já escolhidas.
    pub fn apply(&mut self, p: &Settings) {
        let mut n = p.clone();
        n.crop = self.crop;
        n.codec = self.codec;
        n.container = self.container;
        n.profile = self.profile;
        n.use_bitrate = self.use_bitrate;
        n.quality = self.quality;
        n.bitrate = self.bitrate;
        n.audio = self.audio;
        n.fix();
        *self = n;
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub settings: Settings,
}

/// Os nove presets que o programa original instala (nomes traduzidos; os valores são nossos).
pub fn built_in() -> Vec<Preset> {
    let off = Settings { enhance: false, size: Size::Original, ..Settings::default() };
    let up = |size| Settings { size, ..Settings::default() };
    [
        ("Ampliar para Full HD", up(Size::Fhd)),
        ("Ampliar para 4K", up(Size::Uhd)),
        ("Ampliar para 4K e converter para 60 fps", Settings { interp: true, fps: 60.0, ..up(Size::Uhd) }),
        ("Desentrelaçar e ampliar para Full HD", Settings { scan: Scan::Entrelacado, ..up(Size::Fhd) }),
        ("Remover ruído", Settings {
            size: Size::Original,
            tuning: Tuning::Relativo,
            relative: Tune { noise: 35.0, compression: 10.0, ..Tune::ZERO },
            ..Settings::default()
        }),
        ("Câmera lenta 4×", Settings { interp: true, slow: 4.0, ..off.clone() }),
        ("Super câmera lenta 8×", Settings { interp: true, slow: 8.0, ..off.clone() }),
        ("Converter para 60 fps", Settings { interp: true, fps: 60.0, ..off.clone() }),
        ("Estabilizar com corte automático", Settings { stab: true, ..off }),
    ]
    .into_iter()
    .map(|(n, settings)| Preset { name: n.into(), settings })
    .collect()
}

/// Preferências gerais e presets da pessoa, salvos entre sessões.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub out_dir: Option<PathBuf>,
    pub suffix: String,
    pub use_gpu: bool,
    pub preview_secs: f32,
    pub auto_still: bool,
    pub sound: bool,
    pub open_when_done: bool,
    pub user: Vec<Preset>,
    pub last: Settings,
    /// Provedor de IA do assistente de ajuste (as chaves ficam no cofre do sistema, nunca aqui).
    pub assistant: crate::assistente::Config,
}
impl Default for Prefs {
    fn default() -> Self {
        Prefs { out_dir: None, suffix: "_nitido".into(), use_gpu: true, preview_secs: 3.0, auto_still: true, sound: true, open_when_done: false, user: vec![], last: Settings::default(), assistant: Default::default() }
    }
}
impl Prefs {
    fn file() -> PathBuf {
        crate::os::data_dir().join("preferencias.json")
    }
    pub fn load() -> Self {
        std::fs::read(Self::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let f = Self::file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(f, b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes() {
        let s = |size, fit| Settings { size, fit, ..Settings::default() };
        assert_eq!(s(Size::Fhd, Fit::Manter).layout(640, 480).canvas, (1440, 1080));
        assert_eq!(s(Size::Fhd, Fit::Barras).layout(640, 480), Layout { scaled: (1440, 1080), canvas: (1920, 1080) });
        assert_eq!(s(Size::Fhd, Fit::Preencher).layout(640, 480), Layout { scaled: (1920, 1440), canvas: (1920, 1080) });
        assert_eq!(s(Size::Uhd, Fit::Manter).layout(1080, 1920).canvas, (2160, 3840));
        assert_eq!(s(Size::X2, Fit::Manter).layout(853, 480).canvas, (1706, 960));
    }
    #[test]
    fn old_preferences_with_added_ai_still_open() {
        let s: Settings = serde_json::from_str(r#"{"model":"Adicionada","added":"ia-123","second_model":"Animacao","second_added":""}"#).unwrap();
        assert_eq!((s.model, s.second_model), (Model::Realista, Model::Animacao));
    }
    #[test]
    fn presets_are_valid() {
        for p in built_in() {
            let mut s = Settings::default();
            s.apply(&p.settings);
            let again = { let mut t = s.clone(); t.fix(); t };
            assert!(s == again, "{}", p.name);
        }
        assert_eq!(built_in().len(), 9);
    }
}
