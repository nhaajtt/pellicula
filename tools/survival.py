#!/usr/bin/env python3
"""Measure which presets survive which codecs at which bitrates.

    survival.py full   WORKDIR   write docs/survival.json and print a table
    survival.py check  WORKDIR   re-test the documented promises (for CI)
    survival.py table  .         print docs/survival.json as a Markdown table

Every cell encodes a sample with `pellicula`, re-encodes it the way a host
would (two-pass or capped VBV, 1080p or 720p, once or twice in a row), and
asks `pellicula verify` whether it still decodes and how much of the
protection is left. The bitrate of every re-encode is measured, not trusted.
"""
import argparse, datetime, json, os, re, subprocess, sys, shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RESULTS = ROOT / "docs" / "survival.json"
PRESETS = {"safe": 29_000, "balanced": 88_000, "fast": 350_000, "max": 700_000}  # nominal bytes per second
# Rungs from the least to the most data kept. H.264 and HEVC are asked for a
# bitrate (two-pass or capped VBV; Mbit/s). libvpx and SVT-AV1 ignored every
# way of asking for a low bitrate on this kind of picture (they stayed at 12
# to 15 Mbit/s), so they are asked for a quality instead (crf, 63 is the
# lowest); the table says what bitrate came out.
RATE = [0.6, 1.1, 1.6, 2.7, 4, 6, 8, 10.5, 14, 21, 30]
CRF = [63, 60, 57, 54, 51, 48, 45, 42, 39, 36, 33]
LADDERS = {"h264": RATE, "hevc": RATE, "vp9": CRF, "av1": CRF, "aom": CRF}


def run(args, **kw):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, **kw)


def duration(path):
    out = run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path]).stdout
    return float(out.strip())


def encoder_args(codec, setting, pass_no, log):
    kbps = int(setting * 1000)
    k = f"{kbps}k"
    if codec == "h264":
        base = ["-c:v", "libx264", "-preset", "medium", "-b:v", k, "-maxrate", k, "-bufsize", f"{kbps}k"]
    elif codec == "hevc":
        base = ["-c:v", "libx265", "-preset", "medium", "-b:v", k,
                "-x265-params", f"vbv-maxrate={kbps}:vbv-bufsize={kbps}:log-level=error"]
        return base  # one pass with VBV
    elif codec == "vp9":
        return ["-c:v", "libvpx-vp9", "-deadline", "good", "-cpu-used", "4", "-row-mt", "1", "-b:v", "0",
                "-crf", str(setting)]  # one pass, constant quality
    elif codec == "av1":
        return ["-c:v", "libsvtav1", "-preset", "8", "-crf", str(setting)]  # one pass, constant quality
    elif codec == "aom":
        return ["-c:v", "libaom-av1", "-cpu-used", "8", "-row-mt", "1", "-b:v", "0", "-crf", str(setting)]
    else:
        raise SystemExit(f"unknown codec {codec}")
    return base + ["-pass", str(pass_no), "-passlogfile", str(log)]


def reencode(src, dst, codec, setting, height):
    log = Path(str(dst) + ".log")
    scale = ["-vf", f"scale=-2:{height}:flags=bicubic,format=yuv420p"]
    # SURVIVAL_THREADS limits the cores FFmpeg uses (it takes all of them otherwise)
    threads = ["-threads", os.environ["SURVIVAL_THREADS"]] if os.environ.get("SURVIVAL_THREADS") else []
    common = ["ffmpeg", "-v", "error", "-y", *threads, "-i", src, *scale, "-an"]
    if codec != "h264":
        r = run([*common, *encoder_args(codec, setting, 0, log), dst])
        return r.returncode == 0
    r1 = run([*common, *encoder_args(codec, setting, 1, log), "-f", "null", os.devnull])
    if r1.returncode:
        return False
    r2 = run([*common, *encoder_args(codec, setting, 2, log), dst])
    for f in dst.parent.glob(dst.name + ".log*"):
        f.unlink()
    return r2.returncode == 0


