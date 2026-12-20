#!/bin/sh
# Testa o assistente com um servidor falso e programas falsos: nada é enviado para fora e nada é cobrado.
# Uso: testar.sh caminho/do/nitido video.mp4
set -e
NITIDO="$1"; VIDEO="$2"; AQUI="$(cd "$(dirname "$0")" && pwd)"
T="$(mktemp -d "${TMPDIR:-/tmp}/nitido-teste-assistente.XXXX")"
export NITIDO_TESTE_PASTA="$T" NITIDO_DADOS="$T/dados"
mkdir -p "$NITIDO_DADOS"
PORTA=18765
python3 -I "$AQUI/servidor_falso.py" $PORTA "$T" & SERV=$!
trap 'kill $SERV 2>/dev/null' EXIT
sleep 1
prefs() { printf '{"assistant":{"provider":"%s","model":"%s","url":"%s"}}' "$1" "$2" "$3" > "$NITIDO_DADOS/preferencias.json"; }
roda() { echo "== $1"; shift; "$NITIDO" --ajustar "$VIDEO" "tire o ruído" "$@" > "$T/saida.txt" 2>&1 && cat "$T/saida.txt" | head -4 || { cat "$T/saida.txt"; return 1; }; }
URL="http://127.0.0.1:$PORTA/v1"
prefs Anthropic claude-teste "$URL";   ANTHROPIC_API_KEY=chave-falsa roda "API da Anthropic"
prefs OpenAi visao-a "$URL";           OPENAI_API_KEY=chave-falsa roda "API da OpenAI"
prefs Ollama visao-a "$URL";           roda "Ollama (sem chave)"
prefs Compativel visao-a "$URL";       NITIDO_IA_CHAVE=errada roda "Chave errada" && exit 1 || true
PATH="$AQUI/falsos:$PATH"
prefs ClaudeCode "" "";                roda "Claude Code (assinatura)"
prefs CodexCli modelo-x "";            roda "Codex (assinatura)"
prefs Anthropic "" "$URL";             (unset ANTHROPIC_API_KEY; roda "Sem chave") && exit 1 || true
prefs Anthropic "" "$URL";             (export ANTHROPIC_API_KEY=chave-falsa; roda "Sem modelo") && exit 1 || true
echo "== conferências"
python3 -I - "$T" <<'PY'
import json, sys
T = sys.argv[1]
p = [json.loads(l) for l in open(f"{T}/pedidos.jsonl")]
a = next(x for x in p if x["caminho"] == "/v1/messages")
assert a["cabecalhos"]["x-api-key"] == "chave-falsa" and a["cabecalhos"]["anthropic-version"] == "2023-06-01"
c = a["corpo"]["messages"][0]["content"]
assert [b["type"] for b in c] == ["image", "image", "image", "text"] and "tire o ruído" in c[-1]["text"]
o = next(x for x in p if x["caminho"] == "/v1/chat/completions")
assert o["cabecalhos"]["authorization"] == "Bearer chave-falsa"
assert sum(b["type"] == "image_url" for b in o["corpo"]["messages"][1]["content"]) == 3
ol = [x for x in p if x["caminho"] == "/v1/chat/completions"][1]
assert "authorization" not in {k.lower() for k in ol["cabecalhos"]}, "Ollama sem chave não manda autorização"
args = open(f"{T}/claude-args.txt").read().split("\n")
for f in ["-p", "--restricted", "--strict-mcp-config", "--no-session-persistence", "--tools"]:
    assert f in args, f
assert "--model" not in args
e = json.loads(open(f"{T}/claude-entrada.jsonl").readline())
assert sum(b["type"] == "image" for b in e["message"]["content"]) == 3
cx = open(f"{T}/codex-args.txt").read().split("\n")
assert cx[:1] == ["exec"] and "read-only" in cx and cx.count("-i") == 3 and "modelo-x" in cx
assert "tire o ruído" in open(f"{T}/codex-entrada.txt").read()
print("tudo certo:", len(p), "pedidos ao servidor falso")
PY
