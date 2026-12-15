#!/usr/bin/env python3
"""Survival matrix: the same files stored as format 1 and as format 2, put through the
same changes, read back with the program.

    matrix.py run WORKDIR OUT.jsonl [--pellicula PATH] [--presets safe,balanced] [--formats 1,2]
                                     [--only "TEXT;TEXT"] [--workers 4] [--kb 600]
    matrix.py table OUT.jsonl                 print the comparison, cell by cell

A cell is one change (a re-encode as a video site does it, a scale, a frame rate change, a
crop, black bars, a brightness shift, a range or colour matrix mix-up, a second re-encode)
applied to one video. The video is then read with `pellicula decode`, and the result is
whole (every file back, byte for byte), part (some files) or nothing; the spare is what
`verify` says of the worst group (format 2 is asked with `--map`, which also reads the
repair frames; plain `verify` reads only the data frames of a format 2 video).
Made-up files only. Lines already in OUT.jsonl are not run again.
"""
import argparse, hashlib, json, os, random, re, shutil, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from survival import reencode  # noqa: E402  (x264 two-pass, VP9, AV1 as the 0.6 matrix did)

X264 = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-an"]


def run(args, **kw):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, **kw)


def vf(filters, extra=()):
    """A change by a filter, kept by a good x264 encode so that only the change is measured."""
    def go(src, dst):
        r = run(["ffmpeg", "-v", "error", "-y", "-threads", "2", *extra, "-i", src, "-vf", filters, *X264, dst])
        return r.returncode == 0
    return go


def codec(name, height, setting):
    def go(src, dst):
        return reencode(Path(src), Path(dst), name, setting, height)
    return go


def twice(src, dst):
    mid = Path(str(dst) + ".mid.mp4")
    ok = run(["ffmpeg", "-v", "error", "-y", "-threads", "2", "-i", src, "-c:v", "libx264", "-preset", "medium",
              "-crf", "23", "-pix_fmt", "yuv420p", "-an", mid]).returncode == 0
    ok = ok and run(["ffmpeg", "-v", "error", "-y", "-threads", "2", "-i", mid, "-c:v", "libx264", "-preset", "medium",
                     "-crf", "23", "-pix_fmt", "yuv420p", "-an", dst]).returncode == 0
    mid.unlink(missing_ok=True)
    return ok


def cells():
    out = {"control: x264 crf 18, nothing changed": vf("null")}
    for h in (1080, 720):
        for r in (1.6, 2.7, 4, 6, 8, 10.5, 21):
            out[f"x264 {h}p {r} Mbit/s"] = codec("h264", h, r)
        for c in (63, 57, 51, 45):
            out[f"VP9 {h}p crf {c}"] = codec("vp9", h, c)
        for c in (63, 57, 51):
            out[f"AV1 {h}p crf {c}"] = codec("av1", h, c)
    # steps between the ones above, near where the cliff is
    for h, rates in ((1080, (2, 3.3, 5, 7, 9)), (720, (3.3, 5, 7, 9))):
        for r in rates:
            out[f"x264 {h}p {r} Mbit/s"] = codec("h264", h, r)
    for to in range(29, 14, -1):  # every whole frame rate from 29 to 15 (the settings with 30 fps)
        out[f"30 to {to} fps"] = vf(f"fps={to}")
    for to in (59, 50, 48, 45, 40, 30, 25, 24, 20, 15):  # the setting with 60 fps
        out[f"60 to {to} fps"] = vf(f"fps={to}")
    out["scaled down to 720p and back"] = vf("scale=1280:720:flags=bicubic")
    out["scaled down to 540p and back"] = vf("scale=960:540:flags=bicubic")
    out["scaled up to 1440p"] = vf("scale=2560:1440:flags=bicubic")
    for px in (2, 4, 8):
        out[f"cropped {px} px each side"] = vf(f"crop={1920 - 2 * px}:{1080 - 2 * px}:{px}:{px}")
    out["black bars top and bottom"] = vf("pad=1920:1200:0:60:black")
    out["black bars left and right"] = vf("pad=2400:1080:240:0:black")
    out["brighter and more contrast"] = vf("eq=brightness=0.08:contrast=1.15")
    out["darker and less contrast"] = vf("eq=brightness=-0.08:contrast=0.85")
    out["limited read as full"] = vf("scale=in_range=tv:out_range=pc")
    out["full read as limited"] = vf("scale=in_range=pc:out_range=tv")
    out["range flag flipped"] = vf("setparams=range=pc")
    out["4:2:0 twice"] = twice
    out["colour matrix 601 as 709"] = vf("colormatrix=bt601:bt709")
    out["colour matrix 709 as 601"] = vf("colormatrix=bt709:bt601")
    return out