def verify(pellicula, video):
    r = run([pellicula, "--sandbox", "off", "verify", video])
    text = r.stdout + r.stderr
    m = re.search(r"worst group missing (\d+) of the (\d+)", text)
    missing, total = (int(m.group(1)), int(m.group(2))) if m else (None, None)
    if "FFmpeg could not read" in text or "ffmpeg" in text.lower() and "Error while" in text:
        # FFmpeg itself refused the file: the instrument is broken, not the
        # video worn. Never record this as a result.
        raise SystemExit(f"FFmpeg could not read {video}; stopping so nothing is recorded as wear:\n{text.strip()}")
    if r.returncode == 0:
        return {"result": "ok", "missing": missing, "of": total}
    if "more than half" in text:
        return {"result": "worn", "missing": missing, "of": total}
    return {"result": "fail", "missing": missing, "of": total}


def cell(pellicula, original, work, codec, height, setting, steps):
    tag = f"{codec}-{height}-{setting}"
    first = work / f"{tag}-1.mkv"
    if not reencode(original, first, codec, setting, height):
        return {"result": "error"}
    measured = round(first.stat().st_size * 8 / duration(first) / 1e6, 2)
    out = verify(pellicula, first)
    out["measured_mbps"] = measured
    last = first
    if steps == 2 and out["result"] != "fail":
        second = work / f"{tag}-2.mkv"
        if reencode(first, second, codec, setting, height):
            two = verify(pellicula, second)
            out["twice"] = two["result"]
            out["twice_missing"] = two["missing"]
        last = second
    for f in work.glob(f"{tag}-*"):
        f.unlink()
    return out


def make_original(pellicula, work, preset, seconds):
    sample = work / f"sample-{preset}.bin"
    n = PRESETS[preset] * seconds
    import random
    random.seed(preset)
    sample.write_bytes(random.randbytes(n))
    pw = work / "pass.txt"
    pw.write_text("survival test only\n")
    video = work / f"original-{preset}.mp4"
    r = run([pellicula, "--sandbox", "off", "encode", sample, video, "-P", pw, "--preset", preset, "--force"])
    if r.returncode:
        raise SystemExit(r.stderr)
    return video


def ffmpeg_versions():
    out = run(["ffmpeg", "-version"]).stdout.splitlines()[0]
    return out


def full(pellicula, work, seconds, codecs, heights, presets):
    results = {"date": datetime.date.today().isoformat(), "ffmpeg": ffmpeg_versions(), "seconds": seconds, "cells": []}
    for preset in presets:
        original = make_original(pellicula, work, preset, seconds)
        for codec in codecs:
            ladder = LADDERS[codec]
            for height in heights:
                # Bisect for the lowest rung that still gives a clean result.
                lo, hi = 0, len(ladder) - 1
                seen = {}
                while lo < hi:
                    mid = (lo + hi) // 2
                    seen[mid] = cell(pellicula, original, work, codec, height, ladder[mid], 1)
                    print(preset, codec, height, ladder[mid], seen[mid], file=sys.stderr, flush=True)
                    if seen[mid]["result"] == "ok":
                        hi = mid
                    else:
                        lo = mid + 1
                # The cliff and the rung above it, each also after a second pass.
                for i in sorted({lo, min(lo + 1, len(ladder) - 1)}):
                    if i not in seen or seen[i]["result"] == "ok":
                        seen[i] = cell(pellicula, original, work, codec, height, ladder[i], 2)
                    print(preset, codec, height, ladder[i], seen[i], file=sys.stderr, flush=True)
                results["cells"].append({"preset": preset, "codec": codec, "height": height,
                                         "setting": "bitrate" if codec in ("h264", "hevc") else "crf",
                                         "cliff": ladder[lo] if seen[lo]["result"] == "ok" else None,
                                         "rungs": {str(ladder[i]): v for i, v in sorted(seen.items())}})
        original.unlink()
    return results


def promises_from(results):
    """One rung above the cliff for H.264, the codec the README names."""
    out = []
    for c in results["cells"]:
        if c["codec"] != "h264" or c["cliff"] is None:
            continue
        ladder = LADDERS[c["codec"]]
        i = ladder.index(c["cliff"])
        if i + 1 < len(ladder):
            above = c["rungs"].get(str(ladder[i + 1]))
            if above and above["result"] == "ok" and above.get("twice") in (None, "ok"):
                out.append({"preset": c["preset"], "codec": c["codec"], "height": c["height"],
                            "setting": ladder[i + 1]})
    return out


