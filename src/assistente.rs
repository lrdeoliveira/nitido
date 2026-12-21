//! Assistente de ajuste: a pessoa escolhe um provedor de IA (Claude, Codex, OpenAI, Gemini…),
//! que olha três quadros do vídeo, lê o pedido e devolve os ajustes do Nítido em JSON.
//! Nada é enviado sem um clique, e o provedor nunca é trocado por outro sozinho.
use crate::effects::Health;
use crate::ffmpeg::Info;
use crate::settings::*;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Provider {
    #[default]
    Nenhum,
    ClaudeCode,
    CodexCli,
    Anthropic,
    OpenAi,
    Gemini,
    OpenRouter,
    Ollama,
    Compativel,
}

/// Quanto custa usar: 0 = grátis ou assinatura, 1 = cobra por uso.
pub struct Cost {
    pub text: &'static str,
    pub paid: bool,
}

impl Provider {
    pub const ALL: &'static [Provider] = &[
        Provider::Nenhum,
        Provider::ClaudeCode,
        Provider::CodexCli,
        Provider::Anthropic,
        Provider::OpenAi,
        Provider::Gemini,
        Provider::OpenRouter,
        Provider::Ollama,
        Provider::Compativel,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Provider::Nenhum => "Desligado",
            Provider::ClaudeCode => "Claude (Claude Code, sua assinatura)",
            Provider::CodexCli => "Codex (Codex CLI, sua assinatura)",
            Provider::Anthropic => "Claude (API da Anthropic)",
            Provider::OpenAi => "OpenAI (API)",
            Provider::Gemini => "Gemini (API do Google)",
            Provider::OpenRouter => "OpenRouter (vários modelos)",
            Provider::Ollama => "Ollama (no seu computador)",
            Provider::Compativel => "Outro compatível com OpenAI",
        }
    }
    /// Nome curto para os botões ("Ajustar com Claude").
    pub fn short(self) -> &'static str {
        match self {
            Provider::Nenhum => "IA",
            Provider::ClaudeCode | Provider::Anthropic => "Claude",
            Provider::CodexCli => "Codex",
            Provider::OpenAi => "OpenAI",
            Provider::Gemini => "Gemini",
            Provider::OpenRouter => "OpenRouter",
            Provider::Ollama => "Ollama",
            Provider::Compativel => "a IA",
        }
    }
    pub fn cost(self) -> Cost {
        match self {
            Provider::Nenhum => Cost { text: "Nada é enviado para fora do computador.", paid: false },
            Provider::ClaudeCode | Provider::CodexCli => Cost { text: "Usa a sua assinatura, sem cobrança extra por pedido. Precisa do programa instalado e da sua conta conectada nele.", paid: false },
            Provider::Ollama => Cost { text: "Grátis: roda no seu computador e nada sai dele. Use um modelo que enxerga imagens (por exemplo, qwen2.5vl ou llava).", paid: false },
            Provider::Compativel => Cost { text: "O custo depende do serviço. Confira antes de usar.", paid: true },
            _ => Cost { text: "Cobra por uso (US$) na sua conta do provedor. Cada pedido envia 3 imagens pequenas e cerca de 2 mil palavras.", paid: true },
        }
    }
    pub fn is_cli(self) -> bool {
        matches!(self, Provider::ClaudeCode | Provider::CodexCli)
    }
    pub fn needs_key(self) -> bool {
        matches!(self, Provider::Anthropic | Provider::OpenAi | Provider::Gemini | Provider::OpenRouter | Provider::Compativel)
    }
    pub fn default_url(self) -> &'static str {
        match self {
            Provider::Anthropic => "https://api.anthropic.com/v1",
            Provider::OpenAi => "https://api.openai.com/v1",
            Provider::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            Provider::OpenRouter => "https://openrouter.ai/api/v1",
            Provider::Ollama => "http://localhost:11434/v1",
            _ => "",
        }
    }
    /// Variável de ambiente aceita no lugar da chave guardada.
    pub fn env_key(self) -> Option<&'static str> {
        match self {
            Provider::Anthropic => Some("ANTHROPIC_API_KEY"),
            Provider::OpenAi => Some("OPENAI_API_KEY"),
            Provider::Gemini => Some("GEMINI_API_KEY"),
            Provider::OpenRouter => Some("OPENROUTER_API_KEY"),
            Provider::Compativel => Some("NITIDO_IA_CHAVE"),
            _ => None,
        }
    }
    fn key_name(self) -> String {
        format!("{self:?}").to_lowercase()
    }
}

