# Nítido × programa original

A comparação usa só o que foi possível ler do instalador original (versão 6.1.3 para Windows), sem executá-lo: a lista de arquivos e o código do próprio instalador (veja `MECHANICS.md`). O conteúdo dos arquivos está cifrado. Por isso as colunas do original dizem **o que existe**, não **como funciona** nem **com que qualidade**.

| Recurso | Original (pelo índice do instalador) | Nítido 1.2 |
| --- | --- | --- |
| Sistemas | Só Windows 64 bits (este instalador) | Mac (Apple Silicon), Windows 10/11 64 bits, Linux 64 bits |
| Conta e internet | Tem `login.exe` e `cloudprocessing.dll`: entra com conta e processa na nuvem | Sem conta. Tudo no computador, nada sai dele |
| Modelos de IA | 70 arquivos de descrição em 34 famílias: ampliação, desentrelaçamento, interpolação, estabilização, HDR, borrão e detalhe | 2 de ampliação embutidos (realista e animação, Real-ESRGAN) e 1 de interpolação (RIFE 4.22) |
| Adicionar IAs | Baixa os modelos do próprio fabricante | **Adicionar IA…**: qualquer IA de ampliação ou limpeza em ONNX (fp32), de 1× a 8×. O Nítido testa o arquivo, descobre a escala, a faixa de valores e o tamanho exigido |
| Ajuste por pedido em texto | Não aparece no índice | **Assistente de IA**: Claude, Codex (pelas assinaturas), APIs da Anthropic, OpenAI, Gemini e OpenRouter, Ollama local ou outro compatível. Olha 3 quadros e muda os ajustes; dá para desfazer |
| Desentrelaçar | Famílias de IA próprias | Filtros bwdif e, para telecine, fieldmatch, yadif e decimate |
| Câmera lenta e fps | Famílias de IA próprias | RIFE, mistura ou repetição de quadros. Até 16×, troca de quadros repetidos |
| Estabilização | IA de pose da câmera | Medição de movimento por blocos, suavização e corte ou quadro inteiro (método próprio) |
| Borrão de movimento | Família de IA própria | Inversão do borrão da câmera (método próprio) |
| HDR | Família de IA própria | Curva PQ (ST 2084), BT.2020 e metadados HDR10 |
| Presets | 9 | Os mesmos 9 (nomes traduzidos), mais os da pessoa |
| Prévia | mpv | Prévia lado a lado, dividida ou alternada, com som |
| Exportação | FFmpeg e tabelas de codificadores (conteúdo cifrado) | FFmpeg: H.264, H.265, ProRes, AV1, VP9, DNxHR, FFV1 e sequências PNG, TIFF, JPEG e EXR |
| Placa de vídeo | Não dá para saber (conteúdo cifrado) | Mac: Core ML · Windows: DirectML (DirectX 12) · Linux: WebGPU sobre Vulkan. A placa trabalha junto com o processador e, fora do Mac, o resultado dela é conferido contra o do processador antes de começar |

## O que não dá para comparar

- Qualidade de imagem: os modelos do original estão cifrados e não foram executados.
- Velocidade: o original não foi executado.
- Fórmulas dos controles: ficam dentro do programa cifrado.

Um instalador oficial, baixado pela pessoa no site do fabricante, permitiria comparar de verdade.

## As três versões do Nítido entre si

O código é o mesmo. Muda só o que depende do sistema:

| | Mac | Windows | Linux |
| --- | --- | --- | --- |
| IA | Embutida (ONNX Runtime 1.31) | Pasta `ia` (ONNX Runtime 1.24.4 com DirectML) | Pasta `ia` (ONNX Runtime 1.31 e complemento WebGPU) |
| H.264 e H.265 rápidos | Codificador da placa (VideoToolbox) | x264 e x265 | x264 e x265 |
| FFmpeg | Homebrew ou dentro do app | Pasta `ferramentas` (vem junto) | Pasta `ferramentas` (vem junto) |
| Preferências e IAs adicionadas | `~/Library/Application Support/Nitido` | `%APPDATA%\Nitido` | `~/.config/nitido` |
| Cofre das chaves do assistente | Chaves (Keychain) | Gerenciador de Credenciais | Secret Service (GNOME Chaves, KWallet) |
| Atalhos | ⌘O, ⌘P, ⌘E | Ctrl+O, Ctrl+P, Ctrl+E | Ctrl+O, Ctrl+P, Ctrl+E |
| Pacote | `Nítido.app` | Instalador `.exe` e `.zip` portátil | AppImage e `.tar.gz` |
