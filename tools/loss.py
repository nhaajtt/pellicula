#!/usr/bin/env python3
"""Random loss: frames of a format 2 video are blanked one by one or in runs, 1 to 30 %, and
the files that come back are compared with what FORMAT-2.md promises.

    loss.py run WORKDIR OUT.jsonl --pellicula PATH --preset safe [--cases 200] [--seed 1] [--workers 2]
    loss.py table OUT.jsonl

The promise (chapter 7): a group of frames fails only when more than `m` of its frames are lost,
and then only the frames that cannot be rebuilt are gone; a lost data frame loses the age chunk
(65 536 bytes of the container) it lies in and so the files whose records touch that chunk, and
no others. For every case the script works out from the pattern and the layout (the formulas of
chapter 4, written again here) which files that leaves, and compares the files the program
gives back. A file that comes back is always compared byte for byte.

Needs the Python of reference/requirements.txt, ffmpeg, and the program. Made-up files only.
The shape of the groups is smaller than the default (k = 28, m = 4, depth 7: the same 12.5 %
of parity) so that a case is a video of some seconds; `--default-shape` uses the default.
"""
import argparse, hashlib, json, math, os, random, re, shutil, struct, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "reference"))
import decode2 as ref  # noqa: E402  (the second, independent reader: layout formulas, container parser)
import pyrage  # noqa: E402

HOLD = {"safe": 3, "balanced": 1, "fast": 1, "max": 1}
CHUNK, TAG = 65536, 16


def run(args, **kw):
    return subprocess.run([str(a) for a in args], capture_output=True, text=True, **kw)