def table():
    """Markdown for docs/HOSTS.md from docs/survival.json."""
    r = json.loads(RESULTS.read_text())
    names = {"h264": "H.264 (x264, two-pass)", "hevc": "HEVC (x265, VBV)", "vp9": "VP9 (libvpx, crf)",
             "av1": "AV1 (SVT-AV1, crf)", "aom": "AV1 (libaom, crf)"}
    lines = [f"Measured {r['date']} with {r['ffmpeg'].split(' Copyright')[0]}, {r['seconds']}-second samples.", "",
             "| Preset | Codec | Picture | Lowest setting that decoded cleanly | Bitrate that came out | Same, after a second pass | Next rung up |",
             "|---|---|---|---|---|---|---|"]
    for c in r["cells"]:
        rungs = c["rungs"]
        if c["cliff"] is None:
            best = max(rungs.items(), key=lambda kv: float(kv[0]) if c["setting"] == "bitrate" else -float(kv[0]))
            lines.append(f"| {c['preset']} | {names[c['codec']]} | {c['height']}p | none up to {best[0]} "
                         f"| {best[1].get('measured_mbps', '?')} Mbit/s did not decode | | |")
            continue
        at = rungs[str(c["cliff"])]
        label = f"{c['cliff']} Mbit/s asked" if c["setting"] == "bitrate" else f"crf {c['cliff']}"
        if c["cliff"] == LADDERS[c["codec"]][0] and at.get("twice") in (None, "ok"):
            label = f"no limit found down to {label}"
        twice = at.get("twice", "not tried")
        ladder = LADDERS[c["codec"]]
        i = ladder.index(c["cliff"])
        up = rungs.get(str(ladder[i + 1])) if i + 1 < len(ladder) else None
        upt = "-" if not up else f"{up['result']}, {up.get('measured_mbps', '?')} Mbit/s"
        lines.append(f"| {c['preset']} | {names[c['codec']]} | {c['height']}p | {label} | {at.get('measured_mbps', '?')} Mbit/s "
                     f"| {twice} | {upt} |")
    print("\n".join(lines))


def check(pellicula, work, seconds):
    promises = json.loads(RESULTS.read_text())["promises"]
    bad = []
    for p in promises:
        original = make_original(pellicula, work, p["preset"], seconds)
        got = cell(pellicula, original, work, p["codec"], p["height"], p["setting"], 2)
        print(p, got, flush=True)
        if got["result"] != "ok" or got.get("twice") not in (None, "ok"):
            bad.append((p, got))
    if bad:
        for p, got in bad:
            print("PROMISE BROKEN", p, got, file=sys.stderr)
        sys.exit(1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["full", "check", "table"])
    ap.add_argument("work", type=Path)
    ap.add_argument("--pellicula", default=os.environ.get("PELLICULA", "pellicula"))
    ap.add_argument("--seconds", type=int, default=10)
    ap.add_argument("--codecs", default="h264,vp9,av1,aom,hevc")
    ap.add_argument("--merge", action="store_true", help="keep the cells of codecs not run now")
    ap.add_argument("--heights", default="1080,720")
    ap.add_argument("--presets", default="safe,balanced,fast,max")
    a = ap.parse_args()
    if a.mode == "table":
        table()
        return
    a.work.mkdir(parents=True, exist_ok=True)
    if a.mode == "check":
        check(os.path.abspath(a.pellicula), a.work, a.seconds)
        return
    res = full(os.path.abspath(a.pellicula), a.work, a.seconds, a.codecs.split(","), [int(h) for h in a.heights.split(",")], a.presets.split(","))
    if a.merge and RESULTS.exists():
        old = json.loads(RESULTS.read_text())
        ran = set(a.codecs.split(","))
        res["cells"] = [c for c in old["cells"] if c["codec"] not in ran] + res["cells"]
        res["ffmpeg"] = old["ffmpeg"] if old["ffmpeg"] == res["ffmpeg"] else res["ffmpeg"]
    res["promises"] = promises_from(res)
    RESULTS.write_text(json.dumps(res, indent=1) + "\n")
    print(json.dumps(res, indent=1))


if __name__ == "__main__":
    main()
