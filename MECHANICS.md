# Nítido: ficha de funcionamento

## O que foi lido no programa original

Alvo: instalador Windows 6.1.3 (PE32, Inno Setup 6.4.2) dentro do ZIP. Nada foi executado.

| O que | Onde está | Evidência |
| --- | --- | --- |
| Tipo de instalador: "Inno Setup Setup Data (6.4.2)" | função `0x4ccbd0` compara os 64 bytes do cabeçalho | ev_14be0018… |
| Índice do instalador (10.472 textos, lista de arquivos) | posição `0x193ef1b8` do arquivo | leitura estática |
| Nove presets: ampliar FHD, ampliar 4K, 4K + 60 fps, desentrelaçar + FHD, remover ruído, câmera lenta 4×, 8×, converter para 60 fps, estabilizar com corte automático | nomes em `presets\*.json` no índice | leitura estática |
| Famílias de modelos separadas para ampliar, desentrelaçar, interpolar, estabilizar, borrão, HDR | nomes em `models\*.json` no índice | leitura estática |
| Tabelas de codecs de vídeo e áudio, regras de recomendação e medição de desempenho | `video-encoders.json`, `audio-codecs.json`, `model-recommendation-rules.json`, `benchmarks.json` | leitura estática |
| Leitura e gravação por FFmpeg/ffprobe, prévia por mpv, imagens por OpenImageIO | `ffmpeg.exe`, `ffprobe.exe`, `mpv.exe`, `oiiotool.exe` no índice | leitura estática |
| Fonte da interface: Inter | `Inter-Regular.ttf`, `Inter-SemiBold.ttf` no índice | leitura estática |

### Código descompilado

O ZIP traz dois programas legíveis: o carregador (2.819 funções) e o extrator, guardado dentro dele. O extrator tem 3.713.536 bytes e foi conferido pela soma gravada no próprio instalador, `0x5888e9c9`.

| Função | Regra lida | Evidência |
| --- | --- | --- |
| carregador `0x4ccbd0` | Entrada: confere a tabela de posições (versão 1), o tamanho do arquivo e o cabeçalho, e lê o índice | ev_14be0018… |
| carregador `0x4c6a70` | A tabela de posições é o recurso 11111, com exatamente 44 bytes | ev_d7736424… |
| carregador `0x4c1610`, `0x4c0f70`, `0x4b2f30` | A soma de verificação é xxHash32 com semente 0 | ev_865b2b41…, ev_dc33739b…, ev_aed4a501… |
| carregador `0x4c171c` | Abre um bloco compactado: soma, tamanho e marca de compactação | ev_fd641081… |
| carregador `0x4c43d4` | Lê um registro do índice: textos com tamanho e, depois, bytes fixos | ev_cbacdda6… |
| carregador `0x4c64f4` | Argumentos aceitos: `/SP-`, `/SPAWNWND=`, `/Lang=`, `/HELP` | ev_7d1cc96f… |
| extrator `0x656110` | Posiciona em um arquivo. Na posição 68 do registro, o bit `0x80` indica compactado e o bit `0x40` indica cifrado. Sem chave, para com "Cannot read an encrypted file before the key has been set" | ev_d5efb9a9… |
| extrator `0x655ff4` | Prepara a decifragem com uma chave de 32 bytes | ev_e411849c… |
| extrator `0x656064` | Avança pelo conteúdo em pedaços de 65.536 bytes | ev_58cf29a8… |
| extrator `0x655d5c` | Abre o arquivo de dados e confere a assinatura e o tamanho | ev_5edaa161… |

Conferido por conta própria: as somas do índice batem (43 de 43 pedaços do bloco principal), então o índice está íntegro.

**Limite:** os 905 arquivos do programa de vídeo têm o bit de cifrado ligado. Eles ficam em um bloco único de 422.587.316 bytes, a partir de `0xec600`. Sem a chave não há código de vídeo para descompilar. Procurei nomes de modelos e termos de vídeo nos dois programas legíveis e não houve resultado (ev_4f2c1f19…, ev_2e8fe69b…). A senha não foi procurada e a cifra não foi atacada.

