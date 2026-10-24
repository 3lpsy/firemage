import hashlib
import json
import os
import socketserver
import sys

seed = None
started = False
socket = sys.argv[sys.argv.index("--api-sock") + 1]


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        global seed, started
        line = self.rfile.readline()
        if not line:
            return
        method, path, _ = line.decode().split()
        headers = {}
        while line := self.rfile.readline().strip():
            name, value = line.decode().split(":", 1)
            headers[name.lower()] = value.strip()
        body = self.rfile.read(int(headers.get("content-length", "0")))
        result = {"state": "Running" if started else "Not started"} if path == "/" else None
        if method == "PUT" and path == "/drives/seed":
            seed = open(json.loads(body)["path_on_host"], "rb")
        if method == "PUT" and path == "/actions":
            assert json.loads(body)["action_type"] == "InstanceStart"
            assert seed is not None
            seed.seek(0)
            observation = {
                "pid": os.getpid(),
                "inode": os.fstat(seed.fileno()).st_ino,
                "sha256": hashlib.sha256(seed.read()).hexdigest(),
            }
            with open(socket + ".seed.json", "w") as trace:
                json.dump(observation, trace)
            started = True
        data = json.dumps(result).encode()
        self.wfile.write(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: " + str(len(data)).encode() + b"\r\n\r\n" + data)
        self.wfile.flush()


with socketserver.UnixStreamServer(socket, Handler) as server:
    server.serve_forever()
