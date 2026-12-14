#!/usr/bin/env bash
# source videos for the loss-pattern measurement
set -e
P=${PELLICULA:-pellicula}
cd "$(dirname "$0")"
echo "pw" > pw.txt
[ -f src/fast.mp4 ] || $P --sandbox off encode src/rnd.bin src/fast.mp4 -P pw.txt -s fast -f
[ -f src/safe.mp4 ] || $P --sandbox off encode src/small.bin src/safe.mp4 -P pw.txt -s safe -f
ls -la src
