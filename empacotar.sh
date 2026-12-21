#!/bin/sh
# Monta o Nítido.app em app/dist a partir do programa compilado.
set -e
cd "$(dirname "$0")"
cargo build --release
A="dist/Nítido.app/Contents"
mkdir -p "$A/MacOS" "$A/Resources" dist/icone.iconset
cp target/release/nitido "$A/MacOS/nitido"
./target/release/nitido --icon dist/icone.png
for s in 16 32 128 256; do
  sips -z $s $s dist/icone.png --out "dist/icone.iconset/icon_${s}x${s}.png" >/dev/null
  d=$((s * 2))
  sips -z $d $d dist/icone.png --out "dist/icone.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns dist/icone.iconset -o "$A/Resources/icone.icns"
# Licenças: o ONNX Runtime vai embutido no programa do Mac; o FFmpeg não vai (é o que a pessoa instalou).
L="$A/Resources/licencas"
mkdir -p "$L"
cp models/LICENCA-ampliacao.txt "$L/Real-ESRGAN.txt"
cp models/LICENCA-interpolacao.txt "$L/RIFE.txt"
cp fonts/LICENCA-Inter.txt "$L/Inter.txt"
cp recursos/licencas/onnxruntime.txt "$L/ONNX-Runtime.txt"
cp recursos/licencas/onnxruntime-terceiros.txt "$L/ONNX-Runtime-terceiros.txt"
cp recursos/terceiros.txt "$L/Bibliotecas-de-programacao.txt"
cat > "$A/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Nítido</string>
<key>CFBundleDisplayName</key><string>Nítido</string>
<key>CFBundleIdentifier</key><string>local.nitido.video</string>
<key>CFBundleExecutable</key><string>nitido</string>
<key>CFBundleIconFile</key><string>icone</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>1.3.0</string>
<key>CFBundleVersion</key><string>4</string>
<key>CFBundleDevelopmentRegion</key><string>pt-BR</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>LSApplicationCategoryType</key><string>public.app-category.video</string>
</dict></plist>
P
codesign --force --sign - "dist/Nítido.app"
echo "Pronto: dist/Nítido.app"
