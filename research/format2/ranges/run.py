import subprocess, sys, json, urllib.request, os, time
port = 8741
base = f"http://127.0.0.1:{port}"
def stats(): return json.load(urllib.request.urlopen(base + "/_stats"))
def reset(): urllib.request.urlopen(base + "/_reset").read()
files = sys.argv[1:]
for name in files:
    size = os.path.getsize(os.path.join("www", name))
    rows = []
    for t in (1.0, 20.0, 40.0):
        reset()
        r = subprocess.run(["ffmpeg", "-v", "error", "-ss", str(t), "-i", f"{base}/{name}", "-t", "2", "-an", "-f", "null", "-"], capture_output=True, text=True)
        got = stats().get("/" + name, 0)
        rows.append((t, got, r.returncode))
    print(name, f"{size/1e6:.1f} MB", " | ".join(f"seek {t:>4}s: {g/1e6:6.2f} MB ({100*g/size:4.1f}%) rc={rc}" for t, g, rc in rows))