#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub provider: Provider,
    /// Vazio = o padrão do provedor (nos programas de assinatura) ou o primeiro da lista.
    pub model: String,
    /// Endereço da API; vazio = o padrão do provedor.
    pub url: String,
    /// A pessoa escolheu o provedor: a procura automática não troca mais.
    /// Falta no arquivo (preferências da 1.2) = escolhido, para não trocar o que já estava configurado.
    #[serde(default = "yes")]
    pub chosen: bool,
}
fn yes() -> bool {
    true
}

impl Config {
    pub fn base(&self) -> String {
        let u = if self.url.trim().is_empty() { self.provider.default_url() } else { self.url.trim() };
        u.trim_end_matches('/').to_string()
    }
    pub fn ready(&self) -> Result<(), String> {
        match self.provider {
            Provider::Nenhum => Err("Nenhuma IA escolhida. Instale o Claude Code, o Codex ou o Ollama, ou configure uma API no assistente.".into()),
            p if p.is_cli() => cli_path(p).map(|_| ()).ok_or_else(|| format!("O programa {} não foi encontrado neste computador. Instale e entre na sua conta.", p.short())),
            Provider::Compativel if self.base().is_empty() => Err("Informe o endereço da API.".into()),
            p if p.needs_key() && p != Provider::Compativel && key(p).is_none() => Err(format!("Falta a chave da API ({}).", p.short())),
            p if !p.is_cli() && self.model.trim().is_empty() => Err(format!("Escolha o modelo ({}): use o botão Buscar modelos.", p.short())),
            _ => Ok(()),
        }
    }
}

// ---------- procura automática ----------

/// Uma IA encontrada neste computador.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub provider: Provider,
    /// O que foi encontrado, em palavras simples.
    pub detail: String,
    /// Modelo sugerido (Ollama: o primeiro que enxerga imagens).
    pub model: String,
    /// Dá para usar já (no Ollama, só com um modelo que enxerga imagens).
    pub usable: bool,
}

/// Partes do nome de modelos do Ollama que enxergam imagens.
const OLLAMA_VISION: &[&str] = &["vl", "llava", "vision", "gemma3", "minicpm-v", "moondream", "llama4", "mistral-small3", "granite3.2-vision"];

fn ollama_models(base: &str) -> Option<Vec<String>> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_millis(1500))).build().into();
    let root = base.trim_end_matches('/').trim_end_matches("/v1");
    let mut r = agent.get(&format!("{root}/api/tags")).call().ok()?;
    let v: Value = serde_json::from_str(&r.body_mut().read_to_string().ok()?).ok()?;
    Some(v["models"].as_array()?.iter().filter_map(|m| m["name"].as_str().map(String::from)).collect())
}

/// Procura as IAs que já estão neste computador: Claude Code e Codex instalados, Ollama rodando
/// e chaves de API guardadas no cofre ou em variáveis. Não manda nada para fora e não gasta crédito.
pub fn detect() -> Vec<Found> {
    let mut out = vec![];
    for p in [Provider::ClaudeCode, Provider::CodexCli] {
        if cli_path(p).is_some() {
            let name = if p == Provider::ClaudeCode { "Claude Code" } else { "Codex" };
            out.push(Found { provider: p, detail: format!("{name} instalado · usa a sua assinatura"), model: String::new(), usable: true });
        }
    }
    let ollama = std::env::var("OLLAMA_HOST").ok().filter(|h| !h.trim().is_empty()).map(|h| if h.starts_with("http") { h } else { format!("http://{h}") }).unwrap_or_else(|| "http://localhost:11434".into());
    if let Some(models) = ollama_models(&ollama) {
        let vision: Vec<&String> = models.iter().filter(|m| OLLAMA_VISION.iter().any(|v| m.to_lowercase().contains(v))).collect();
        out.push(match vision.first() {
            Some(m) => Found { provider: Provider::Ollama, detail: format!("Ollama rodando · grátis · {} modelo(s) que enxergam imagens", vision.len()), model: (*m).clone(), usable: true },
            None => Found { provider: Provider::Ollama, detail: "Ollama rodando, mas sem modelo que enxerga imagens (baixe o qwen2.5vl ou o llava)".into(), model: String::new(), usable: false },
        });
    }
    for p in [Provider::Anthropic, Provider::OpenAi, Provider::Gemini, Provider::OpenRouter] {
        if let Some(w) = key_source(p) {
            out.push(Found { provider: p, detail: format!("chave {w} · cobra por uso (US$)"), model: String::new(), usable: true });
        }
    }
    out
}

/// O que a procura escolhe sozinha: só o que é de graça ou já pago pela assinatura.
/// APIs que cobram por uso aparecem na lista, mas só entram com a escolha da pessoa.
pub fn auto_pick(found: &[Found]) -> Option<&Found> {
    [Provider::ClaudeCode, Provider::CodexCli, Provider::Ollama].iter().find_map(|p| found.iter().find(|f| f.provider == *p && f.usable))
}

