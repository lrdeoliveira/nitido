//! IAs de imagem que a pessoa adiciona (arquivos ONNX). Ficam copiadas na pasta de dados do Nítido.
use crate::ai::{Shape, inspect};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Added {
    pub id: String,
    pub name: String,
    pub scale: usize,
    pub range: f32,
    pub multiple: usize,
    pub megabytes: f32,
}

impl Added {
    pub fn shape(&self) -> Shape {
        Shape { scale: self.scale, range: self.range, multiple: self.multiple }
    }
    /// Texto curto para a lista: nome e quanto amplia (1× só limpa).
    pub fn label(&self) -> String {
        format!("{} ({}×)", self.name, self.scale)
    }
}

static LIST: Mutex<Option<Vec<Added>>> = Mutex::new(None);

fn folder() -> PathBuf {
    crate::os::data_dir().join("ias")
}
fn index() -> PathBuf {
    folder().join("lista.json")
}
fn file(id: &str) -> PathBuf {
    folder().join(format!("{id}.onnx"))
}

/// As IAs adicionadas, na ordem em que entraram.
pub fn list() -> Vec<Added> {
    let mut g = LIST.lock().unwrap();
    g.get_or_insert_with(|| std::fs::read(index()).ok().and_then(|b| serde_json::from_slice::<Vec<Added>>(&b).ok()).unwrap_or_default().into_iter().filter(|a| file(&a.id).is_file()).collect())
        .clone()
}

pub fn find(id: &str) -> Option<Added> {
    list().into_iter().find(|a| a.id == id)
}

fn save(all: &[Added]) -> Result<(), String> {
    std::fs::create_dir_all(folder()).map_err(|e| format!("Não consegui criar a pasta das IAs: {e}"))?;
    let b = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
    std::fs::write(index(), b).map_err(|e| format!("Não consegui salvar a lista de IAs: {e}"))?;
    *LIST.lock().unwrap() = Some(all.to_vec());
    Ok(())
}

pub fn bytes(a: &Added) -> Result<Vec<u8>, String> {
    std::fs::read(file(&a.id)).map_err(|_| format!("O arquivo da IA \"{}\" sumiu. Adicione de novo.", a.name))
}

/// Nome legível a partir do nome do arquivo: "4x_Ultra-Sharp_v2.onnx" vira "4x Ultra Sharp v2".
fn pretty(p: &Path) -> String {
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let words: Vec<&str> = stem.split(['_', '-', ' ', '.']).filter(|w| !w.is_empty()).collect();
    let name = words.join(" ");
    if name.is_empty() { "IA sem nome".into() } else { name.chars().take(40).collect() }
}

/// Testa o arquivo, copia para a pasta do Nítido e coloca na lista.
pub fn add(path: &Path) -> Result<Added, String> {
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("onnx")) {
        return Err("O Nítido aceita IAs no formato ONNX (arquivo .onnx). Arquivos .pth ou .safetensors precisam ser convertidos antes.".into());
    }
    let data = std::fs::read(path).map_err(|e| format!("Não consegui ler o arquivo: {e}"))?;
    let shape = inspect(&data)?;
    let mut all = list();
    let id = format!("ia-{:016x}", hash(&data));
    if all.iter().any(|a| a.id == id) {
        return Err("Esta IA já foi adicionada.".into());
    }
    std::fs::create_dir_all(folder()).map_err(|e| format!("Não consegui criar a pasta das IAs: {e}"))?;
    std::fs::write(file(&id), &data).map_err(|e| format!("Não consegui copiar a IA: {e}"))?;
    let mut name = pretty(path);
    let base = name.clone();
    let mut n = 2;
    while all.iter().any(|a| a.name == name) {
        name = format!("{base} {n}");
        n += 1;
    }
    let a = Added { id, name, scale: shape.scale, range: shape.range, multiple: shape.multiple, megabytes: data.len() as f32 / 1_048_576.0 };
    all.push(a.clone());
    save(&all)?;
    Ok(a)
}

/// Tira da lista e apaga a cópia guardada pelo Nítido (o arquivo original da pessoa não é tocado).
pub fn remove(id: &str) -> Result<(), String> {
    let all: Vec<Added> = list().into_iter().filter(|a| a.id != id).collect();
    save(&all)?;
    let _ = std::fs::remove_file(file(id));
    Ok(())
}

/// Impressão digital do arquivo (FNV-1a de 64 bits), para não guardar a mesma IA duas vezes.
fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| (h ^ *x as u64).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::img::Frame;
    use crate::settings::Model;

    fn test_file(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testes").join(name)
    }

    #[test]
    fn added_ai_is_measured_used_and_removed() {
        let dir = std::env::temp_dir().join(format!("nitido-ias-{}", std::process::id()));
        // SAFETY: só este teste lê a variável, antes de usar a pasta de dados.
        unsafe { std::env::set_var("NITIDO_DADOS", &dir) };
        let s = inspect(&std::fs::read(test_file("dobro_255.onnx")).unwrap()).unwrap();
        assert_eq!(s, Shape { scale: 2, range: 255.0, multiple: 4 });
        let s = inspect(&std::fs::read(test_file("limpeza.onnx")).unwrap()).unwrap();
        assert_eq!(s, Shape { scale: 1, range: 1.0, multiple: 1 });
        for (f, says) in [("fixa.onnx", "só aceita imagens de 64 × 64"), ("meia.onnx", "fp16"), ("duas.onnx", "mais de uma entrada")] {
            let e = inspect(&std::fs::read(test_file(f)).unwrap()).unwrap_err();
            assert!(e.contains(says), "{f}: {e}");
        }
        assert!(add(&test_file("gerar.py")).unwrap_err().contains("ONNX"));

        let a = add(&test_file("dobro_255.onnx")).unwrap();
        assert_eq!(a.label(), "dobro 255 (2×)");
        assert!(add(&test_file("dobro_255.onnx")).unwrap_err().contains("já foi"));
        assert_eq!(find(&a.id).as_ref(), Some(&a));
        // Um quadro com tamanho que não é múltiplo de 4: as bordas são completadas e o resultado continua fiel.
        let mut f = Frame::new(203, 117);
        for (i, v) in f.d.iter_mut().enumerate() {
            *v = 0.5 + 0.3 * ((i % 203) as f32 * 0.05).sin();
        }
        let mut u = crate::ai::Upscaler::new(Model::Adicionada, Some(&a), 0.0, f.w, f.h, false).unwrap();
        let o = u.run(&f, 406, 234).unwrap();
        let e = o.d.iter().zip(&f.resized(406, 234).d).map(|(x, y)| (x - y).abs()).sum::<f32>() / o.d.len() as f32;
        assert!(e < 0.03, "{e}");
        remove(&a.id).unwrap();
        assert!(find(&a.id).is_none() && !file(&a.id).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
