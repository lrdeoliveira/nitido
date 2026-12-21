//! Créditos e licenças: as partes principais (IAs, ONNX Runtime, FFmpeg, fonte) e todas as
//! bibliotecas de programação que vão dentro do programa (lista gerada por licencas.py).
use crate::theme::*;
use eframe::egui::{self, RichText, ScrollArea, Ui};
use serde::Deserialize;
use std::sync::OnceLock;

/// Uma parte principal do Nítido.
struct Part {
    name: &'static str,
    what: &'static str,
    license: &'static str,
    who: &'static str,
    source: &'static str,
    systems: &'static str,
    texts: &'static [&'static str],
}

const PARTS: &[Part] = &[
    Part {
        name: "Real-ESRGAN",
        what: "Redes de ampliação embutidas: realesr-general-x4v3 e realesr-general-wdn-x4v3 (modelo Realista) e realesr-animevideov3 (modelo Animação), convertidas para ONNX pelo Nítido.",
        license: "BSD 3-Clause",
        who: "Copyright (c) 2021, Xintao Wang",
        source: "https://github.com/xinntao/Real-ESRGAN",
        systems: "Mac, Windows e Linux",
        texts: &[include_str!("../models/LICENCA-ampliacao.txt")],
    },
    Part {
        name: "RIFE 4.22 lite (Practical-RIFE)",
        what: "Rede de movimento embutida, usada na câmera lenta e na troca de quadros por segundo. Arquivo ONNX convertido e publicado por square-zero-labs (huggingface.co/square-zero-labs/rife-onnx), que não declara licença própria; vale a licença do RIFE.",
        license: "MIT",
        who: "Copyright (c) 2021 hzwer",
        source: "https://github.com/hzwer/Practical-RIFE",
        systems: "Mac, Windows e Linux",
        texts: &[include_str!("../models/LICENCA-interpolacao.txt")],
    },
    Part {
        name: "ONNX Runtime",
        what: "Roda as redes neurais. No Mac vai embutido no programa (versão 1.31.0, com Core ML). No Windows fica na pasta \"ia\" (versão 1.24.4 com DirectML). No Linux fica na pasta \"ia\" (versão 1.31.0). Ele inclui partes de terceiros, com os avisos abaixo.",
        license: "MIT",
        who: "Copyright (c) Microsoft Corporation",
        source: "https://github.com/microsoft/onnxruntime",
        systems: "Mac, Windows e Linux",
        texts: &[include_str!("../recursos/licencas/onnxruntime.txt"), include_str!("../recursos/licencas/onnxruntime-terceiros.txt")],
    },
    Part {
        name: "DirectML 1.15.4",
        what: "Usa a placa de vídeo pelo DirectX 12. Redistribuído sem alterações, como a licença permite.",
        license: "Termos de licença de software da Microsoft",
        who: "Microsoft Corporation",
        source: "https://www.nuget.org/packages/Microsoft.AI.DirectML",
        systems: "Só Windows",
        texts: &[include_str!("../recursos/licencas/directml.txt")],
    },
    Part {
        name: "ONNX Runtime WebGPU (complemento) 0.6.0",
        what: "Usa a placa de vídeo pelo Vulkan.",
        license: "MIT",
        who: "Copyright (c) Microsoft Corporation",
        source: "https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime.EP.WebGpu",
        systems: "Só Linux",
        texts: &[include_str!("../recursos/licencas/onnxruntime-webgpu.txt")],
    },
    Part {
        name: "FFmpeg 9.1",
        what: "Lê, toca e grava os vídeos. É um programa separado: no Windows e no Linux vem na pasta \"ferramentas\" (compilação gpl-shared de github.com/BtbN/FFmpeg-Builds; código-fonte em https://ffmpeg.org e receitas da compilação no mesmo endereço do BtbN). No Mac o Nítido usa o FFmpeg que você instalou e não distribui nenhuma cópia.",
        license: "GNU GPL versão 3",
        who: "Os autores do FFmpeg",
        source: "https://ffmpeg.org",
        systems: "Vem junto no Windows e no Linux",
        texts: &[include_str!("../recursos/licencas/ffmpeg-gpl3.txt")],
    },
    Part {
        name: "Inter",
        what: "Fonte das letras da janela.",
        license: "SIL Open Font License 1.1",
        who: "Copyright (c) 2016 The Inter Project Authors",
        source: "https://github.com/rsms/inter",
        systems: "Mac, Windows e Linux",
        texts: &[include_str!("../fonts/LICENCA-Inter.txt")],
    },
];

