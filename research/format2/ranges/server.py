"""Tiny HTTP server with Range support that counts the bytes it serves per file.
usage: server.py DIR PORT   (binds 127.0.0.1 only; stop it by its pid)"""
import http.server, os, re, sys, json, threading
root, port = sys.argv[1], int(sys.argv[2])
served = {}
lock = threading.Lock()
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def do_HEAD(self): self.do_GET(head=True)
    def do_GET(self, head=False):
        if self.path == "/_stats":
            b = json.dumps(served).encode(); self.send_response(200); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b); return
        if self.path == "/_reset":
            served.clear(); self.send_response(200); self.send_header("Content-Length","0"); self.end_headers(); return
        p = os.path.join(root, self.path.lstrip("/"))
        if not os.path.isfile(p): self.send_response(404); self.send_header("Content-Length","0"); self.end_headers(); return
        size = os.path.getsize(p); start, end = 0, size - 1
        m = re.match(r"bytes=(\d*)-(\d*)", self.headers.get("Range", ""))
        code = 200
        if m:
            code = 206
            if m.group(1): start = int(m.group(1))
            if m.group(2): end = min(int(m.group(2)), size - 1)
            if not m.group(1) and m.group(2): start, end = max(0, size - int(m.group(2))), size - 1
        n = end - start + 1
        self.send_response(code)
        self.send_header("Accept-Ranges", "bytes"); self.send_header("Content-Length", str(n))
        if code == 206: self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        if head: return
        try:
            with open(p, "rb") as f:
                f.seek(start); left = n
                while left:
                    c = f.read(min(left, 1 << 16))
                    if not c: break
                    self.wfile.write(c); left -= len(c)
                    with lock: served[self.path] = served.get(self.path, 0) + len(c)
        except (BrokenPipeError, ConnectionResetError): pass
http.server.ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