/// Escolhe sozinho quando a pessoa ainda não escolheu e a IA atual não existe mais (ou nenhuma está escolhida).
/// Preferências antigas com um provedor já configurado contam como escolha da pessoa.
pub fn auto_choose(cfg: &mut Config, found: &[Found]) {
    let current_ok = cfg.provider != Provider::Nenhum && (cfg.chosen || found.iter().any(|f| f.provider == cfg.provider && f.usable));
    if current_ok {
        return;
    }
    if let Some(f) = auto_pick(found) {
        cfg.use_found(f);
    }
}

impl Config {
    /// Usa uma IA encontrada (mantém o modelo se ela já era a escolhida).
    pub fn use_found(&mut self, f: &Found) {
        if self.provider != f.provider {
            self.provider = f.provider;
            self.model = f.model.clone();
            self.url.clear();
        } else if self.model.trim().is_empty() {
            self.model = f.model.clone();
        }
    }
}

// ---------- chaves ----------

const SERVICE: &str = "Nitido";

/// Chave do provedor: a guardada no cofre do sistema ou, se não houver, a da variável de ambiente.
pub fn key(p: Provider) -> Option<String> {
    keyring::Entry::new(SERVICE, &p.key_name())
        .ok()
        .and_then(|e| e.get_password().ok())
        .filter(|k| !k.trim().is_empty())
        .or_else(|| p.env_key().and_then(|v| std::env::var(v).ok()).filter(|k| !k.trim().is_empty()))
}
/// De onde vem a chave, para mostrar na tela.
pub fn key_source(p: Provider) -> Option<String> {
    if keyring::Entry::new(SERVICE, &p.key_name()).ok().and_then(|e| e.get_password().ok()).is_some_and(|k| !k.is_empty()) {
        return Some("guardada no cofre de senhas do sistema".into());
    }
    p.env_key().filter(|v| std::env::var(v).is_ok_and(|k| !k.trim().is_empty())).map(|v| format!("lida da variável {v}"))
}
pub fn save_key(p: Provider, k: &str) -> Result<(), String> {
    let e = keyring::Entry::new(SERVICE, &p.key_name()).map_err(|e| format!("O cofre de senhas do sistema não abriu: {e}"))?;
    e.set_password(k.trim()).map_err(|e| format!("Não consegui guardar a chave no cofre de senhas: {e}"))
}
pub fn delete_key(p: Provider) -> Result<(), String> {
    let e = keyring::Entry::new(SERVICE, &p.key_name()).map_err(|e| e.to_string())?;
    match e.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("Não consegui apagar a chave: {e}")),
    }
}

// ---------- programas de assinatura (Claude Code e Codex) ----------

fn cli_name(p: Provider) -> &'static str {
    if p == Provider::ClaudeCode { "claude" } else { "codex" }
}

/// Lugares onde esses programas costumam ficar: aplicativos abertos pelo Dock não recebem o PATH do terminal.
fn search_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    let mut d: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    for rel in [".local/bin", ".claude/local", ".bun/bin", ".npm-global/bin", ".volta/bin", ".cargo/bin", "bin"] {
        d.push(home.join(rel));
    }
    d.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    if let Some(a) = std::env::var_os("APPDATA") {
        d.push(PathBuf::from(a).join("npm"));
    }
    d
}

pub fn cli_path(p: Provider) -> Option<PathBuf> {
    let name = cli_name(p);
    let names: Vec<String> = if cfg!(windows) { vec![format!("{name}.exe"), format!("{name}.cmd")] } else { vec![name.to_string()] };
    search_dirs().into_iter().flat_map(|d| names.iter().map(move |n| d.join(n))).find(|p| p.is_file())
}

fn cli_command(exe: &Path) -> std::process::Command {
    // Scripts .cmd do Windows precisam passar pelo cmd.
    let mut c = if exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")) {
        let mut c = std::process::Command::new("cmd");
        c.arg("/C").arg(exe);
        c
    } else {
        std::process::Command::new(exe)
    };
    // O programa pode depender de outros (node, bun) que estão nas mesmas pastas.
    if let Ok(path) = std::env::join_paths(search_dirs()) {
        c.env("PATH", path);
    }
    crate::os::quiet(&mut c);
    c
}

/// Roda o programa com tempo máximo; devolve a saída padrão.
fn run_cli(mut c: std::process::Command, stdin: &[u8], limit: Duration) -> Result<String, String> {
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("O programa não abriu: {e}"))?;
    let mut input = child.stdin.take().unwrap();
    let data = stdin.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = input.write_all(&data);
    });
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            break st;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("O provedor não respondeu em {} segundos.", limit.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(150));
    };
    let _ = writer.join();
    let out = reader.join().unwrap_or_default();
    let err = err_reader.join().unwrap_or_default();
    if !status.success() && out.trim().is_empty() {
        let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("motivo desconhecido");
        return Err(format!("O programa parou com erro: {last}"));
    }
    Ok(out)
}