#[derive(Deserialize)]
struct Libs {
    gerado: String,
    textos: Vec<String>,
    bibliotecas: Vec<Lib>,
}
#[derive(Deserialize)]
struct Lib {
    n: String,
    v: String,
    l: String,
    a: String,
    s: String,
    o: Vec<String>,
    t: Vec<usize>,
    p: bool,
}

fn libs() -> &'static Libs {
    static L: OnceLock<Libs> = OnceLock::new();
    L.get_or_init(|| serde_json::from_str(include_str!("../recursos/terceiros.json")).expect("lista de licenças"))
}

fn license_text(ui: &mut Ui, t: &str) {
    ui.label(RichText::new(t.trim_start_matches('\u{feff}')).size(10.5).color(MUTED).monospace());
}

/// O conteúdo da janela de créditos. `search` filtra as bibliotecas.
pub fn show(ui: &mut Ui, search: &mut String) {
    let l = libs();
    ui.label(muted(format!(
        "Nítido {} é feito com estes trabalhos abertos. Clique em um item para ver a licença completa.",
        env!("CARGO_PKG_VERSION")
    )));
    ScrollArea::vertical().max_height(470.0).auto_shrink([false, true]).show(ui, |ui| {
        ui.add_space(4.0);
        ui.label(heading("Partes principais"));
        for p in PARTS {
            egui::CollapsingHeader::new(RichText::new(format!("{} · {}", p.name, p.license)).size(12.5)).id_salt(("parte", p.name)).show(ui, |ui| {
                ui.label(RichText::new(p.what).size(12.0));
                ui.label(RichText::new(format!("{} · {} · {}", p.who, p.systems, p.source)).size(11.5).color(MUTED));
                for t in p.texts {
                    ui.separator();
                    license_text(ui, t);
                }
            });
        }
        ui.add_space(8.0);
        ui.label(heading("Assistente de IA"));
        ui.label(RichText::new(
            "O Nítido não traz nenhuma dessas IAs: ele só conversa com o programa que você já instalou (Claude Code, Codex, Ollama) \
             ou com a conta de API que você configurou, cada um com os termos de uso do seu dono. Claude e Claude Code são marcas da Anthropic; \
             Codex e OpenAI, da OpenAI; Gemini, do Google; Ollama e OpenRouter, dos seus respectivos donos.",
        ).size(12.0));
        ui.add_space(8.0);
        ui.label(heading(format!("Bibliotecas de programação ({})", l.bibliotecas.len())));
        ui.label(muted(format!(
            "Vão dentro do programa. Lista gerada em {} a partir das dependências de cada sistema. \
             Marcadas com * não trazem o arquivo de licença; vai o texto padrão da licença declarada.",
            l.gerado
        )));
        ui.add(egui::TextEdit::singleline(search).hint_text("Procurar biblioteca ou licença").desired_width(260.0));
        let q = search.trim().to_lowercase();
        let mut shown = 0;
        for b in &l.bibliotecas {
            if !q.is_empty() && !b.n.to_lowercase().contains(&q) && !b.l.to_lowercase().contains(&q) {
                continue;
            }
            shown += 1;
            let title = format!("{} {}{} · {}", b.n, b.v, if b.p { " *" } else { "" }, b.l);
            egui::CollapsingHeader::new(RichText::new(title).size(12.0)).id_salt(("lib", &b.n, &b.v)).show(ui, |ui| {
                let mut info = format!("Entra no: {}", b.o.join(", "));
                if !b.a.is_empty() {
                    info += &format!(" · Autores: {}", b.a);
                }
                if !b.s.is_empty() {
                    info += &format!(" · {}", b.s);
                }
                ui.label(RichText::new(info).size(11.5).color(MUTED));
                for i in &b.t {
                    ui.separator();
                    license_text(ui, &l.textos[*i]);
                }
            });
        }
        if shown == 0 {
            ui.label(muted("Nada encontrado."));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_library_has_a_license_text() {
        let l = super::libs();
        assert!(l.bibliotecas.len() > 100);
        for b in &l.bibliotecas {
            assert!(!b.t.is_empty(), "{} {} sem texto de licença", b.n, b.v);
            assert!(b.t.iter().all(|i| *i < l.textos.len()));
        }
        for n in ["egui", "eframe", "ort", "ureq", "rustls", "ring", "keyring", "epaint_default_fonts"] {
            assert!(l.bibliotecas.iter().any(|b| b.n == n), "{n} faltando na lista");
        }
    }
}
