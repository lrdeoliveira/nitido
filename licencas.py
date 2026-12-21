"""Gera a lista de licenças das bibliotecas que vão DENTRO do Nítido em cada sistema.

Lê `cargo metadata` para Mac, Windows e Linux, segue só as dependências normais (as de
compilação e de teste não entram no programa) e junta o texto de licença de cada biblioteca.
Saída: recursos/terceiros.json (mostrado em Créditos e licenças) e recursos/terceiros.txt
(vai na pasta de licenças dos pacotes).

Uso: python3 -I licencas.py   (na pasta do app; rode de novo sempre que o Cargo.lock mudar)
"""
import json, os, re, subprocess, sys, datetime

AQUI = os.path.dirname(os.path.abspath(__file__))
ALVOS = {"Mac": "aarch64-apple-darwin", "Windows": "x86_64-pc-windows-gnullvm", "Linux": "x86_64-unknown-linux-gnu"}
NOME = re.compile(r"^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE|OFL|UFL)([-_.].*)?$", re.I)
PULAR = {"target", "tests", "test", "benches", "examples", "src", ".git", "node_modules"}


def arquivos_de_licenca(pasta):
    achados = []
    for raiz, dirs, nomes in os.walk(pasta):
        nivel = os.path.relpath(raiz, pasta).count(os.sep) + (0 if raiz == pasta else 1)
        dirs[:] = [d for d in sorted(dirs) if d not in PULAR and nivel < 2]
        for n in sorted(nomes):
            # Fontes embutidas trazem a licença em .txt ao lado (ex.: fontes padrão do egui).
            fonte = os.path.basename(raiz).lower() in ("fonts", "licenses") and n.lower().endswith(".txt")
            if (NOME.match(n) or fonte) and not n.endswith((".rs", ".toml", ".json", ".py", ".sh")):
                achados.append(os.path.join(raiz, n))
    return achados


def ler(caminho):
    with open(caminho, "rb") as f:
        return f.read().decode("utf-8", "replace").replace("\r\n", "\n").strip()


def main():
    pacotes, onde = {}, {}
    for sistema, alvo in ALVOS.items():
        m = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", alvo],
                                      cwd=AQUI, check=True, capture_output=True).stdout)
        por_id = {p["id"]: p for p in m["packages"]}
        nos = {n["id"]: n for n in m["resolve"]["nodes"]}
        raiz = m["resolve"]["root"]
        vistos, fila = set(), [raiz]
        while fila:
            i = fila.pop()
            for d in nos[i]["deps"]:
                normal = any(k["kind"] is None for k in d["dep_kinds"])
                if normal and d["pkg"] not in vistos:
                    vistos.add(d["pkg"])
                    fila.append(d["pkg"])
        for i in vistos:
            p = por_id[i]
            chave = (p["name"], p["version"])
            pacotes[chave] = p
            onde.setdefault(chave, []).append(sistema)

    # Textos padrão, tirados de bibliotecas que trazem o arquivo, para quem não traz.
    padrao = {}
    for p in pacotes.values():
        for f in arquivos_de_licenca(os.path.dirname(p["manifest_path"])):
            n = os.path.basename(f).upper()
            if "APACHE" in n and "Apache-2.0" not in padrao:
                padrao["Apache-2.0"] = ler(f)
            if p.get("license") == "BSL-1.0" and "BSL-1.0" not in padrao:
                padrao["BSL-1.0"] = ler(f)
    textos, indice, itens, sem = [], {}, [], []
    for chave in sorted(pacotes, key=lambda k: (k[0].lower(), k[1])):
        p = pacotes[chave]
        refs = []
        for f in arquivos_de_licenca(os.path.dirname(p["manifest_path"])):
            t = ler(f)
            if not t:
                continue
            if t not in indice:
                indice[t] = len(textos)
                textos.append(t)
            refs.append(indice[t])
        lic = p.get("license") or ("ver arquivo " + p["license_file"] if p.get("license_file") else "não informada")
        autores = ", ".join(a.split(" <")[0] for a in p.get("authors") or [])
        if not refs:
            sem.append(f"{p['name']} {p['version']} ({lic})")
            partes = []
            if "MIT" in lic:
                partes.append(MIT.replace("{autores}", autores or f"os autores de {p['name']}"))
            for nome in ("Apache-2.0", "BSL-1.0"):
                if nome in lic and nome in padrao:
                    partes.append(padrao[nome])
            for t in partes:
                if t not in indice:
                    indice[t] = len(textos)
                    textos.append(t)
                refs.append(indice[t])
        itens.append({"n": p["name"], "v": p["version"], "l": lic, "a": autores, "s": p.get("repository") or p.get("homepage") or "",
                      "o": onde[chave], "t": refs, "p": not any(arquivos_de_licenca(os.path.dirname(p["manifest_path"])))})

    hoje = datetime.date.today().isoformat()
    saida = {"gerado": hoje, "textos": textos, "bibliotecas": itens}
    with open(os.path.join(AQUI, "recursos", "terceiros.json"), "w", encoding="utf-8") as f:
        json.dump(saida, f, ensure_ascii=False, separators=(",", ":"))
    with open(os.path.join(AQUI, "recursos", "terceiros.txt"), "w", encoding="utf-8") as f:
        f.write(f"Bibliotecas de programação que fazem parte do Nítido ({len(itens)}), com as suas licenças.\n")
        f.write(f"Lista gerada em {hoje} a partir do Cargo.lock. Entre colchetes, em que versões do Nítido cada uma entra.\n")
        f.write("Quando a biblioteca não traz o arquivo de licença, vai o texto padrão da licença declarada.\n\n")
        for it in itens:
            f.write("=" * 78 + f"\n{it['n']} {it['v']} [{', '.join(it['o'])}]\nLicença: {it['l']}\n")
            if it["a"]:
                f.write(f"Autores: {it['a']}\n")
            if it["s"]:
                f.write(f"Fonte: {it['s']}\n")
            for r in it["t"]:
                f.write("\n" + textos[r] + "\n")
            f.write("\n")
    print(f"{len(itens)} bibliotecas, {len(textos)} textos diferentes; {len(sem)} sem arquivo de licença (texto padrão):")
    for s in sem:
        print("  " + s)


MIT = """MIT License

Copyright (c) {autores}

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""

if __name__ == "__main__":
    main()