fn temp_dir() -> Result<PathBuf, String> {
    let d = std::env::temp_dir().join(format!("nitido-assistente-{}-{}", std::process::id(), rand_seed()));
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    Ok(d)
}
fn rand_seed() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

fn ask_claude_code(cfg: &Config, frames: &[Vec<u8>], text: &str) -> Result<String, String> {
    let exe = cli_path(Provider::ClaudeCode).ok_or("O Claude Code não foi encontrado.")?;
    let dir = temp_dir()?;
    let mut content: Vec<Value> = frames.iter().map(|f| json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": b64(f)}})).collect();
    content.push(json!({"type": "text", "text": text}));
    let line = json!({"type": "user", "message": {"role": "user", "content": content}}).to_string() + "\n";
    let mut c = cli_command(&exe);
    // Sem ferramentas, sem servidores extras, sem guardar a conversa e sem ler as configurações da pessoa.
    c.current_dir(&dir).args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--tools", "", "--strict-mcp-config", "--restricted", "--no-session-persistence"]);
    if !cfg.model.trim().is_empty() {
        c.args(["--model", cfg.model.trim()]);
    }
    let out = run_cli(c, line.as_bytes(), Duration::from_secs(240));
    let _ = std::fs::remove_dir_all(&dir);
    let out = out?;
    for l in out.lines().rev() {
        if let Ok(v) = serde_json::from_str::<Value>(l) {
            if v["type"] == "result" {
                let r = v["result"].as_str().unwrap_or_default().to_string();
                if v["is_error"].as_bool() == Some(true) {
                    return Err(format!("O Claude respondeu com erro: {r}"));
                }
                return Ok(r);
            }
        }
    }
    Err("O Claude Code não devolveu uma resposta.".into())
}

fn ask_codex(cfg: &Config, frames: &[Vec<u8>], text: &str) -> Result<String, String> {
    let exe = cli_path(Provider::CodexCli).ok_or("O Codex não foi encontrado.")?;
    let dir = temp_dir()?;
    let mut c = cli_command(&exe);
    let answer = dir.join("resposta.txt");
    // Só leitura: o Codex olha as imagens e responde, sem mexer em nada.
    c.current_dir(&dir).args(["exec", "--skip-git-repo-check", "--sandbox", "read-only", "--ephemeral", "--color", "never", "-o"]).arg(&answer);
    if !cfg.model.trim().is_empty() {
        c.args(["-m", cfg.model.trim()]);
    }
    for (i, f) in frames.iter().enumerate() {
        let p = dir.join(format!("quadro{}.jpg", i + 1));
        std::fs::write(&p, f).map_err(|e| e.to_string())?;
        c.arg("-i").arg(p);
    }
    c.args(["--", "-"]);
    let out = run_cli(c, text.as_bytes(), Duration::from_secs(300));
    let r = std::fs::read_to_string(&answer).ok().filter(|s| !s.trim().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    match (r, out) {
        (Some(r), _) => Ok(r),
        (None, Ok(o)) if !o.trim().is_empty() => Ok(o),
        (None, Err(e)) => Err(e),
        _ => Err("O Codex não devolveu uma resposta.".into()),
    }
}

// ---------- APIs ----------

fn agent() -> ureq::Agent {
    static TLS: std::sync::Once = std::sync::Once::new();
    TLS.call_once(|| {
        // O provedor "ring" compila em todos os sistemas sem ferramentas extras.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(180))).http_status_as_error(false).build().into()
}

/// Primeira letra maiúscula ("a IA" vira "A IA" no começo da frase).
fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// Lê a resposta e transforma erros do provedor em frases.
fn read_json(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>, who: &str) -> Result<Value, String> {
    let who = &cap(who);
    let mut r = r.map_err(|e| format!("Não consegui falar com {who}: {e}"))?;
    let status = r.status().as_u16();
    let body = r.body_mut().read_to_string().map_err(|e| format!("A resposta de {who} veio ilegível: {e}"))?;
    let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if status >= 400 {
        let msg = v["error"]["message"].as_str().or_else(|| v["error"].as_str()).or_else(|| v["message"].as_str()).map(String::from).unwrap_or_else(|| body.chars().take(200).collect());
        let hint = match status {
            401 | 403 => " Confira a chave da API.",
            404 => " Confira o modelo e o endereço.",
            429 => " Limite de uso atingido; tente mais tarde.",
            _ => "",
        };
        return Err(format!("{who} recusou o pedido ({status}): {msg}.{hint}"));
    }
    if v.is_null() {
        return Err(format!("{who} devolveu algo que não é JSON."));
    }
    Ok(v)
}

fn ask_anthropic(cfg: &Config, frames: &[Vec<u8>], system: &str, text: &str) -> Result<String, String> {
    let k = key(Provider::Anthropic).ok_or("Falta a chave da API da Anthropic.")?;
    let mut content: Vec<Value> = frames.iter().map(|f| json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": b64(f)}})).collect();
    content.push(json!({"type": "text", "text": text}));
    let body = json!({"model": cfg.model.trim(), "max_tokens": 2048, "system": system, "messages": [{"role": "user", "content": content}]});
    let r = agent()
        .post(&format!("{}/messages", cfg.base()))
        .header("x-api-key", &k)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .send(body.to_string());
    let v = read_json(r, "Claude")?;
    let t: String = v["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n");
    if t.trim().is_empty() { Err("O Claude não devolveu texto.".into()) } else { Ok(t) }
}

fn ask_openai_like(cfg: &Config, frames: &[Vec<u8>], system: &str, text: &str) -> Result<String, String> {
    let who = &cap(cfg.provider.short());
    let mut content = vec![json!({"type": "text", "text": text})];
    content.extend(frames.iter().map(|f| json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{}", b64(f))}})));
    let body = json!({"model": cfg.model.trim(), "messages": [{"role": "system", "content": system}, {"role": "user", "content": content}]});
    let mut req = agent().post(&format!("{}/chat/completions", cfg.base())).header("content-type", "application/json");
    if let Some(k) = key(cfg.provider) {
        req = req.header("authorization", &format!("Bearer {k}"));
    }
    let v = read_json(req.send(body.to_string()), who)?;
    let m = &v["choices"][0]["message"]["content"];
    let t = match m {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    };
    if t.trim().is_empty() { Err(format!("{who} não devolveu texto.")) } else { Ok(t) }
}

/// Modelos disponíveis na conta (não gasta crédito). Serve também para testar a chave.
pub fn models(cfg: &Config) -> Result<Vec<String>, String> {
    let who = &cap(cfg.provider.short());
    let mut req = agent().get(&format!("{}/models", cfg.base()));
    match cfg.provider {
        Provider::Anthropic => {
            let k = key(Provider::Anthropic).ok_or("Falta a chave da API da Anthropic.")?;
            req = req.header("x-api-key", &k).header("anthropic-version", "2023-06-01");
        }
        p if p.is_cli() || p == Provider::Nenhum => return Ok(vec![]),
        p => {
            if let Some(k) = key(p) {
                req = req.header("authorization", &format!("Bearer {k}"));
            }
        }
    }
    let v = read_json(req.call(), who)?;
    let mut ids: Vec<String> = v["data"].as_array().or_else(|| v["models"].as_array()).into_iter().flatten().filter_map(|m| m["id"].as_str().or_else(|| m["name"].as_str())).map(|s| s.trim_start_matches("models/").to_string()).collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(format!("{who} não listou nenhum modelo."));
    }
    Ok(ids)
}

// ---------- o pedido ----------

/// Três quadros do vídeo (15%, 50% e 80%), em JPEG de até 768 pontos de largura.
pub fn frames(path: &Path, info: &Info) -> Result<Vec<Vec<u8>>, String> {
    let mut out = vec![];
    for at in [0.15, 0.5, 0.8] {
        let t = (info.duration * at).max(0.0);
        let mut c = crate::ffmpeg::command("ffmpeg")?;
        c.args(["-v", "error", "-nostdin", "-ss", &format!("{t:.3}")]).args(&info.input).arg("-i").arg(path);
        c.args(["-frames:v", "1", "-vf", "scale='min(768,iw)':-2:flags=area,format=yuvj420p", "-q:v", "4", "-f", "image2pipe", "-c:v", "mjpeg", "-"]);
        let o = c.stdout(Stdio::piped()).stderr(Stdio::null()).output().map_err(|e| e.to_string())?;
        if o.status.success() && o.stdout.len() > 100 {
            out.push(o.stdout);
        }
    }
    if out.is_empty() { Err("Não consegui tirar quadros deste vídeo.".into()) } else { Ok(out) }
}

/// Os campos que o assistente pode mudar, com o que cada um aceita.
const FIELDS: &str = r#"- size: "Original" | "X2" | "X4" | "Hd" | "Fhd" | "Qhd" | "Uhd" | "Dci" | "K8" (tamanho final; Uhd = 4K)
- fit: "Manter" | "Barras" | "Preencher" | "Esticar"
- enhance: true|false (melhoria de imagem por IA)
- model: "Realista" | "Animacao" | "Rapido" (Rapido não usa IA)
- tuning: "Auto" | "Relativo" | "Manual"
- manual: {"compression","detail","sharpen","noise","dehalo","antialias","recover"} de 0 a 100 (vale com tuning Manual; detail 50 é natural)
- relative: os mesmos sete, de -100 a 100, somados aos valores medidos (vale com tuning Relativo)
- second: true|false (segunda passada: limpa e depois amplia); second_model; second_strength 0..100
- scan: "Progressivo" | "Entrelacado" | "Telecine"; double_rate: true|false
- crop: [esquerda, topo, direita, base] de 0 a 0.45 (fração do quadro)
- stab: true|false; stab_mode: "AutoCorte" | "QuadroInteiro"; stab_strength 0..100; stab_rolling true|false; stab_passes 1..5
- deblur: true|false; deblur_amount 0..100 (borrão da câmera)
- interp: true|false (criar quadros); interp_model: "Fluxo" | "Mistura" | "Repetir"; slow: 1 | 2 | 4 | 8 | 16 (câmera lenta); fps: 0 (igual ao original) | 23.976 | 24 | 25 | 29.97 | 30 | 50 | 59.94 | 60 | 100 | 120; dedupe: true|false; dedupe_sens 1..100
- grain: true|false; grain_amount 0..100; grain_size 1..5
- hdr: true|false; hdr_peak 400..4000 (nits); hdr_exposure -2..2; hdr_saturation -50..50
- codec: "H264" | "H265" | "H264Sw" | "H265Sw" | "ProRes" | "Av1" | "Vp9" | "DnxHr" | "Ffv1"; container: "Mp4" | "Mov" | "Mkv"; quality 0..100"#;

const ALLOWED: &[&str] = &[
    "size", "fit", "enhance", "model", "tuning", "manual", "relative", "second", "second_model", "second_strength", "scan", "double_rate", "crop", "stab", "stab_mode", "stab_strength",
    "stab_rolling", "stab_passes", "deblur", "deblur_amount", "interp", "interp_model", "slow", "fps", "dedupe", "dedupe_sens", "grain", "grain_amount", "grain_size", "hdr", "hdr_peak", "hdr_exposure", "hdr_saturation",
    "codec", "container", "quality",
];

pub fn system_prompt() -> String {
    "Você é o assistente de ajuste do Nítido, um programa que melhora vídeos com IA no computador da pessoa. \
     Você recebe quadros do vídeo, os dados técnicos, a medição automática de ruído, blocos e nitidez, os ajustes atuais e o pedido da pessoa. \
     Escolha os ajustes que atendem ao pedido e deixam o vídeo melhor, sem exagero: ruído alto demais deixa a pele de plástico, nitidez alta cria halos. \
     Mude só o que precisa. Responda SOMENTE com um objeto JSON, sem texto fora dele, no formato \
     {\"ajustes\": {campo: valor, ...}, \"explicacao\": \"duas ou três frases em português do Brasil, para quem não é técnico\"}."
        .into()
}

pub fn user_prompt(info: &Info, health: Option<&Health>, s: &Settings, wish: &str) -> String {
    let current = serde_json::to_value(s).unwrap_or_default();
    let mut now = serde_json::Map::new();
    for k in ALLOWED {
        if let Some(v) = current.get(*k) {
            now.insert(k.to_string(), v.clone());
        }
    }
    let health = health.map_or("ainda não medida".into(), |h| format!("ruído {:.2}, blocos de compressão {:.2}, nitidez {:.2}", h.noise, h.blocks, h.crisp));
    format!(
        "Vídeo: {} × {} pontos, {:.3} quadros por segundo, {:.1} segundos, codec {}, {:.1} Mbit/s, {}, {}.\n\
         Medição automática: {health}.\n\
         Os {} quadros anexados são de 15%, 50% e 80% do vídeo.\n\n\
         Campos que você pode mudar:\n{}\n\n\
         Ajustes atuais: {}\n\n\
         Pedido da pessoa: {}\n",
        info.w,
        info.h,
        info.fps,
        info.duration,
        info.codec,
        info.bitrate / 1e6,
        if info.interlaced { "entrelaçado" } else { "progressivo" },
        if info.is_hdr() { "HDR" } else { "SDR" },
        3,
        FIELDS,
        Value::Object(now),
        if wish.trim().is_empty() { "deixe o vídeo com a melhor aparência possível, do jeito que você achar certo" } else { wish.trim() }
    )
}

/// Manda o pedido ao provedor escolhido. Nunca tenta outro provedor por conta própria.
pub fn ask(cfg: &Config, frames: &[Vec<u8>], user: &str) -> Result<String, String> {
    cfg.ready()?;
    let system = system_prompt();
    match cfg.provider {
        Provider::Nenhum => Err("O assistente está desligado.".into()),
        Provider::ClaudeCode => ask_claude_code(cfg, frames, &format!("{system}\n\n{user}")),
        Provider::CodexCli => ask_codex(cfg, frames, &format!("{system}\n\n{user}")),
        Provider::Anthropic => ask_anthropic(cfg, frames, &system, user),
        _ => ask_openai_like(cfg, frames, &system, user),
    }
}

// ---------- a resposta ----------

#[derive(Clone, Debug)]
pub struct Reply {
    pub settings: Settings,
    pub explanation: String,
    pub changed: Vec<String>,
    pub ignored: Vec<String>,
}

/// O primeiro objeto JSON completo dentro do texto (a IA às vezes escreve antes ou usa ```json).
fn find_json(text: &str) -> Option<Value> {
    let b = text.as_bytes();
    let mut start = 0;
    while let Some(i) = text[start..].find('{').map(|i| i + start) {
        let (mut depth, mut quoted, mut escaped) = (0i32, false, false);
        for (j, &c) in b.iter().enumerate().skip(i) {
            if quoted {
                match (escaped, c) {
                    (true, _) => escaped = false,
                    (false, b'\\') => escaped = true,
                    (false, b'"') => quoted = false,
                    _ => {}
                }
                continue;
            }
            match c {
                b'"' => quoted = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        if let Ok(v) = serde_json::from_str::<Value>(&text[i..=j]) {
                            if v.is_object() {
                                return Some(v);
                            }
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
        start = i + 1;
    }
    None
}

fn near(v: f32, options: &[f32]) -> f32 {
    *options.iter().min_by(|a, b| (*a - v).abs().total_cmp(&(*b - v).abs())).unwrap_or(&v)
}

/// Põe cada número dentro do que a tela aceita.
fn clamp(s: &mut Settings) {
    let tune = |t: &mut Tune, lo: f32| {
        for v in [&mut t.compression, &mut t.detail, &mut t.sharpen, &mut t.noise, &mut t.dehalo, &mut t.antialias, &mut t.recover] {
            *v = v.clamp(lo, 100.0);
        }
    };
    tune(&mut s.manual, 0.0);
    tune(&mut s.relative, -100.0);
    s.crop.iter_mut().for_each(|c| *c = c.clamp(0.0, 0.45));
    s.stab_strength = s.stab_strength.clamp(0.0, 100.0);
    s.stab_passes = s.stab_passes.clamp(1, 5);
    s.deblur_amount = s.deblur_amount.clamp(0.0, 100.0);
    s.slow = near(s.slow, &[1.0, 2.0, 4.0, 8.0, 16.0]);
    if s.fps != 0.0 {
        s.fps = near(s.fps as f32, &[23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0, 100.0, 120.0]) as f64;
    }
    s.dedupe_sens = s.dedupe_sens.clamp(1.0, 100.0);
    s.second_strength = s.second_strength.clamp(0.0, 100.0);
    s.grain_amount = s.grain_amount.clamp(0.0, 100.0);
    s.grain_size = s.grain_size.clamp(1.0, 5.0);
    s.hdr_peak = s.hdr_peak.clamp(400.0, 4000.0);
    s.hdr_exposure = s.hdr_exposure.clamp(-2.0, 2.0);
    s.hdr_saturation = s.hdr_saturation.clamp(-50.0, 50.0);
    s.quality = s.quality.clamp(0.0, 100.0);
    s.fix();
}

/// Aplica a resposta sobre os ajustes atuais. Campos desconhecidos ou inválidos são ignorados e listados.
pub fn apply(current: &Settings, text: &str) -> Result<Reply, String> {
    let v = find_json(text).ok_or_else(|| format!("A IA não respondeu no formato combinado: {}", text.chars().take(160).collect::<String>()))?;
    let changes = v.get("ajustes").or_else(|| v.get("settings")).and_then(Value::as_object).cloned().unwrap_or_default();
    let explanation = v.get("explicacao").or_else(|| v.get("explicação")).or_else(|| v.get("explanation")).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let mut j = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let mut ignored = vec![];
    for (k, val) in changes {
        if !ALLOWED.contains(&k.as_str()) {
            ignored.push(k);
            continue;
        }
        let mut trial = j.clone();
        // Os controles aceitam ajustes parciais ("manual": {"noise": 40}).
        match (trial.get_mut(&k), &val) {
            (Some(Value::Object(old)), Value::Object(new)) => new.iter().for_each(|(a, b)| {
                old.insert(a.clone(), b.clone());
            }),
            _ => trial[&k] = val.clone(),
        }
        if serde_json::from_value::<Settings>(trial.clone()).is_ok() { j = trial } else { ignored.push(k) }
    }
    let mut s: Settings = serde_json::from_value(j).map_err(|e| e.to_string())?;
    clamp(&mut s);
    let (a, b) = (serde_json::to_value(current).unwrap_or_default(), serde_json::to_value(&s).unwrap_or_default());
    let changed = ALLOWED.iter().filter(|k| a.get(**k) != b.get(**k)).map(|k| k.to_string()).collect();
    Ok(Reply { settings: s, explanation, changed, ignored })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_choice_never_picks_a_paid_api() {
        let f = |provider, usable| Found { provider, detail: String::new(), model: "m".into(), usable };
        assert_eq!(auto_pick(&[f(Provider::OpenAi, true), f(Provider::Anthropic, true)]), None);
        assert_eq!(auto_pick(&[f(Provider::OpenAi, true), f(Provider::Ollama, false)]), None);
        assert_eq!(auto_pick(&[f(Provider::Anthropic, true), f(Provider::Ollama, true), f(Provider::CodexCli, true)]).unwrap().provider, Provider::CodexCli);
        let mut c = Config::default();
        c.use_found(&f(Provider::Ollama, true));
        assert_eq!((c.provider, c.model.as_str()), (Provider::Ollama, "m"));
        // A escolha da pessoa nunca é trocada.
        let mut mine = Config { provider: Provider::Anthropic, chosen: true, ..Config::default() };
        auto_choose(&mut mine, &[f(Provider::ClaudeCode, true)]);
        assert_eq!(mine.provider, Provider::Anthropic);
        let mut gone = Config { provider: Provider::Ollama, ..Config::default() };
        auto_choose(&mut gone, &[f(Provider::CodexCli, true)]);
        assert_eq!(gone.provider, Provider::CodexCli);
        let old: Config = serde_json::from_str(r#"{"provider":"Anthropic","model":"x"}"#).unwrap();
        assert!(old.chosen);
    }

    #[test]
    fn reply_is_read_checked_and_clamped() {
        let s = Settings::default();
        let text = "Claro! Aqui está:\n```json\n{\"ajustes\": {\"size\": \"Uhd\", \"manual\": {\"noise\": 250}, \"tuning\": \"Manual\", \"slow\": 3, \"stab\": true, \"stab_passes\": 9, \"codec\": \"Mpeg2\", \"rm\": \"-rf\"}, \"explicacao\": \"Levei para 4K e limpei o {granulado}.\"}\n```";
        let r = apply(&s, text).unwrap();
        assert_eq!(r.settings.size, Size::Uhd);
        assert_eq!(r.settings.tuning, Tuning::Manual);
        assert_eq!(r.settings.manual.noise, 100.0);
        assert_eq!(r.settings.manual.detail, s.manual.detail, "os outros controles ficam");
        assert_eq!(r.settings.slow, 2.0, "3 vira o valor permitido mais perto (2 ou 4)");
        assert!(r.settings.stab && r.settings.stab_passes == 5);
        assert_eq!(r.settings.codec, s.codec, "codec desconhecido é ignorado");
        assert!(r.ignored.contains(&"codec".into()) && r.ignored.contains(&"rm".into()));
        assert!(r.explanation.contains("4K"));
        assert!(r.changed.contains(&"size".into()) && !r.changed.contains(&"codec".into()));
        assert!(apply(&s, "não sei").is_err());
    }

    #[test]
    fn prompt_lists_fields_and_current_values() {
        let info = Info { w: 640, h: 360, fps: 30.0, duration: 2.0, codec: "h264".into(), ..Default::default() };
        let p = user_prompt(&info, None, &Settings::default(), "mais nítido");
        assert!(p.contains("640 × 360") && p.contains("mais nítido") && p.contains("\"size\"") && p.contains("stab_strength"));
    }
}

#[cfg(test)]
mod cofre {
    /// Grava, lê e apaga uma chave de teste no cofre do sistema (rodar com --ignored).
    #[test]
    #[ignore]
    fn key_round_trip_in_system_store() {
        let e = keyring::Entry::new("Nitido-teste", "chave").unwrap();
        e.set_password("abc123").unwrap();
        assert_eq!(e.get_password().unwrap(), "abc123");
        e.delete_credential().unwrap();
        assert!(matches!(e.get_password(), Err(keyring::Error::NoEntry)));
    }

    /// Abre a conexão segura com um provedor de verdade, sem chave (a resposta 401 prova o caminho; não gasta nada).
    #[test]
    #[ignore]
    fn https_reaches_a_real_provider_without_key() {
        let cfg = super::Config { provider: super::Provider::Compativel, model: String::new(), url: "https://api.openai.com/v1".into(), chosen: true };
        let e = super::models(&cfg).unwrap_err();
        assert!(e.contains("(401)"), "{e}");
    }
}
