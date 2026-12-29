#!/usr/bin/env python3
"""
Standalone local HTTP server for the OrthoCraft M-D Crown Landmark Labeler.
Uses ONLY Python standard library (zero pip installs required).

Usage:
    python3 tools/md_labeler/serve.py --stls ~/Downloads/test_stls --work ./md_work --out ./dataset_json
"""

from __future__ import annotations

import argparse
import json
import mimetypes
import os
import sys
import webbrowser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlparse

HERE = Path(__file__).resolve().parent


def make_handler(stls_dir: Path, work_dir: Path, out_dir: Path):
    class LabelerHandler(BaseHTTPRequestHandler):
        def log_message(self, format, *args):  # quieter console output
            pass

        def _send_json(self, data, status: int = 200):
            body = json.dumps(data, ensure_ascii=False).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def _safe_file(self, base: Path, name: str) -> Path | None:
            clean = Path(unquote(name)).name
            if not clean or clean in (".", ".."):
                return None
            target = (base / clean).resolve()
            if base.resolve() not in target.parents:
                return None
            return target

        def do_GET(self):
            parsed = urlparse(self.path)
            path = parsed.path

            if path == "/" or path == "/index.html":
                html = (HERE / "index.html").read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(html)))
                self.end_headers()
                self.wfile.write(html)
                return

            if path == "/api/cases":
                cases = []
                # Prefer pre-segmented JSON cases from work_dir, fall back to raw STLs
                seen = set()
                if work_dir.is_dir():
                    for jf in sorted(work_dir.glob("*.json")):
                        stem = jf.stem
                        saved = (out_dir / f"{stem}.json").is_file()
                        try:
                            meta = json.loads(jf.read_text(encoding="utf-8"))
                            stl_name = meta.get("stl_file", f"{stem}.stl")
                            arch = meta.get("arch", "upper")
                        except Exception:
                            stl_name = f"{stem}.stl"
                            arch = "upper"
                        cases.append({
                            "id": stem,
                            "stl_file": stl_name,
                            "arch": arch,
                            "has_work": True,
                            "saved": saved,
                        })
                        seen.add(stl_name)

                if stls_dir.is_dir():
                    for sf in sorted(stls_dir.iterdir()):
                        if sf.suffix.lower() != ".stl" or sf.name in seen:
                            continue
                        low = sf.stem.lower()
                        arch = "lower" if any(k in low for k in ("lower", "inf", "mand")) else "upper"
                        cases.append({
                            "id": sf.stem,
                            "stl_file": sf.name,
                            "arch": arch,
                            "has_work": False,
                            "saved": (out_dir / f"{sf.stem}.json").is_file(),
                        })

                self._send_json({"cases": cases})
                return

            if path.startswith("/api/work/"):
                case_id = path[len("/api/work/"):]
                out_file = self._safe_file(out_dir, f"{case_id}.json")
                work_file = self._safe_file(work_dir, f"{case_id}.json")
                # Load previously saved corrections first so resuming picks up where you left off
                if out_file and out_file.is_file():
                    self._send_json(json.loads(out_file.read_text(encoding="utf-8")))
                    return
                if work_file and work_file.is_file():
                    self._send_json(json.loads(work_file.read_text(encoding="utf-8")))
                    return
                self._send_json({"version": 1, "samples": []})
                return

            if path.startswith("/stl/"):
                name = path[len("/stl/"):]
                target = self._safe_file(stls_dir, name)
                if not target or not target.is_file():
                    self.send_error(404, "STL not found")
                    return
                data = target.read_bytes()
                ctype = mimetypes.guess_type(target.name)[0] or "application/octet-stream"
                self.send_response(200)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return

            self.send_error(404, "Not found")

        def do_POST(self):
            parsed = urlparse(self.path)
            if not parsed.path.startswith("/api/save/"):
                self.send_error(404, "Not found")
                return
            case_id = parsed.path[len("/api/save/"):]
            dest = self._safe_file(out_dir, f"{case_id}.json")
            if not dest:
                self._send_json({"ok": False, "error": "Invalid case id"}, 400)
                return
            length = int(self.headers.get("Content-Length", "0"))
            raw = self.rfile.read(length)
            try:
                payload = json.loads(raw.decode("utf-8"))
            except Exception as exc:
                self._send_json({"ok": False, "error": str(exc)}, 400)
                return

            out_dir.mkdir(parents=True, exist_ok=True)
            tmp = dest.with_suffix(".json.tmp")
            tmp.write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")
            os.replace(tmp, dest)
            self._send_json({"ok": True, "path": str(dest)})

    return LabelerHandler


def main():
    parser = argparse.ArgumentParser(description="Standalone 3D M-D Crown Landmark Labeler")
    parser.add_argument("--stls", required=True, help="Folder containing .stl scans")
    parser.add_argument("--work", default="./md_work", help="Folder with optional pre-segmented .json files")
    parser.add_argument("--out", default="./dataset_json", help="Folder to save corrected dataset .json files")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--no-browser", action="store_true")
    args = parser.parse_args()

    stls_dir = Path(args.stls).expanduser().resolve()
    work_dir = Path(args.work).expanduser().resolve()
    out_dir = Path(args.out).expanduser().resolve()
    if not stls_dir.is_dir():
        print(f"Error: STL folder not found: {stls_dir}", file=sys.stderr)
        sys.exit(1)
    out_dir.mkdir(parents=True, exist_ok=True)

    url = f"http://127.0.0.1:{args.port}/"
    server = ThreadingHTTPServer(("127.0.0.1", args.port), make_handler(stls_dir, work_dir, out_dir))
    print(f"M-D Labeler running at {url}")
    print(f"  STLs: {stls_dir}")
    print(f"  Work: {work_dir}")
    print(f"  Out : {out_dir}")
    if not args.no_browser:
        webbrowser.open(url)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\nStopped.")


if __name__ == "__main__":
    main()