def album(work, kb, seed):
    """The same files for both formats: some noise, some text, a nested one."""
    rng = random.Random(seed)
    root = work / "album"
    shutil.rmtree(root, ignore_errors=True)
    (root / "sub").mkdir(parents=True)
    (root / "photo.bin").write_bytes(rng.randbytes(kb * 600))
    (root / "sub" / "notes.txt").write_bytes(("a line of plain words\n" * (kb * 20)).encode())
    (root / "sub" / "small.bin").write_bytes(rng.randbytes(kb * 100))
    (root / "tiny.txt").write_bytes(b"x\n")
    (work / "pw.txt").write_text("matrix test only\n")
    return root


def tree(root):
    return {str(p.relative_to(root)).replace("\\", "/"): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(root.rglob("*")) if p.is_file()}


def spare(pel, video, fmt):
    args = [pel, "--sandbox", "off", "verify"] + (["--map"] if fmt == "2" else []) + [video]
    text = (lambda r: r.stdout + r.stderr)(run(args))
    m = re.search(r"worst group missing (\d+) of the (\d+)", text)
    lost = re.search(r"lost frames (\d+) of (\d+)", text)
    return ({"missing": int(m[1]), "of": int(m[2])} if m else {}) | (
        {"lost": int(lost[1]), "body": int(lost[2])} if lost else {})


