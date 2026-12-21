#!/bin/sh
# Monta as versões para Windows e Linux a partir do Mac.
#
# Precisa da pasta de ferramentas, indicada na variável NITIDO_FERRAMENTAS, com:
#   rustup com os alvos x86_64-pc-windows-gnullvm e x86_64-unknown-linux-gnu, llvm-mingw, zig, cargo-zigbuild,
#   FFmpeg (BtbN, gpl-shared) para win64 e linux64, ONNX Runtime 1.31 para Linux, o complemento WebGPU,
#   ONNX Runtime DirectML 1.24.4, DirectML 1.15.4 e o vc_redist.x64.exe da Microsoft.
# Saída em dist/: pastas prontas, um .zip para Windows e um .tar.gz para Linux.
# O instalador do Windows (NSIS) e o AppImage são montados por instalador.nsi e appimage.sh.
# SO=windows ou SO=linux monta só um deles.
set -e
cd "$(dirname "$0")"
F=${NITIDO_FERRAMENTAS:?defina NITIDO_FERRAMENTAS com a pasta de ferramentas (veja o começo deste script)}
. "$F/env.sh"
export PATH="$F/zb/cargo-zigbuild-aarch64-apple-darwin:$PATH"
# Tira os caminhos deste computador de dentro do programa: as mensagens de erro guardam o caminho
# de cada arquivo de código, o que exporia o nome do usuário e das pastas no programa publicado.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~ --remap-path-prefix=$PWD=nitido --remap-path-prefix=$F=ferramentas"
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

SO=${SO:-todos}
OUT=target/cruzado

licencas() {
  mkdir -p "$1"
  cp models/LICENCA-ampliacao.txt "$1/Real-ESRGAN.txt"
  cp models/LICENCA-interpolacao.txt "$1/RIFE.txt"
  cp fonts/LICENCA-Inter.txt "$1/Inter.txt"
  cp recursos/terceiros.txt "$1/Bibliotecas-de-programacao.txt"
  cat > "$1/LEIA-ME.txt" <<'T'
O Nítido usa estes trabalhos abertos, cada um com a sua licença nesta pasta
(a mesma lista aparece no programa, em Preferências > Créditos e licenças):
- Real-ESRGAN (Xintao Wang, BSD 3-Clause): redes de ampliação embutidas no programa.
- RIFE 4.22 lite (hzwer, MIT; ONNX publicado por square-zero-labs): rede de movimento embutida.
- ONNX Runtime (Microsoft, MIT) e os avisos de terceiros dele: roda as redes neurais.
- FFmpeg 9.1 (GPL v3, compilação de github.com/BtbN/FFmpeg-Builds): lê e grava os vídeos.
  É um programa separado, guardado na pasta "ferramentas". O código-fonte está em https://ffmpeg.org
  e as receitas desta compilação em https://github.com/BtbN/FFmpeg-Builds.
- Fonte Inter (SIL Open Font License 1.1).
- Bibliotecas-de-programacao.txt: as bibliotecas que vão dentro do programa, com as licenças.
- Claude, Codex, Gemini, OpenAI, OpenRouter e Ollama não vêm com o Nítido: o assistente só
  conversa com o que você instalou ou configurou. Os nomes são marcas dos seus donos.
T
}

# ---------- Windows ----------
if [ "$SO" != linux ]; then
cargo build --release --target x86_64-pc-windows-gnullvm
W=dist/windows/Nitido
rm -rf dist/windows && mkdir -p "$W/ia" "$W/ferramentas"
cp "$OUT/x86_64-pc-windows-gnullvm/release/nitido.exe" "$W/Nitido.exe"
cp "$F/dml-ort/runtimes/win-x64/native/onnxruntime.dll" "$W/ia/"
cp "$F/directml/bin/x64-win/DirectML.dll" "$W/ia/"
cp "$F"/ff-win/*/bin/*.exe "$F"/ff-win/*/bin/*.dll "$W/ferramentas/"
licencas "$W/licencas"
cp "$F"/ff-win/*/LICENSE.txt "$W/licencas/FFmpeg.txt"
cp "$F/dml-ort/LICENSE" "$W/licencas/ONNX-Runtime.txt"
cp "$F/dml-ort/ThirdPartyNotices.txt" "$W/licencas/ONNX-Runtime-terceiros.txt"
cp "$F/directml/LICENSE.txt" "$W/licencas/DirectML.txt"
cp "$F/directml/ThirdPartyNotices.txt" "$W/licencas/DirectML-terceiros.txt"
cp recursos/nitido.ico "$W/"
cat > "$W/LEIA-ME.txt" <<'T'
Nítido para Windows 10 e 11 (64 bits)

Abra Nitido.exe. A versão com instalador já faz tudo sozinha.

Na versão portátil (este .zip), se o Windows disser que falta MSVCP140.dll ou VCRUNTIME140.dll,
instale o "Microsoft Visual C++ Redistributable" (vc_redist.x64.exe) do site da Microsoft.

