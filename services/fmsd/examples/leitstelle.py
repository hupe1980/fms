"""Loopback demo receiver: FMS_WEBHOOK_SECRET=whsec_... python3 leitstelle.py."""

import base64
import hashlib
import hmac
import html
import json
import os
import sqlite3
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlsplit


def verify(headers, body, key, now):
    identifier = headers["webhook-id"]
    timestamp = headers["webhook-timestamp"]
    if not identifier or abs(now - int(timestamp)) > 300:
        raise ValueError("invalid delivery time or ID")
    signed = f"{identifier}.{timestamp}.".encode() + body
    expected = "v1," + base64.b64encode(hmac.digest(key, signed, hashlib.sha256)).decode()
    if not any(hmac.compare_digest(expected, s) for s in headers["webhook-signature"].split()):
        raise ValueError("invalid signature")
    event = json.loads(body)
    if event["id"] != identifier or event["specversion"] != "1.0":
        raise ValueError("invalid event envelope")
    link = urlsplit(event["data"]["url"])
    if link.scheme not in ("http", "https") or not link.hostname:
        raise ValueError("invalid incident URL")
    return event


class Receiver(BaseHTTPRequestHandler):
    def do_POST(self):
        if self.path != "/events":
            return self.send_error(404)
        try:
            size = int(self.headers["Content-Length"])
            if not 0 < size <= 16384:
                raise ValueError("invalid length")
            event = verify(self.headers, self.rfile.read(size), self.server.key, time.time())
            with self.server.db as db:
                db.execute("INSERT OR IGNORE INTO events VALUES (?,?,?,?)",
                           (event["source"], event["id"], event["type"], event["data"]["url"]))
        except (TypeError, KeyError, ValueError, AttributeError):
            return self.send_error(400, "Invalid delivery")
        self.send_response(204)
        self.end_headers()

    def do_GET(self):
        if self.path != "/":
            return self.send_error(404)
        rows = self.server.db.execute("SELECT kind,url FROM events ORDER BY rowid DESC LIMIT 50")
        links = "".join(f'<li><a href="{html.escape(url, quote=True)}">{html.escape(kind)}</a></li>' for kind, url in rows)
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.end_headers()
        self.wfile.write(f"<!doctype html><title>Leitstelle</title><h1>Incident notifications</h1><ul>{links}</ul>".encode())


if __name__ == "__main__":
    secret = os.environ["FMS_WEBHOOK_SECRET"]
    if not secret.startswith("whsec_"):
        raise SystemExit("Expected a whsec_ signing secret")
    server = HTTPServer(("127.0.0.1", 8788), Receiver)
    server.key = base64.b64decode(secret[6:], validate=True)
    server.db = sqlite3.connect("leitstelle.sqlite")
    server.db.execute("CREATE TABLE IF NOT EXISTS events (source TEXT,id TEXT,kind TEXT,url TEXT,PRIMARY KEY(source,id))")
    print("Leitstelle at http://127.0.0.1:8788/", flush=True)
    server.serve_forever()
