from analyze import load
import collections, sys
for name in sys.argv[1:]:
    seen,mx,_=load(f"out/{name}.txt"); tot=mx+1
    lost=[s for s in range(tot) if not seen.get(s,False)]
    print(name,len(lost),"of",tot, "first lost:",lost[:24])
    for per in (2,3,4,5,6,7,8,12,16):
        c=collections.Counter(s%per for s in lost)
        print("  lost by position mod",per,[c.get(r,0) for r in range(per)])
