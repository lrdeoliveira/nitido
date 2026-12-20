#!/bin/sh
# Monta o AppImage a partir de dist/linux/Nitido (criado por empacotar-outros.sh).
# Precisa de mksquashfs (pacote squashfs-tools) e do runtime do AppImage (type2-runtime, x86_64),
# no caminho dado por RUNTIME_APPIMAGE.
set -e
cd "$(dirname "$0")"
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
R=${RUNTIME_APPIMAGE:?informe o caminho do runtime-x86_64 em RUNTIME_APPIMAGE}
S=$(mktemp)
mksquashfs dist/linux/Nitido "$S" -root-owned -noappend -no-xattrs -comp zstd -quiet
cat "$R" "$S" > "dist/Nitido-$V-x86_64.AppImage"
chmod +x "dist/Nitido-$V-x86_64.AppImage"
rm -f "$S"
ls -la "dist/Nitido-$V-x86_64.AppImage"
