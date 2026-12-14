#!/usr/bin/env bash
# usage: run.sh NAME SOURCE ffmpeg-output-args...   -> out/NAME.txt (lossmap lines)
set -e
cd "$(dirname "$0")"
name=$1; src=$2; shift 2
L=${LOSSMAP:-./lossmap}
[ -f out/$name.txt ] && exit 0
ffmpeg -v error -y -threads 4 -i src/$src "$@" -an tmp-$name.mkv
ffmpeg -v error -threads 4 -i tmp-$name.mkv -vf scale=1920:1080:flags=bicubic -f rawvideo -pix_fmt gray - | $L > out/$name.txt
size=$(stat -c %s tmp-$name.mkv); dur=$(ffprobe -v error -show_entries format=duration -of csv=p=0 tmp-$name.mkv)
echo "$name $size $dur" >> out/_sizes.txt
rm -f tmp-$name.mkv
