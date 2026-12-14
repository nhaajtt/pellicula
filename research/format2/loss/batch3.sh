#!/usr/bin/env bash
cd "$(dirname "$0")"
x264() { echo "-c:v libx264 -preset medium -b:v $1k -maxrate $1k -bufsize $1k -threads 4"; }
S1080="-vf scale=-2:1080:flags=bicubic,format=yuv420p"
S720="-vf scale=-2:720:flags=bicubic,format=yuv420p"
for k in 9500 10000 10500; do ./run.sh fast-h264-1080-$k fast.mp4 $S1080 $(x264 $k); done
for k in 17000 18000 19000 20000; do ./run.sh fast-h264-720-$k fast.mp4 $S720 $(x264 $k); done
for k in 850 1000 1150; do ./run.sh safe-h264-1080-$k safe.mp4 $S1080 $(x264 $k); done
for k in 2400 2800; do ./run.sh safe-h264-720-$k safe.mp4 $S720 $(x264 $k); done
