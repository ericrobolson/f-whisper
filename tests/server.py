#!/usr/bin/env python3
"""Isolated whisper-server stand-in with a real Unix socket."""
import json
import socketserver
import sys
from http.server import BaseHTTPRequestHandler
from pathlib import Path

model = Path(sys.argv[sys.argv.index("--model") + 1])
socket = sys.argv[sys.argv.index("--host") + 1]
model.with_suffix(".socket").write_text(socket)


class Handler(BaseHTTPRequestHandler):
    def address_string(self):
        return "local"

    def reply(self, status, data):
        self.send_response(status)
        self.end_headers()
        self.wfile.write(json.dumps(data).encode())

    def do_GET(self):
        assert self.path == "/health"
        self.reply(200, {"status": "ok"})

    def do_POST(self):
        assert self.path == "/inference"
        body = self.rfile.read(int(self.headers["Content-Length"]))
        assert b'name="file"' in body and b'audio/wav' in body
        assert b'name="response_format"' in body and b'json' in body
        if b"RIFF" in body:
            import io
            import wave
            with wave.open(io.BytesIO(body[body.index(b"RIFF"):])) as audio:
                assert audio.getframerate() == 16000 and audio.getnchannels() == 1
                assert audio.getsampwidth() == 2 and audio.getnframes() > 0
                assert audio.readframes(1) == b"\x00\x20"  # Synthetic 0.25 in S16LE
        if b'invalid-audio' in body:
            self.reply(400, {})
        else:
            self.reply(200, {"text": "test transcript"})

with socketserver.UnixStreamServer(socket, Handler) as server:
    server.serve_forever()
