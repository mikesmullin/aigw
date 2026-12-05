#!/usr/bin/env python3
"""Fake OpenAI-compatible preset server for aigw smoke tests.

Speaks: GET /health, POST /v1/chat/completions (JSON + SSE), POST /v1/embeddings,
POST /v1/systemone. The response content echoes the wire model it received so
tests can see which backend actually served a request.

Args: --port N [--delay S] [--finish REASON] [--model-id ID]
"""
import argparse
import json
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ap = argparse.ArgumentParser()
ap.add_argument("--port", type=int, required=True)
ap.add_argument("--delay", type=float, default=0.0)
ap.add_argument("--finish", default="stop")
ap.add_argument("--model-id", default=None)
ARGS = ap.parse_args()


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _json(self, code, obj):
        out = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    def do_GET(self):
        if self.path.rstrip("/") in ("/health", ""):
            self._json(200, {"ok": True, "object": "health"})
        else:
            self._json(404, {"error": {"message": "not found", "type": "not_found", "code": "nf"}})

    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        try:
            body = json.loads(self.rfile.read(n) or b"{}")
        except Exception:
            body = {}
        model = body.get("model") or "fake"
        if self.path == "/v1/chat/completions":
            if ARGS.delay:
                time.sleep(ARGS.delay)
            content = f"served-by:{model}"
            if body.get("stream"):
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.send_header("Cache-Control", "no-cache")
                self.end_headers()
                for delta in ({"content": "served"}, {"content": f":{model}"}):
                    obj = {
                        "id": "chatcmpl-fake",
                        "object": "chat.completion.chunk",
                        "model": model,
                        "choices": [{"index": 0, "delta": delta, "finish_reason": None}],
                    }
                    self.wfile.write(f"data: {json.dumps(obj)}\n\n".encode())
                    self.wfile.flush()
                fin = {
                    "id": "chatcmpl-fake",
                    "object": "chat.completion.chunk",
                    "model": model,
                    "choices": [{"index": 0, "delta": {}, "finish_reason": ARGS.finish}],
                }
                self.wfile.write(f"data: {json.dumps(fin)}\n\n".encode())
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()
            else:
                self._json(200, {
                    "id": "chatcmpl-fake",
                    "object": "chat.completion",
                    "model": model,
                    "choices": [{
                        "index": 0,
                        "message": {"role": "assistant", "content": content},
                        "finish_reason": ARGS.finish,
                    }],
                    "usage": {"prompt_tokens": 1, "completion_tokens": 2, "total_tokens": 3},
                })
        elif self.path == "/v1/embeddings":
            self._json(200, {
                "object": "list",
                "model": model,
                "data": [{"object": "embedding", "index": 0, "embedding": [0.1, 0.2]}],
            })
        elif self.path == "/v1/systemone":
            self._json(200, {"answers": {}})
        else:
            self._json(404, {"error": {"message": "not found", "type": "not_found", "code": "nf"}})


ThreadingHTTPServer(("127.0.0.1", ARGS.port), H).serve_forever()