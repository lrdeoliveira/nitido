# Nítido

Aplicativo que melhora vídeos com IA aberta, sem enviar nada para a internet. Roda no Mac, no Windows e no Linux.

Amplia até 8K, limpa ruído e compressão, estabiliza, desfaz borrão da câmera, cria câmera lenta e quadros novos, converte para HDR e grava em H.264, H.265, ProRes, AV1, VP9, DNxHR, FFV1 ou sequência de imagens. Também aceita outras IAs de ampliação ou limpeza (**Adicionar IA…**).

## Usar

| Sistema | Baixe | Abra |
| --- | --- | --- |
| Mac (Apple Silicon) | `Nítido.app` | Arraste para Aplicativos. Precisa do FFmpeg (`brew install ffmpeg`) ou de `ffmpeg`, `ffprobe` e `ffplay` em `Nítido.app/Contents/Resources` |
| Windows 10/11 64 bits | `Nitido-1.1.0-Windows-instalador.exe` ou o `.zip` portátil | O instalador cria os atalhos e instala o Visual C++ da Microsoft se faltar |
| Linux 64 bits | `Nitido-1.1.0-x86_64.AppImage` ou o `.tar.gz` | Dê permissão de execução e abra. No `.tar.gz`, `./instalar.sh` põe no menu |

FFmpeg e a IA já vêm juntos no Windows e no Linux.

Atalhos: espaço toca, ← → andam um quadro, I e O marcam o trecho, 1 a 4 trocam a vista, ⌘O/Ctrl+O importa, ⌘P/Ctrl+P processa a prévia, ⌘E/Ctrl+E exporta.

Preferências, presets e IAs adicionadas: `~/Library/Application Support/Nitido` (Mac), `%APPDATA%\Nitido` (Windows), `~/.config/nitido` (Linux). A variável `NITIDO_DADOS` troca essa pasta. Prévias ficam na pasta temporária e somem ao sair.

### Adicionar IA

Em **Modelo → Adicionar IA…**, ou em Preferências, escolha um arquivo `.onnx` de ampliação ou limpeza de imagem (precisão fp32, entrada 1 × 3 × altura × largura com tamanho livre). O Nítido testa o arquivo com imagens pequenas e descobre:

- quantas vezes ele amplia (1× a 8×);
- se trabalha com valores de 0 a 1 ou de 0 a 255;
- se largura e altura precisam ser múltiplas de 2, 4, 8, 16, 32 ou 64.

Arquivos que não devolvem a mesma imagem melhorada são recusados com o motivo. Arquivos `.pth` e `.safetensors` precisam ser convertidos para ONNX antes. Use só IAs que você tem o direito de usar.

## Compilar

- **Mac:** `cargo build --release`; `./empacotar.sh` cria `dist/Nítido.app`.
- **Windows e Linux, a partir do Mac:** `./empacotar-outros.sh` (ferramentas listadas no começo do script) cria `dist/windows`, `dist/linux`, o `.zip` e o `.tar.gz`. O instalador sai de `instalador.nsi` (NSIS) e o AppImage de `appimage.sh`.
- **Testar:** `cargo test --release`. As IAs de teste de `testes/` são geradas por `testes/gerar.py`.
- **Foto da janela:** `nitido --screenshot foto.png [vídeo]`. `NITIDO_DESENHO=glow` força o desenho por OpenGL.
- **Sem janela:** `nitido --export entrada saída [ajustes.json]`.
- **Adicionar IA pelo terminal:** `nitido --adicionar-ia arquivo.onnx`.
- **Diagnóstico:** `nitido --diagnostico` mostra onde estão o FFmpeg, a IA e os dados, quais placas a IA encontrou e se a placa passou na conferência contra o processador.

## Licenças

Os modelos em `models/` são Real-ESRGAN (BSD-3) e RIFE (MIT), com as licenças ao lado. A fonte Inter usa a SIL Open Font License. Os pacotes de Windows e Linux trazem o FFmpeg (GPL v3, programa separado) e o ONNX Runtime (MIT), com as licenças na pasta `licencas`.

Funcionamento e valores: `MECHANICS.md`. Comparação com o original: `COMPARACAO.md`.
