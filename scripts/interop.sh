#!/bin/sh
# Opens the files Loki 3D writes in programs other than Loki 3D: USD in Pixar's own USD library (the one usdview reads
# files with; usdview itself is a window and needs Qt) and glTF in Godot. CI runs it (.github/workflows/interop.yml).
# It downloads both programs, so it isn't part of scripts/check.sh. Needs curl, unzip, sha512sum and python3 with venv.
set -eu
cd "$(dirname "$0")/.."
out="$PWD/target/interop"
rm -rf "$out"
mkdir -p "$out/files"

cargo run --locked -p l3d-io --example interop_samples -- "$out/files"

# USD: Pixar's library at a pinned version, checked against its hash.
python3 -m venv "$out/venv"
"$out/venv/bin/pip" install --quiet --require-hashes -r scripts/interop/requirements.txt
"$out/venv/bin/python" -I scripts/interop/check_usd.py "$out"/files/*.usd*

# glTF: Godot at a pinned release, checked against the release's own SHA-512 list.
godot_version=4.5.1-stable
godot=Godot_v${godot_version}_linux.x86_64
release=https://github.com/godotengine/godot/releases/download/$godot_version
curl -sSfL --retry 3 -o "$out/$godot.zip" "$release/$godot.zip"
curl -sSfL --retry 3 -o "$out/SHA512-SUMS.txt" "$release/SHA512-SUMS.txt"
(cd "$out" && grep " $godot.zip\$" SHA512-SUMS.txt | sha512sum -c -)
unzip -q "$out/$godot.zip" -d "$out"
mkdir -p "$out/godot-project"
printf 'config_version=5\n' > "$out/godot-project/project.godot"
"$out/$godot" --headless --path "$out/godot-project" --script "$PWD/scripts/interop/check_gltf.gd" -- "$out"/files/*.glb
