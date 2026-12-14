#!/usr/bin/env bash
cd "$(dirname "$0")"
x264() { # kbps
  echo "-c:v libx264 -preset medium -b:v $1k -maxrate $1k -bufsize $1k -threads 4"; }
S1080="-vf scale=-2:1080:flags=bicubic,format=yuv420p"
S720="-vf scale=-2:720:flags=bicubic,format=yuv420p"
# fast preset (cell 4, hold 1): near the cliff (11 Mbit/s at 1080p)
for k in 6000 9000 11000 14000; do ./run.sh fast-h264-1080-$k fast.mp4 $S1080 $(x264 $k); done
for k in 15000 21000; do ./run.sh fast-h264-720-$k fast.mp4 $S720 $(x264 $k); done
# safe preset (cell 8, hold 3): cliff 1.2 Mbit/s at 1080p
for k in 700 1000 1300; do ./run.sh safe-h264-1080-$k safe.mp4 $S1080 $(x264 $k); done
for k in 2000 3000; do ./run.sh safe-h264-720-$k safe.mp4 $S720 $(x264 $k); done
