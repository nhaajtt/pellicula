import sys, re, subprocess, numpy as np
from rapidocr_onnxruntime import RapidOCR
from card import LINES
from card import LINES
want = " ".join(t.strip() for t, _ in LINES if t.strip()).lower()
wwords = re.findall(r"[a-z0-9.]+", want)
eng = RapidOCR()
def words_of(png):
    res, _ = eng(png)
    text = " ".join(r[1] for r in (res or [])).lower()
    return re.findall(r"[a-z0-9.]+", text)
def score(png):
    got = words_of(png)
    # fraction of expected words found (multiset)
    from collections import Counter
    g, w = Counter(got), Counter(wwords)
    hit = sum(min(g[x], c) for x, c in w.items())
    return hit / sum(w.values())
for png in sys.argv[1:]:
    print(png, f"{100*score(png):.1f}% of the words read")
if len(sys.argv) > 1:
    from collections import Counter
    for png in sys.argv[1:2]:
        g, w = Counter(words_of(png)), Counter(wwords)
        print("missed:", [x for x in w if g[x] < w[x]])
