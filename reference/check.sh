#!/usr/bin/env bash
# Encode with the real program, decode with the reference decoder, compare.
#
#     reference/check.sh path/to/pellicula
set -euo pipefail

pellicula=$(realpath "$1")
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

mkdir -p album/sub
head -c 200000 /dev/urandom > album/sub/photo.raw
seq 1 5000 > album/notes.txt
: > album/empty
echo "a passphrase for the reference check" > pw
"$pellicula" keygen my.key > /dev/null

"$pellicula" encode album cell4.mp4 -R my.key.pub > /dev/null
"$pellicula" encode album cell8.mp4 --passphrase-file pw --preset safe > /dev/null
"$pellicula" encode album cell16.mp4 -R my.key.pub --cell 16 --hold 1 \
    --group-data 40 --group-parity 8 --volume-frames 150 > /dev/null

python "$here/decode.py" cell4.mp4 out4 --identity my.key
python "$here/decode.py" cell8.mp4 out8 --passphrase-file pw
python "$here/decode.py" cell16.*.mp4 out16 --identity my.key
for out in out4 out8 out16; do
    diff -r album "$out/album"
done
echo "reference decoder agrees with pellicula on $(ls cell*.mp4 | wc -l) videos"