**Consequência:** do original vêm só os nomes dos presets, 4×, 8×, 60 fps e a fonte, todos já usados. As regras acima são do instalador e não se aplicam a um app de vídeo. As demais fórmulas são **próprias**: estimadas, ou tiradas de normas e modelos abertos quando indicado. Com um instalador oficial seria possível tentar a comparação real.

Nada do original foi copiado: nem código, nem modelos, nem marca, nem imagens.

## Como o Nítido funciona

Ordem por quadro: ler → desentrelaçar → cortar → compressão e ruído → desfazer borrão da câmera → estabilizar → criar quadros → IA 4× → levar ao tamanho final → cor, detalhe, serrilhado, nitidez, halos → barras ou corte → grão → HDR → gravar.

### Ampliação (`src/ai.rs`)
- Rede Real-ESRGAN compacta (x4v3, licença BSD-3). Amplia sempre 4×; Lanczos-3 leva ao tamanho pedido.
- Blocos de até 1024 × 640 com 16 px de sobra. A divisa fica no meio da sobra.
- "Reduzir ruído" mistura os pesos de duas versões da rede: 0 preserva textura, 100 limpa tudo.
- Processador e placa de vídeo processam quadros diferentes ao mesmo tempo.

### IAs adicionadas (`src/extra.rs`, `inspect` em `src/ai.rs`; regras próprias)
- Aceita ONNX com uma entrada 1 × 3 × altura × largura, tamanho livre e números fp32. Recusa tamanho fixo, fp16 e mais de uma entrada, sempre com o motivo.
- Teste: uma imagem de 61 × 45 pontos, com ondas suaves e um quadrado. Se a IA recusar, tenta tamanhos múltiplos de 2, 4, 8, 16, 32 e 64 (62 × 46, 64 × 48, 64 × 64…). O primeiro que funciona define o múltiplo exigido.
- Escala = largura da saída ÷ largura da entrada, igual nos dois sentidos, de 1× a 8×.
- Faixa: roda com valores de 0 a 1 e de 0 a 255. A saída reduzida ao tamanho da entrada é comparada com a imagem de teste. A faixa 0 a 255 só vence se o erro dela for menos da metade do erro da faixa 0 a 1. O erro médio precisa ficar abaixo de 0,12, senão a IA é recusada.
- Uso: blocos de até 512 × 512 pontos com 16 de sobra, arredondados para o múltiplo exigido. O que passa da imagem repete a última linha ou coluna.
- O arquivo é copiado para a pasta de dados com o nome `ia-<impressão FNV-1a de 64 bits>.onnx`. O mesmo arquivo não entra duas vezes.

