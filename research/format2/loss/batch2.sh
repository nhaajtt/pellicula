#!/usr/bin/env bash
cd "$(dirname "$0")"
S1080="-vf scale=-2:1080:flags=bicubic,format=yuv420p"
S720="-vf scale=-2:720:flags=bicubic,format=yuv420p"
for c in 45 55 63; do ./run.sh fast-vp9-1080-$c fast.mp4 $S1080 -c:v libvpx-vp9 -deadline good -cpu-used 4 -row-mt 1 -b:v 0 -crf $c -threads 4; done
for c in 50 63; do ./run.sh fast-av1-1080-$c fast.mp4 $S1080 -c:v libsvtav1 -preset 8 -crf $c -svtav1-params lp=4; done
# faults on the fast stream, re-encoded at a comfortable 20 Mbit/s so only the fault shows
Q="-c:v libx264 -preset fast -crf 12 -threads 4 -pix_fmt yuv420p"
./run.sh fault-fps25 fast.mp4 -r 25 $Q
./run.sh fault-fps15 fast.mp4 -r 15 $Q
./run.sh fault-cut-start fast.mp4 -ss 3.4 $Q
./run.sh fault-cut-end fast.mp4 -t 30 $Q
./run.sh fault-cut-mid fast.mp4 -filter_complex "[0:v]split[a][b];[a]trim=0:10,setpts=PTS-STARTPTS[x];[b]trim=17,setpts=PTS-STARTPTS[y];[x][y]concat=n=2:v=1:a=0" $Q