def group_count(r, n, k, depth):
    """Groups of a superblock with r data frames in a stream of n (FORMAT-2.md 4): 1 when r <= k,
    r when r < 7, else 7, 11 or 13: the largest that is at most min(depth, r) when the stream has a
    full superblock, in a shorter one the smallest that is at least ceil(r / k) (the largest that fits
    if none)."""
    if r <= k:
        return 1
    if r < 7:
        return r
    fit = max(x for x in (7, 11, 13) if x <= min(depth, r))
    if n >= depth * k:
        return fit
    c = -(-r // k)
    return next((x for x in (7, 11, 13) if c <= x <= fit), fit)


def groups(lock, n):
    """For each data frame x of n: the sequence numbers of the frames of its group (data then
    parity) and its own sequence number."""
    _, _, k, m, depth = lock
    q = depth * k
    out = {}
    b = 0
    while b * q < n:
        first, r = b * q, min(q, n - b * q)
        e = group_count(r, n, k, depth)
        start = b * (q + depth * m)
        for g in range(e):
            members = [first + g + j * e for j in range(-(-(r - g) // e))]
            seqs = [start + (x - first) for x in members] + [start + r + t * e + (g - r) % e for t in range(m)]
            for x, s in zip(members, seqs):
                out[x] = (seqs, s)
        b += 1
    return out


def clean_facts(video, pw):
    """What the whole video holds: lock, stream length, the frames, the plain container and its records."""
    lock, length, body, copy = ref.read_video(str(video))
    sealed = ref.stream_bytes(lock, length, body, copy)
    plain = pyrage.passphrase.decrypt(sealed, pw)
    toc_off, toc_len = struct.unpack(">QI", plain[-12:])
    (count,) = struct.unpack_from(">I", plain, toc_off + 4)
    pos, entries = toc_off + 8, []
    for _ in range(count):
        tag, flags, ln = struct.unpack_from(">BBH", plain, pos)
        path = plain[pos + 4: pos + 4 + ln].decode()
        _, _, _, pos = ref.read_extra(plain, pos + 4 + ln, tag == 1)
        size, stored, off = struct.unpack_from(">QQQ", plain, pos)
        pos += 24
        entries.append((tag, path, size, off))
    nchunks = max(1, -(-len(plain) // CHUNK))
    header = len(sealed) - len(plain) - nchunks * TAG
    return dict(lock=lock, length=length, body=body, copy=copy, plain_len=len(plain), toc_off=toc_off,
                entries=entries, header=header, sealed_len=len(sealed))


def expected(facts, lost):
    """The files the promise leaves after the frames `lost` (a set of unit numbers: body sequence
    numbers, then the frames of the header copy) are gone."""
    lock, p = facts["lock"], ref.PAYLOAD[facts["lock"][0]]
    n = max(1, -(-facts["length"] // p))
    kh = facts["copy"].get("k", 0)
    nbody = max(facts["body"]) + 1
    gs = groups(lock, n)
    copy_lost = sum(1 for i in range(kh + 8) if nbody + i in lost)
    copy_ok = kh > 0 and copy_lost <= 8
    dead = []
    for x in range(n):
        seqs, own = gs[x]
        # a group fails when more than m of its frames are lost; then the lost ones are gone, the rest is whole
        if own in lost and sum(1 for s in seqs if s in lost) > lock[3]:
            if x < kh and copy_ok:
                continue
            dead.append(x)
    chunks = set()
    h = facts["header"]
    for x in dead:
        a, b = x * p, min((x + 1) * p, facts["sealed_len"])
        if b <= h:
            return None  # the age header is gone: this script does not judge that case
        c0, c1 = max(0, (a - h)) // (CHUNK + TAG), (b - 1 - h) // (CHUNK + TAG)
        chunks.update(range(c0, c1 + 1))
    ents = facts["entries"]
    ends = [e[3] for e in ents[1:]] + [facts["toc_off"]]
    table_chunks = set(range(facts["toc_off"] // CHUNK, (facts["plain_len"] - 1) // CHUNK + 1))
    table_ok = not (chunks & table_chunks)
    first_lost = min(chunks) * CHUNK if chunks else None
    good = set()
    for (tag, path, size, off), end in zip(ents, ends):
        if tag != 2:
            continue
        touched = any(c * CHUNK < end and (c + 1) * CHUNK > off for c in chunks)
        if not touched and (table_ok or first_lost is None or end <= first_lost):
            good.add(path)
    return good, len(dead), n


def pattern(rng, units, p, mode):
    """Units (frames) lost: one by one, or in runs of 2 to ~12 starting anywhere."""
    want = max(1, round(units * p))
    lost = set()
    if mode == "single":
        lost = set(rng.sample(range(units), want))
    else:
        while len(lost) < want:
            r = min(units, 2 + int(rng.expovariate(1 / 4)))
            s = rng.randrange(0, units - r + 1)
            lost.update(range(s, s + r))
    return lost


def blank_filter(lost, hold, path):
    spans, cur = [], None
    for u in sorted(lost):
        a, b = u * hold, (u + 1) * hold - 1
        if cur and a <= cur[1] + 1:
            cur[1] = b
        else:
            cur = [a, b]
            spans.append(cur)
    expr = "+".join(f"between(n,{a},{b})" for a, b in spans)
    path.write_text(f"drawbox=x=0:y=0:w=iw:h=ih:color=black:t=fill:enable='{expr}'")


def album(work, preset, seed):
    # about 210 data frames: 0.7 MB at cell 8 (safe, balanced), 2.8 MB at cell 4 (fast, max)
    unit = 700_000 if preset in ("safe", "balanced") else 2_800_000
    rng = random.Random(seed)
    root = work / "album"
    shutil.rmtree(root, ignore_errors=True)
    (root / "d").mkdir(parents=True)
    sizes = [("a.bin", 0.30), ("b.bin", 0.22), ("d/c.bin", 0.18), ("d/e.bin", 0.12), ("f.bin", 0.08), ("g.bin", 0.05)]
    for name, share in sizes:
        (root / name).write_bytes(rng.randbytes(int(unit * share)))
    (root / "d" / "t.txt").write_bytes(("plain words again\n" * int(unit * 0.05 / 18)).encode())
    (root / "small.txt").write_bytes(b"small\n")
    (work / "pw.txt").write_text("loss test only\n")
    return root


def tree(root):
    return {str(p.relative_to(root)).replace("\\", "/"): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(root.rglob("*")) if p.is_file()}


def one(job):
    pel, work, preset, facts, want, clean, case, seed, shape = job
    rng = random.Random(f"{seed}-{preset}-{case}")
    mode = "single" if case % 2 == 0 else "runs"
    p = rng.uniform(0.01, 0.30)
    nbody = max(facts["body"]) + 1
    units = nbody + facts["copy"].get("k", 0) + 8
    lost = pattern(rng, units, p, mode)
    d = work / f"case-{preset}-{case}"
    shutil.rmtree(d, ignore_errors=True)
    d.mkdir(parents=True)
    rec = {"preset": preset, "case": case, "mode": mode, "p": round(len(lost) / units, 4), "lost": len(lost), "units": units}
    try:
        script = d / "f.txt"
        blank_filter(lost, HOLD[preset], script)
        worn = d / "worn.mp4"
        r = run(["ffmpeg", "-v", "error", "-y", "-threads", "2", "-i", clean, "-/vf", script, "-c:v", "libx264",
                 "-preset", "veryfast", "-crf", "12", "-pix_fmt", "yuv420p", "-an", worn])
        if r.returncode:
            return rec | {"outcome": "error", "why": r.stderr[-200:]}
        t = time.time()
        r = run([pel, "--sandbox", "off", "decode", worn, d / "out", "-P", work / "pw.txt"])
        rec["decode_s"] = round(time.time() - t, 1)
        rec["exit"] = r.returncode
        got = tree(d / "out") if (d / "out").exists() else {}
        got = {k.split("/", 1)[1] if "/" in k else k: v for k, v in got.items()}
        back = {k for k, v in got.items() if want.get(k) == v}
        wrong = [k for k, v in got.items() if k in want and want[k] != v]
        rec |= {"back": len(back), "files": len(want), "wrong": wrong}
        e = expected(facts, lost)
        if e is None:
            rec["promise"] = None
        else:
            good, dead, n = e
            exp = {f"{k}" for k in good}
            # the stored names carry the folder name: "album/a.bin"
            exp = {k.split("/", 1)[1] if "/" in k else k for k in exp}
            rec |= {"promise": len(exp), "dead_frames": dead, "data_frames": n}
            rec["match"] = "same" if back == exp else ("fewer" if back < exp else "more" if back > exp else "other")
            if back != exp:
                rec["missing"] = sorted(exp - back)
                rec["extra"] = sorted(back - exp)
        rec["outcome"] = "whole" if len(back) == len(want) else ("part" if back else "nothing")
    except Exception as ex:  # noqa: BLE001
        rec |= {"outcome": "error", "why": repr(ex)}
    shutil.rmtree(d, ignore_errors=True)
    return rec


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=["run", "table"])
    ap.add_argument("a")
    ap.add_argument("b", nargs="?")
    ap.add_argument("--pellicula", default=os.environ.get("PELLICULA", "pellicula"))
    ap.add_argument("--preset", default="safe")
    ap.add_argument("--cases", type=int, default=200)
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--workers", type=int, default=2)
    ap.add_argument("--default-shape", action="store_true")
    a = ap.parse_args()
    if a.mode == "table":
        return table(Path(a.a))
    work, out = Path(a.a), Path(a.b)
    work.mkdir(parents=True, exist_ok=True)
    pel = os.path.abspath(a.pellicula)
    root = album(work, a.preset, 7)
    want = tree(root)
    clean = work / f"clean-{a.preset}.mp4"
    shape = [] if a.default_shape else ["--group-data", "28", "--group-parity", "4", "--depth", "7"]
    r = run([pel, "--sandbox", "off", "encode", root, clean, "-P", work / "pw.txt", "-s", a.preset, "--format", "2",
             "--no-leader", "--force", *shape])
    if r.returncode:
        sys.exit(r.stderr)
    facts = clean_facts(clean, (work / "pw.txt").read_text().strip())
    print(a.preset, "units", max(facts["body"]) + 1, "body frames, header copy", facts["copy"].get("k"), "lock", facts["lock"], flush=True)
    done = set()
    if out.exists():
        done = {json.loads(l)["case"] for l in out.read_text().splitlines() if json.loads(l)["preset"] == a.preset and json.loads(l)["outcome"] != "error"}
    jobs = [(pel, work, a.preset, facts, want, clean, c, a.seed, shape) for c in range(a.cases) if c not in done]
    with ThreadPoolExecutor(a.workers) as pool, out.open("a") as f:
        for rec in pool.map(one, jobs):
            f.write(json.dumps(rec) + "\n")
            f.flush()
            print(rec["preset"], rec["case"], rec["mode"], rec["p"], rec.get("outcome"), rec.get("match"), flush=True)


def table(path):
    rows = [json.loads(l) for l in path.read_text().splitlines()]
    for preset in sorted({r["preset"] for r in rows}):
        rs = [r for r in rows if r["preset"] == preset and r["outcome"] != "error"]
        errors = sum(1 for r in rows if r["preset"] == preset and r["outcome"] == "error")
        print(f"\n{preset}: {len(rs)} cases ({errors} errors)")
        print("| lost | cases | whole | promised whole | files back | files promised | as promised | fewer | more |")
        print("|---|---|---|---|---|---|---|---|---|")
        for lo, hi in [(0, .05), (.05, .10), (.10, .125), (.125, .15), (.15, .20), (.20, .25), (.25, .31)]:
            g = [r for r in rs if lo <= r["p"] < hi and r.get("promise") is not None]
            if not g:
                continue
            tot = sum(r["files"] for r in g)
            print(f"| {lo*100:.1f}-{hi*100:.1f} % | {len(g)} | {sum(r['outcome']=='whole' for r in g)} | "
                  f"{sum(r['promise']==r['files'] for r in g)} | {sum(r['back'] for r in g)} of {tot} | {sum(r['promise'] for r in g)} | "
                  f"{sum(r['match']=='same' for r in g)} | {sum(r['match']=='fewer' for r in g)} | {sum(r['match'] in ('more','other') for r in g)} |")
        print("wrong files (bytes differ):", sum(len(r["wrong"]) for r in rs))


if __name__ == "__main__":
    main()
