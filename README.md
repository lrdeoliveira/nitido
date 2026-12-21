# Nítido

Aplicativo que melhora vídeos com IA aberta, no próprio computador. Roda no Mac, no Windows e no Linux. Nada sai do computador, a não ser que você ligue o assistente de IA e clique em **Ajustar**.

Amplia até 8K, limpa ruído e compressão, estabiliza, desfaz borrão da câmera, cria câmera lenta e quadros novos, converte para HDR e grava em H.264, H.265, ProRes, AV1, VP9, DNxHR, FFV1 ou sequência de imagens. Tem um **Assistente de IA**: você escreve o que quer e o Claude, o Codex, o Ollama ou outra IA que já estiver no computador olha o vídeo e escolhe os ajustes.

## Usar

Baixe em [Releases](https://github.com/lrdeoliveira/nitido/releases/latest). `SHA256SUMS.txt` confere os arquivos (`shasum -a 256 -c SHA256SUMS.txt`).

| Sistema | Baixe | Abra |
| --- | --- | --- |
| Mac (Apple Silicon) | `Nitido-1.3.1-Mac-AppleSilicon.zip` | Descompacte e arraste `Nítido.app` para Aplicativos. Na primeira vez, clique com o botão direito em **Abrir** (o app não é autenticado pela Apple; se o Mac disser que está danificado, rode `xattr -dr com.apple.quarantine /Applications/Nítido.app`). Precisa do FFmpeg (`brew install ffmpeg`) ou de `ffmpeg`, `ffprobe` e `ffplay` em `Nítido.app/Contents/Resources` |
| Windows 10/11 64 bits | `Nitido-1.3.1-Windows-instalador.exe` ou o `.zip` portátil | O instalador cria os atalhos e instala o Visual C++ da Microsoft se faltar |
| Linux 64 bits | `Nitido-1.3.1-x86_64.AppImage` ou o `.tar.gz` | Dê permissão de execução e abra. No `.tar.gz`, `./instalar.sh` põe no menu |

FFmpeg e a IA já vêm juntos no Windows e no Linux.

Atalhos: espaço toca, ← → andam um quadro, I e O marcam o trecho, 1 a 4 trocam a vista, ⌘O/Ctrl+O importa, ⌘P/Ctrl+P processa a prévia, ⌘E/Ctrl+E exporta.

Preferências e presets: `~/Library/Application Support/Nitido` (Mac), `%APPDATA%\Nitido` (Windows), `~/.config/nitido` (Linux). A variável `NITIDO_DADOS` troca essa pasta. Prévias ficam na pasta temporária e somem ao sair.

### Assistente de IA

Fica no alto do painel de ajustes: a IA escolhida, o campo **O que você quer?** e o botão **Ajustar com …**.

Ao abrir, o Nítido procura sozinho as IAs que já estão no computador (sem mandar nada para fora e sem gastar):

- Claude Code e Codex instalados (programas `claude` e `codex`);
- Ollama rodando (`localhost:11434` ou `OLLAMA_HOST`) e os modelos dele que enxergam imagens;
- chaves de API guardadas no cofre do sistema ou nas variáveis de ambiente.

Se você ainda não escolheu nenhuma, ele usa a primeira entre Claude Code, Codex e Ollama. **APIs que cobram por uso nunca são escolhidas sozinhas**: aparecem na lista e só entram se você escolher. Depois que você escolhe, a procura não troca mais. **Procurar de novo** refaz a busca; **Configurar** mostra o que foi encontrado e permite escolher à mão:

| Provedor | Custo | O que precisa |
| --- | --- | --- |
| Claude (Claude Code) | Sua assinatura | Programa `claude` instalado e conectado à sua conta |
| Codex (Codex CLI) | Sua assinatura | Programa `codex` instalado e conectado à sua conta |
| Claude (API da Anthropic), OpenAI, Gemini, OpenRouter | Por uso, em US$, na sua conta | Chave da API e modelo (o botão **Buscar modelos** lista os da conta sem gastar) |
| Ollama | Grátis, no computador | Ollama rodando e um modelo que enxerga imagens (ex.: `qwen2.5vl`, `llava`) |
| Outro compatível com OpenAI | Depende do serviço | Endereço `…/v1`, modelo e, se precisar, chave |

Depois escreva o pedido (ex.: "tire o ruído sem perder a pele e deixe em 4K") e clique em **Ajustar com …**. O Nítido manda 3 quadros reduzidos (até 768 pontos de largura, em 15%, 50% e 80% do vídeo), os dados técnicos, a medição de ruído e nitidez, os ajustes atuais e o pedido. A IA devolve os ajustes; o Nítido aceita só campos que existem, põe cada número dentro do limite da tela e mostra a explicação. **Desfazer** volta ao que estava.

- As chaves ficam no cofre de senhas do sistema (Chaves do Mac, Gerenciador de Credenciais do Windows, Secret Service no Linux), nunca no arquivo de preferências. Também valem as variáveis `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY` e `NITIDO_IA_CHAVE` (outro compatível).
- Claude Code roda sem ferramentas, sem servidores MCP e sem guardar a conversa. Codex roda em modo só leitura e efêmero. Os dois rodam numa pasta temporária vazia.
- Se o provedor falhar, o Nítido mostra o motivo e não troca por outro sozinho.

## Compilar

- **Mac:** `cargo build --release`; `./empacotar.sh` cria `dist/Nítido.app`.
- **Windows e Linux, a partir do Mac:** `NITIDO_FERRAMENTAS=pasta ./empacotar-outros.sh` (ferramentas listadas no começo do script) cria `dist/windows`, `dist/linux`, o `.zip` e o `.tar.gz`. O instalador sai de `instalador.nsi` (NSIS) e o AppImage de `appimage.sh`.
- **Testar:** `cargo test --release`.
- **Foto da janela:** `nitido --screenshot foto.png [vídeo]`. `NITIDO_DESENHO=glow` força o desenho por OpenGL.
- **Sem janela:** `nitido --export entrada saída [ajustes.json]`.
- **IAs encontradas:** `nitido --detectar` lista o que a procura acha (com `*` a que seria escolhida sozinha).
- **Assistente pelo terminal:** `nitido --ajustar vídeo "pedido"` usa a IA das preferências (ou a encontrada sozinha) e mostra o que mudou.
- **Testar o assistente sem gastar:** `testes/assistente/testar.sh caminho/do/nitido vídeo.mp4` usa um servidor e programas falsos.
- **Se o Nítido fechar sozinho:** o motivo fica em `erros.log`, na pasta de preferências. Mande esse arquivo junto com o relato.
- **Acessibilidade:** as dicas dos controles são desenhadas pelo próprio Nítido e também vão para o leitor de tela. `NITIDO_ACESSIBILIDADE=1` liga a árvore de acessibilidade desde a abertura, para testar como fica com um leitor de tela ou outro programa lendo a janela.
- **Diagnóstico:** `nitido --diagnostico` mostra onde estão o FFmpeg, a IA e os dados, quais placas a IA encontrou e se a placa passou na conferência contra o processador.

## Licenças

A lista completa fica no programa, em **Preferências → Créditos e licenças**, e nos pacotes (pasta `licencas` no Windows, `usr/share/doc/nitido` no Linux, `Contents/Resources/licencas` no Mac):

- Real-ESRGAN (Xintao Wang, BSD 3-Clause): redes de ampliação em `models/`.
- RIFE 4.22 lite (hzwer, MIT), no ONNX publicado por square-zero-labs: rede de movimento.
- ONNX Runtime (Microsoft, MIT, com os avisos de terceiros): embutido no Mac (1.31.0), na pasta `ia` no Windows (1.24.4 + DirectML 1.15.4) e no Linux (1.31.0 + complemento WebGPU 0.6.0).
- FFmpeg 9.1 (GPL v3): programa separado, vem junto só no Windows e no Linux. No Mac o Nítido usa o FFmpeg que você instalou.
- Fonte Inter (SIL Open Font License 1.1).
- As 425 bibliotecas de programação que entram no programa, com o texto de licença de cada uma: `recursos/terceiros.json` e `recursos/terceiros.txt`, gerados por `python3 -I licencas.py` (rode de novo quando o `Cargo.lock` mudar). Os textos de licença das partes principais ficam em `recursos/licencas/`.

Funcionamento e valores: `MECHANICS.md`. Comparação com o original: `COMPARACAO.md`.