A placa de vídeo é usada pelo DirectML quando ela tem DirectX 12. Sem ela, o processador faz tudo.
T
cp "$F/baixados/vc_redist.x64.exe" dist/windows/
(cd dist/windows && rm -f "../Nitido-$V-Windows-portatil.zip" && zip -qr -9 "../Nitido-$V-Windows-portatil.zip" Nitido)
fi

# ---------- Linux ----------
if [ "$SO" != windows ]; then
cargo-zigbuild zigbuild --release --target x86_64-unknown-linux-gnu.2.28
A=dist/linux/Nitido
rm -rf dist/linux && mkdir -p "$A/usr/bin" "$A/usr/lib/nitido/ia" "$A/usr/lib/nitido/ferramentas/bin" "$A/usr/lib/nitido/ferramentas/lib"
cp "$OUT/x86_64-unknown-linux-gnu/release/nitido" "$A/usr/bin/nitido"
cp "$F"/ort-linux/*/lib/libonnxruntime.so.1.31.0 "$A/usr/lib/nitido/ia/libonnxruntime.so.1"
cp "$F/ep/runtimes/linux-x64/native/libonnxruntime_providers_webgpu.so" "$A/usr/lib/nitido/ia/"
cp "$F"/ff-linux/*/bin/ffmpeg "$F"/ff-linux/*/bin/ffprobe "$F"/ff-linux/*/bin/ffplay "$A/usr/lib/nitido/ferramentas/bin/"
for f in "$F"/ff-linux/*/lib/lib*.so.*.*.*; do
  b=$(basename "$f"); cp "$f" "$A/usr/lib/nitido/ferramentas/lib/$(echo "$b" | sed 's/\(\.so\.[0-9]*\)\..*/\1/')"
done
licencas "$A/usr/share/doc/nitido"
cp "$F"/ff-linux/*/LICENSE.txt "$A/usr/share/doc/nitido/FFmpeg.txt"
cp "$F"/ort-linux/*/LICENSE "$A/usr/share/doc/nitido/ONNX-Runtime.txt"
cp "$F"/ort-linux/*/ThirdPartyNotices.txt "$A/usr/share/doc/nitido/ONNX-Runtime-terceiros.txt"
cp "$F/ep/LICENSE" "$A/usr/share/doc/nitido/ONNX-Runtime-WebGPU.txt"
cp "$F/ep/ThirdPartyNotices.txt" "$A/usr/share/doc/nitido/ONNX-Runtime-WebGPU-terceiros.txt"
mkdir -p "$A/usr/share/applications" "$A/usr/share/icons/hicolor/256x256/apps"
cat > "$A/usr/share/applications/nitido.desktop" <<'T'
[Desktop Entry]
Type=Application
Name=Nítido
Comment=Melhora vídeos com IA: amplia, limpa, estabiliza e cria câmera lenta
Exec=nitido %F
Icon=nitido
Terminal=false
Categories=AudioVideo;Video;
MimeType=video/mp4;video/quicktime;video/x-matroska;video/webm;video/x-msvideo;video/mpeg;
StartupWMClass=nitido
T
cp recursos/nitido.png "$A/usr/share/icons/hicolor/256x256/apps/nitido.png"
# Peças do AppImage: o lançador e cópias do atalho e do ícone na raiz.
cp "$A/usr/share/applications/nitido.desktop" "$A/nitido.desktop"
cp recursos/nitido.png "$A/nitido.png"
cat > "$A/AppRun" <<'T'
#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/bin/nitido" "$@"
T
chmod +x "$A/AppRun"
cat > "$A/instalar.sh" <<'T'
#!/bin/sh
# Coloca o Nítido no menu de aplicativos desta pessoa (sem precisar de senha de administrador).
set -e
HERE=$(dirname "$(readlink -f "$0")")
D=${XDG_DATA_HOME:-$HOME/.local/share}
mkdir -p "$D/applications" "$D/icons/hicolor/256x256/apps"
sed "s#^Exec=nitido#Exec=\"$HERE/usr/bin/nitido\"#" "$HERE/nitido.desktop" > "$D/applications/nitido.desktop"
cp "$HERE/nitido.png" "$D/icons/hicolor/256x256/apps/nitido.png"
echo "Pronto: o Nítido está no menu de aplicativos."
T
chmod +x "$A/instalar.sh"
cat > "$A/LEIA-ME.txt" <<'T'
Nítido para Linux (64 bits, glibc 2.28 ou mais nova: Ubuntu 20.04, Debian 10, Fedora 29 e seguintes)

Abra o arquivo AppRun, ou rode ./instalar.sh uma vez para o Nítido aparecer no menu.
A placa de vídeo entra pelo Vulkan quando o sistema tem libvulkan1; sem ela, o processador faz tudo.
As janelas de escolher arquivo usam o xdg-desktop-portal, que vem nos ambientes GNOME, KDE e similares.
T
(cd dist/linux && COPYFILE_DISABLE=1 tar -czf "../Nitido-$V-Linux-x86_64.tar.gz" Nitido)
fi
ls -la dist
