"""Servidor falso de IA para testar o assistente sem gastar nada.
Responde nos formatos da Anthropic (/messages) e da OpenAI (/chat/completions, /models)
e grava cada pedido recebido em pedidos.jsonl na pasta indicada."""
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

PASTA = sys.argv[2]
RESPOSTA = json.dumps({"ajustes": {"size": "Fhd", "tuning": "Relativo", "relative": {"noise": 30}, "grain": True, "grain_amount": 999, "inventado": 1},
                       "explicacao": "Ampliei para Full HD e tirei parte do ruído."}, ensure_ascii=False)

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def grava(self, corpo):
        with open(f"{PASTA}/pedidos.jsonl", "a") as f:
            f.write(json.dumps({"caminho": self.path, "cabecalhos": dict(self.headers), "corpo": corpo}) + "\n")
    def manda(self, codigo, obj):
        b = json.dumps(obj).encode()
        self.send_response(codigo); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self):
        self.grava(None)
        if self.path.endswith("/models"):
            return self.manda(200, {"data": [{"id": "visao-b"}, {"id": "visao-a"}]})
        self.manda(404, {"error": {"message": "nada aqui"}})
    def do_POST(self):
        corpo = json.loads(self.rfile.read(int(self.headers["content-length"])))
        self.grava(corpo)
        if self.headers.get("authorization", self.headers.get("x-api-key", "")).endswith("errada"):
            return self.manda(401, {"error": {"message": "chave inválida"}})
        if self.path.endswith("/messages"):
            return self.manda(200, {"content": [{"type": "text", "text": "Aqui vai:\n" + RESPOSTA}]})
        if self.path.endswith("/chat/completions"):
            return self.manda(200, {"choices": [{"message": {"content": "```json\n" + RESPOSTA + "\n```"}}]})
        self.manda(404, {"error": {"message": "caminho desconhecido"}})

HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