### Assistente de IA (`src/assistente.rs`; regras próprias)
- Quadros: 3, em 15%, 50% e 80% da duração, JPEG (`-q:v 4`) com até 768 pontos de largura.
- Pedido: instruções fixas + dados do vídeo + medição (ruído, blocos, nitidez) + lista de campos com limites + ajustes atuais + pedido da pessoa. Resposta exigida: `{"ajustes": {...}, "explicacao": "..."}`.
- Leitura: o primeiro objeto JSON completo do texto (aceita texto antes e blocos ```json). Cada campo é testado sozinho; campo desconhecido ou de tipo errado é ignorado e listado.
- Limites aplicados: controles 0..100 (relativo −100..100), corte 0..0,45, passadas 1..5, câmera lenta ∈ {1, 2, 4, 8, 16}, fps na lista da tela, grão 1..5, pico HDR 400..4000 nits, exposição −2..2, saturação −50..50, qualidade 0..100. IA adicionada inexistente volta para Realista.
- Tempo máximo: 180 s nas APIs, 240 s no Claude Code, 300 s no Codex.
- APIs: Anthropic `POST /v1/messages` (`anthropic-version: 2023-06-01`, `max_tokens` 2048). As outras usam `POST /chat/completions` com imagens em `data:image/jpeg;base64`. **Buscar modelos** usa `GET /models`.
- Endereços padrão: Anthropic `https://api.anthropic.com/v1`, OpenAI `https://api.openai.com/v1`, Gemini `https://generativelanguage.googleapis.com/v1beta/openai`, OpenRouter `https://openrouter.ai/api/v1`, Ollama `http://localhost:11434/v1`.
- Claude Code: `claude -p --input-format stream-json --output-format stream-json --verbose --tools "" --strict-mcp-config --restricted --no-session-persistence [--model m]`; imagens e texto numa linha JSON; lê a linha `result`.
- Codex: `codex exec --skip-git-repo-check --sandbox read-only --ephemeral --color never -o resposta.txt [-m m] -i quadro1.jpg -i quadro2.jpg -i quadro3.jpg -- -`, pedido pela entrada padrão.
- Os programas são procurados no PATH e em `~/.local/bin`, `~/.claude/local`, `~/.bun/bin`, `~/.npm-global/bin`, `~/.volta/bin`, `/opt/homebrew/bin`, `/usr/local/bin` e `%APPDATA%\npm`; essas pastas entram no PATH do programa (aplicativos abertos pelo Dock não herdam o PATH do terminal).

### Placa de vídeo por sistema
- Mac: Core ML (MLProgram, processador + placa).
- Windows: DirectML, com execução em sequência e sem reaproveitamento de memória (exigência do DirectML).
- Linux: complemento WebGPU sobre Vulkan, quando a placa aparece na lista de dispositivos.
- Fora do Mac, antes de exportar, a placa e o processador rodam o mesmo bloco de teste. A placa só entra se a diferença média for menor que 0,01. Sem placa, ou com placa reprovada, o processador faz tudo.
- Janela: desenha pela placa (wgpu). Se não abrir, tenta de novo por OpenGL.

### Codificação por sistema
- Mac: H.264 e H.265 pela placa (VideoToolbox). H.264 acima de 4096 pontos usa x264.
- Windows e Linux: H.264 por x264 (preset medium), H.265 por x265 (preset fast). Nas opções de qualidade máxima, x264 slow e x265 medium. Qualidade 0..100 vira CRF de 34 a 12 (x264) ou de 36 a 12 (x265).

### Controles (`src/effects.rs`, estimados)
- Detalhe: ganho = (0,5 + d/100) × (1 − 0,8 × recuperar/100) sobre o que a IA acrescentou. 50 é neutro.
- Nitidez: máscara de 1,6 × s/100, raio 0,7 × escala, limite de ±0,12.
- Halos: aproxima cada pixel do mínimo e máximo locais da ampliação fiel.
- Compressão: filtro de blocos 8 × 8, alfa 0,02 + 0,12c, forte acima de 45.
- Ruído entre quadros: hqdn3d 5n : 4n : 9n : 8n.

### Automático (estimado)
- Três pontos do vídeo: 15%, 50% e 80%.
- Ruído = (σ − 0,5) × 9, até 85. Compressão = blocos × 45, até 80.
- Detalhe = 50 + 20 × suavidade − 0,15 × ruído, entre 30 e 75.

### Câmera lenta e quadros (`src/pipeline.rs`)
- RIFE 4.22 lite (licença MIT) cria o quadro em qualquer instante entre dois.
- Troca de cena: diferença média acima de 0,12 (estimado). Nesse caso não mistura.
- Quadro repetido: diferença abaixo de sensibilidade/100 × 0,02, até 4 seguidos (estimado).

### Estabilização (`src/stab.rs`, estimada)
- Mede blocos de 16 × 16 em quadros de 384 px, com precisão menor que um pixel, e ajusta deslocamento, rotação e zoom.
- Suavização de 0,1 s a 1,5 s conforme a força. Zoom máximo de 1,35×.
- Sensor: leitura de 0,5 quadro.

### Borrão de movimento (estimado)
- Obturador de 180°; 10 voltas de inversão na direção do movimento da câmera.

### HDR (`to_hdr`)
- Curva PQ ST 2084 e BT.2020 (norma). Branco normal a 203 nits (BT.2408). Subida só acima de 50% do sinal linear (estimado).

### Grão (estimado)
- Amplitude 0,14 × quantidade/100, mais forte nos meios-tons.

## Medido neste Mac (M5, 16 GB)
- 640 × 360 → 1280 × 720: cerca de 15 quadros por segundo.
- 1920 × 1080 → 3840 × 2160: cerca de 1,6 quadro por segundo, 2,7 GB de memória.
- Tremor de teste: desvio de 2,64 px caiu para 0,64 px.
- Cor média preservada: diferença menor que 0,7 em 255.