def one(job):
    pel, work, preset, fmt, name, fn, want, album_dir, extra, seed = job
    tag = re.sub(r"[^a-z0-9]+", "-", f"{preset}-{fmt}-{name}".lower())
    d = work / tag
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True)
    rec = {"preset": preset, "format": fmt, "cell": name, "seed": seed, "encode_args": " ".join(extra)}
    try:
        src = d / "src.mp4"
        r = run([pel, "--sandbox", "off", "encode", album_dir, src, "-P", work / "pw.txt", "-s", preset,
                 "--format", fmt, *extra])
        if r.returncode:
            return rec | {"outcome": "error", "why": "encode: " + r.stderr[-300:]}
        rec["source_mb"] = round(src.stat().st_size / 1e6, 2)
        dst = d / "worn.mkv"
        if not fn(src, dst) or not dst.exists():
            return rec | {"outcome": "error", "why": "the change itself failed"}
        rec["worn_mb"] = round(dst.stat().st_size / 1e6, 2)
        t = time.time()
        r = run([pel, "--sandbox", "off", "decode", dst, d / "out", "-P", work / "pw.txt"])
        rec["decode_s"] = round(time.time() - t, 1)
        got = tree(d / "out") if (d / "out").exists() else {}
        # the stored names start with the folder name; compare the file names under it
        got = {k.split("/", 1)[1] if "/" in k else k: v for k, v in got.items()}
        ok = sum(1 for k, v in want.items() if got.get(k) == v)
        rec["files"] = [ok, len(want)]
        rec["outcome"] = "whole" if ok == len(want) else ("part" if ok else "nothing")
        rec["exit"] = r.returncode
        rec["spare"] = spare(pel, dst, fmt)
        # a message of FFmpeg refusing the file is a broken instrument, not wear
        if "FFmpeg could not read" in r.stderr:
            rec["note"] = "ffmpeg could not read the worn video"
    except Exception as e:  # noqa: BLE001
        rec |= {"outcome": "error", "why": repr(e)}
    shutil.rmtree(d, ignore_errors=True)
    return rec


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["run", "table"])
    ap.add_argument("a")
    ap.add_argument("b", nargs="?")
    ap.add_argument("--pellicula", default=os.environ.get("PELLICULA", "pellicula"))
    ap.add_argument("--presets", default="safe,balanced")
    ap.add_argument("--formats", default="1,2")
    ap.add_argument("--only", default="")
    ap.add_argument("--workers", type=int, default=4)
    ap.add_argument("--kb", type=int, default=600, help="size scale of the made-up album")
    ap.add_argument("--encode-args", default="", help="more arguments for `encode`, e.g. --no-leader")
    ap.add_argument("--seed", type=int, default=7, help="the content of the made-up album")
    a = ap.parse_args()
    if a.mode == "table":
        return table(Path(a.a))
    work, out = Path(a.a), Path(a.b)
    work.mkdir(parents=True, exist_ok=True)
    pel = os.path.abspath(a.pellicula)
    album_dir = album(work, a.kb, a.seed)
    want = tree(album_dir)
    done = set()
    if out.exists():
        for line in out.read_text().splitlines():
            r = json.loads(line)
            if r["outcome"] != "error":
                done.add((r["preset"], r["format"], r["cell"]))
    jobs = []
    for preset in a.presets.split(","):
        for fmt in a.formats.split(","):
            for name, fn in cells().items():
                if any(o in name for o in a.only.split(";")) and (preset, fmt, name) not in done:
                    # the frame rate changes are written for the rate the setting is made at
                    if name.startswith("60 to") != (preset == "max") and " fps" in name and " to " in name:
                        continue
                    jobs.append((pel, work, preset, fmt, name, fn, want, album_dir, a.encode_args.split(), a.seed))
    print(len(jobs), "cells to run", flush=True)
    with ThreadPoolExecutor(a.workers) as pool, out.open("a") as f:
        for rec in pool.map(one, jobs):
            f.write(json.dumps(rec) + "\n")
            f.flush()
            print(rec["preset"], rec["format"], rec["cell"], rec.get("outcome"), rec.get("spare"), flush=True)


ORDER = {"whole": 2, "part": 1, "nothing": 0, "error": -1}


def table(path):
    rows = {}
    for line in path.read_text().splitlines():
        r = json.loads(line)
        rows.setdefault((r["preset"], r["cell"]), {})[r["format"]] = r  # the last line of a cell counts
    better = equal = worse = 0
    print("| setting | change | format 1 | format 2 | verdict |\n|---|---|---|---|---|")
    for (preset, cell), by in rows.items():
        if "1" not in by or "2" not in by:
            continue
        f1, f2 = by["1"], by["2"]
        s = lambda r: r["outcome"] + (f" ({r['files'][0]}/{r['files'][1]})" if r["outcome"] == "part" else "") + (
            f", spare {r['spare']['of'] - r['spare']['missing']} of {r['spare']['of']}" if r.get("spare", {}).get("of") else "")
        c = ORDER[f2["outcome"]] - ORDER[f1["outcome"]]
        if c == 0 and f1["outcome"] == "whole" and f1.get("spare", {}).get("of") and f2.get("spare", {}).get("of"):
            c = 0  # spare is not compared as a verdict: the groups differ in size between formats
        verdict = "better" if c > 0 else "worse" if c < 0 else "equal"
        better, equal, worse = better + (c > 0), equal + (c == 0), worse + (c < 0)
        print(f"| {preset} | {cell} | {s(f1)} | {s(f2)} | {verdict} |")
    print(f"\nformat 2 better in {better} cells, equal in {equal}, worse in {worse}")


if __name__ == "__main__":
    main()
