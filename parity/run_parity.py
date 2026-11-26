#!/usr/bin/env python3
"""Behavior parity harness: Python ``docmore_minicpm_ocr`` vs Rust port.

Runs both implementations against the same deterministic mock upstream and
compares every produced artifact byte for byte (PNG assets are compared after
decoding, because Pillow and the Rust image crate encode different PNG bytes
for identical pixels).

Sections
--------
cli     Six model aliases and several option combinations through both CLIs.
http    FastAPI/axum responses for every route plus the error contract.
layout  PP-DocLayoutV3 output comparison (box tolerance) with a real image.
bench   Real-upstream load benchmark via ``benchmarks/benchmark_minicpm.py``
        (opt-in; run with ``--bench``).

Run with the Python project's virtualenv (it has Pillow/httpx)::

    D:/Projects/docmore-projects/docmore_minicpm_ocr/.venv/Scripts/python.exe \
        parity/run_parity.py

Exit code 0 means every compared behavior matched.
"""

from __future__ import annotations

import argparse
import base64
import csv
import io
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import httpx
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
PYREPO = ROOT.parent / "docmore_minicpm_ocr"
EXE = ".exe" if os.name == "nt" else ""
BIN = "Scripts" if os.name == "nt" else "bin"
PYTHON = PYREPO / ".venv" / BIN / f"python{EXE}"
PY_CLI = PYREPO / ".venv" / BIN / f"docmore-minicpm-ocr{EXE}"
PY_SERVE = PYREPO / ".venv" / BIN / f"docmore-minicpm-ocr-serve{EXE}"
RUST_CLI = ROOT / "target" / "release" / f"docmore-minicpm-ocr{EXE}"
RUST_SERVE = ROOT / "target" / "release" / f"docmore-minicpm-ocr-serve{EXE}"
WORKSPACE_IMAGE = ROOT.parent / "test_files" / "1.jpg"

MODELS = [
    "minicpm-ocr-doc",
    "minicpm-ocr-table",
    "minicpm-ocr-text",
    "minicpm-ocr-formula",
    "minicpm-ocr-seal",
    "minicpm-ocr-chart",
]

FAILURES: list[str] = []
PASSES = 0


def fail(message: str) -> None:
    FAILURES.append(message)
    print(f"FAIL {message}")


def ok(message: str) -> None:
    global PASSES
    PASSES += 1
    print(f"ok   {message}")


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def wait_port(port: int, timeout: float = 30.0) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.5):
                return
        except OSError:
            time.sleep(0.05)
    raise RuntimeError(f"port {port} did not open within {timeout}s")


def wait_health(base_url: str, timeout: float = 60.0) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            response = httpx.get(f"{base_url}/health", timeout=2.0)
            if response.status_code == 200:
                return
        except Exception:
            pass
        time.sleep(0.1)
    raise RuntimeError(f"server {base_url} did not become healthy")


def pipeline_env(upstream_port: int, model: str, layout: bool) -> dict[str, str]:
    env = os.environ.copy()
    env.update(
        {
            "OPENAI_API_BASE": f"http://127.0.0.1:{upstream_port}/v1",
            "OPENAI_MODEL_NAME": model,
            "OPENAI_API_KEY": "parity-key",
            "USE_LAYOUT_DETECTION": "1" if layout else "0",
            "MIN_IMAGE_DIM": "64",
            "MIN_PDF_IMAGE_DIM": "64",
            "MAX_WORKERS": "3",
            "MAX_RETRIES": "0",
            "TIMEOUT": "120",
        }
    )
    for key in list(env):
        if key.startswith("MINICPM_OCR_SERVER_"):
            env.pop(key, None)
    return env


def mock_env(upstream_port: int, model: str, layout: bool) -> dict[str, str]:
    env = pipeline_env(upstream_port, model, layout)
    env["MINICPM_OCR_SERVER_MAX_PAGES"] = "2"
    env["MINICPM_OCR_SERVER_MAX_CONCURRENT"] = "2"
    env["MINICPM_OCR_SERVER_ALLOW_PRIVATE_URLS"] = "1"
    return env


def start_mock(workdir: Path) -> tuple[subprocess.Popen, int]:
    port = free_port()
    process = subprocess.Popen(
        [str(PYTHON), str(PYREPO / "tests" / "mock_server.py"), str(port)],
        cwd=str(workdir),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    wait_port(port)
    return process, port


def start_failing_upstream() -> tuple[ThreadingHTTPServer, int]:
    """An OpenAI-compatible endpoint that fails for images 300 px wide.

    This makes partial-success deterministic: a 240-px image succeeds and a
    300-px image returns HTTP 500.
    """

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):  # noqa: N802 - http.server API
            payload = json.dumps({"object": "list", "data": []}).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def do_POST(self):  # noqa: N802 - http.server API
            length = int(self.headers.get("Content-Length", 0))
            body = json.loads(self.rfile.read(length) or b"{}")
            should_fail = False
            for message in body.get("messages", []):
                content = message.get("content")
                if not isinstance(content, list):
                    continue
                for part in content:
                    if part.get("type") != "image_url":
                        continue
                    url = (part.get("image_url") or {}).get("url", "")
                    if "," not in url:
                        continue
                    raw = base64.b64decode(url.split(",", 1)[1], validate=False)
                    try:
                        with Image.open(io.BytesIO(raw)) as image:
                            if image.width >= 300:
                                should_fail = True
                    except Exception:
                        should_fail = True
            if should_fail:
                payload = json.dumps(
                    {"error": {"message": "boom", "type": "server_error"}}
                ).encode()
                self.send_response(500)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
                return
            payload = json.dumps(
                {
                    "id": "chatcmpl-failmock",
                    "object": "chat.completion",
                    "created": 0,
                    "model": body.get("model", "minicpm-ocr-doc"),
                    "choices": [
                        {
                            "index": 0,
                            "message": {"role": "assistant", "content": "Partial OK"},
                            "finish_reason": "stop",
                        }
                    ],
                    "usage": {
                        "prompt_tokens": 1,
                        "completion_tokens": 2,
                        "total_tokens": 3,
                    },
                }
            ).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, server.server_address[1]


def start_image_server(image_bytes: bytes) -> tuple[ThreadingHTTPServer, int]:
    """Serve a PNG, a redirect and a 404 for URL-source parity checks."""

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_GET(self):  # noqa: N802 - http.server API
            if self.path == "/img.png":
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(image_bytes)))
                self.end_headers()
                self.wfile.write(image_bytes)
            elif self.path == "/redirect":
                self.send_response(302)
                self.send_header("Location", "/img.png")
                self.end_headers()
            elif self.path == "/redirect-no-location":
                self.send_response(302)
                self.end_headers()
            else:
                self.send_response(404)
                self.end_headers()

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, server.server_address[1]


def make_inputs(workdir: Path) -> tuple[Path, Path]:
    image_path = workdir / "input.png"
    image = Image.new("RGB", (240, 160), (250, 250, 250))
    draw = ImageDraw.Draw(image)
    draw.rectangle((10, 10, 110, 50), fill=(30, 90, 200))
    draw.rectangle((130, 20, 230, 80), fill=(220, 60, 40))
    draw.rectangle((20, 90, 90, 150), fill=(20, 150, 80))
    draw.ellipse((120, 100, 220, 150), fill=(240, 180, 20))
    image.save(image_path)

    pdf_path = workdir / "input.pdf"
    try:
        import pymupdf

        document = pymupdf.open()
        for page_number in range(2):
            page = document.new_page(width=120, height=90)
            page.draw_rect(pymupdf.Rect(10, 10, 110, 40), color=(0, 0, 0), fill=(0.8, 0.9, 1))
            page.insert_text((15, 60), f"page {page_number + 1}")
        document.save(str(pdf_path))
        document.close()
    except Exception:
        # A one-page PDF is enough when PyMuPDF is unavailable (Pillow writes PDF).
        image.save(pdf_path, "PDF")
    return image_path, pdf_path


def image_pixels(path: Path) -> tuple[tuple[int, int], bytes]:
    with Image.open(path) as handle:
        converted = handle.convert("RGB")
        return converted.size, converted.tobytes()


def tree(base: Path) -> dict[str, Path]:
    return {
        path.relative_to(base).as_posix(): path
        for path in sorted(base.rglob("*"))
        if path.is_file()
    }


def compare_trees(python_dir: Path, rust_dir: Path, label: str) -> None:
    py_files = tree(python_dir)
    rs_files = tree(rust_dir)
    if set(py_files) != set(rs_files):
        missing = sorted(set(py_files) - set(rs_files))
        extra = sorted(set(rs_files) - set(py_files))
        fail(f"{label}: file sets differ; missing={missing[:8]} extra={extra[:8]}")
        common = sorted(set(py_files) & set(rs_files))
    else:
        ok(f"{label}: file set ({len(py_files)} files)")
        common = sorted(py_files)

    for relative in common:
        py_path = py_files[relative]
        rs_path = rs_files[relative]
        if py_path.suffix.lower() == ".png":
            try:
                py_size, py_bytes = image_pixels(py_path)
                rs_size, rs_bytes = image_pixels(rs_path)
            except Exception as exc:
                fail(f"{label}:{relative}: cannot decode PNG: {exc}")
                continue
            if py_size != rs_size:
                fail(f"{label}:{relative}: size {py_size} != {rs_size}")
            elif py_bytes != rs_bytes:
                differing = sum(1 for a, b in zip(py_bytes, rs_bytes) if a != b)
                fail(f"{label}:{relative}: decoded pixels differ ({differing} bytes)")
            else:
                ok(f"{label}:{relative}: decoded pixels")
            continue

        py_bytes = py_path.read_bytes()
        rs_bytes = rs_path.read_bytes()
        if py_bytes == rs_bytes:
            ok(f"{label}:{relative}")
            continue
        py_text = py_bytes.decode("utf-8", errors="replace").splitlines()
        rs_text = rs_bytes.decode("utf-8", errors="replace").splitlines()
        first = next(
            (
                index
                for index, (a, b) in enumerate(zip(py_text, rs_text))
                if a != b
            ),
            min(len(py_text), len(rs_text)),
        )
        py_line = py_text[first] if first < len(py_text) else "<end>"
        rs_line = rs_text[first] if first < len(rs_text) else "<end>"
        fail(
            f"{label}:{relative}: bytes differ at line {first + 1}\n"
            f"    python: {py_line[:220]!r}\n"
            f"    rust:   {rs_line[:220]!r}"
        )


def normalize_text(text: str, replacements: dict[str, str]) -> str:
    for source, target in replacements.items():
        text = text.replace(source, target)
        text = text.replace(source.replace("\\", "\\\\"), target)
    return text


def run_cli(
    executable: Path,
    args: list[str],
    env: dict[str, str],
    cwd: Path,
) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(executable), *args],
        cwd=str(cwd),
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=300,
    )


def compare_cli_output(
    label: str,
    python_proc: subprocess.CompletedProcess,
    rust_proc: subprocess.CompletedProcess,
    replacements: dict[str, str],
) -> None:
    py_out = normalize_text(python_proc.stdout, replacements)
    rs_out = normalize_text(rust_proc.stdout, replacements)
    if python_proc.returncode != rust_proc.returncode:
        fail(f"{label}: exit {python_proc.returncode} != {rust_proc.returncode}")
    elif py_out != rs_out:
        py_lines = py_out.splitlines()
        rs_lines = rs_out.splitlines()
        index = next(
            (
                i
                for i, (a, b) in enumerate(zip(py_lines, rs_lines))
                if a != b
            ),
            min(len(py_lines), len(rs_lines)),
        )
        fail(
            f"{label}: stdout differs at line {index + 1}\n"
            f"    python: {(py_lines[index] if index < len(py_lines) else '<end>')!r}\n"
            f"    rust:   {(rs_lines[index] if index < len(rs_lines) else '<end>')!r}"
        )
    else:
        ok(f"{label}: stdout/exit")


def cli_section(workdir: Path) -> None:
    print("\n== CLI parity (mock upstream) ==")
    image_path, pdf_path = make_inputs(workdir)
    input_dir = workdir / "input_dir"
    input_dir.mkdir()
    shutil.copyfile(image_path, input_dir / "alpha.png")
    shutil.copyfile(image_path, input_dir / "beta.png")
    mock, mock_port = start_mock(workdir)
    try:
        cases = [
            (f"cli-{model}-default", model, [], image_path)
            for model in MODELS
        ] + [
            ("cli-doc-docling", "minicpm-ocr-doc", ["--format", "docling"], image_path),
            ("cli-table-docling", "minicpm-ocr-table", ["--format", "docling"], image_path),
            ("cli-chart-docling", "minicpm-ocr-chart", ["--format", "docling"], image_path),
            ("cli-formula-docling", "minicpm-ocr-formula", ["--format", "docling"], image_path),
            ("cli-doc-no-html-json", "minicpm-ocr-doc", ["--no-html", "--no-json"], image_path),
            ("cli-doc-pdf-paginate", "minicpm-ocr-doc", ["--paginate-output"], pdf_path),
            ("cli-text-pdf", "minicpm-ocr-text", [], pdf_path),
            ("cli-format-case", "minicpm-ocr-doc", ["--format", "DOCLING"], image_path),
            (
                "cli-paginate-underscore",
                "minicpm-ocr-doc",
                ["--paginate_output"],
                pdf_path,
            ),
            ("cli-directory-input", "minicpm-ocr-doc", [], input_dir),
        ]
        for label, model, extra, input_path in cases:
            env = pipeline_env(mock_port, model, layout=False)
            py_out = workdir / f"{label}-py"
            rs_out = workdir / f"{label}-rs"
            for directory in (py_out, rs_out):
                if directory.exists():
                    shutil.rmtree(directory)
            py_proc = run_cli(
                PY_CLI, [str(input_path), str(py_out), *extra], env, workdir
            )
            rs_proc = run_cli(
                RUST_CLI, [str(input_path), str(rs_out), *extra], env, workdir
            )
            replacements = {
                str(py_out): "<OUT>",
                str(rs_out): "<OUT>",
                str(input_path): "<IN>",
            }
            compare_cli_output(label, py_proc, rs_proc, replacements)
            if py_proc.returncode == 0 and rs_proc.returncode == 0:
                compare_trees(py_out, rs_out, label)
            else:
                if py_proc.stderr.strip() or rs_proc.stderr.strip():
                    fail(
                        f"{label}: stderr python={py_proc.stderr.strip()[:400]!r} "
                        f"rust={rs_proc.stderr.strip()[:400]!r}"
                    )
    finally:
        mock.terminate()
        mock.wait(timeout=10)


# ---------------------------------------------------------------------------
# HTTP
# ---------------------------------------------------------------------------


def normalize_payload(value, key: str | None = None):
    if isinstance(value, dict):
        return {name: normalize_payload(item, name) for name, item in value.items()}
    if isinstance(value, list):
        return [normalize_payload(item, key) for item in value]
    if key == "id" and isinstance(value, str):
        if value.startswith("ocr-"):
            return "<ocr-id>"
        if value.startswith("chatcmpl-"):
            return "<chatcmpl-id>"
        return value
    if key == "created":
        return 0
    if key == "base64":
        return "<base64>"
    if key == "message" and isinstance(value, str):
        if value.startswith("cannot decode image:"):
            return "<decode-error>"
    return value


def http_call(
    base_url: str,
    method: str,
    path: str,
    api_key: str | None,
    body: object | None = None,
    raw: bytes | None = None,
) -> tuple[int, str | None, object]:
    headers = {}
    if api_key is not None:
        headers["Authorization"] = f"Bearer {api_key}"
    if raw is not None or body is not None:
        headers["Content-Type"] = "application/json"
    response = httpx.request(
        method,
        f"{base_url}{path}",
        headers=headers,
        content=raw if raw is not None else (json.dumps(body) if body is not None else None),
        timeout=120.0,
    )
    try:
        payload = response.json()
    except Exception:
        payload = response.text
    return (
        response.status_code,
        response.headers.get("x-minicpmocr-partial"),
        normalize_payload(payload),
    )


def data_uri(image_bytes: bytes) -> str:
    encoded = base64.b64encode(image_bytes).decode("ascii")
    return f"data:image/png;base64,{encoded}"


def http_section(workdir: Path) -> None:
    print("\n== HTTP parity (mock upstream) ==")
    image_path, _pdf_path = make_inputs(workdir)
    image_bytes = image_path.read_bytes()
    uri = data_uri(image_bytes)
    image_b64 = uri.split(",", 1)[1]
    wide_image = Image.new("RGB", (300, 200), (200, 220, 240))
    ImageDraw.Draw(wide_image).rectangle((20, 20, 280, 180), fill=(40, 80, 160))
    wide_buffer = io.BytesIO()
    wide_image.save(wide_buffer, format="PNG")
    wide_uri = data_uri(wide_buffer.getvalue())

    mock, mock_port = start_mock(workdir)
    image_server, image_port = start_image_server(image_bytes)
    image_base = f"http://127.0.0.1:{image_port}"
    py_port = free_port()
    rs_port = free_port()
    aux_servers: list[ThreadingHTTPServer] = []
    aux_processes: list[subprocess.Popen] = []
    env = mock_env(mock_port, "minicpm-ocr-doc", layout=False)
    py_server = subprocess.Popen(
        [
            str(PY_SERVE),
            "--host",
            "127.0.0.1",
            "--port",
            str(py_port),
            "--api-key",
            "secret",
        ],
        cwd=str(workdir),
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    rs_server = subprocess.Popen(
        [
            str(RUST_SERVE),
            "--host",
            "127.0.0.1",
            "--port",
            str(rs_port),
            "--api-key",
            "secret",
        ],
        cwd=str(workdir),
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        text=True,
    )
    try:
        wait_health(f"http://127.0.0.1:{py_port}")
        wait_health(f"http://127.0.0.1:{rs_port}")
        py_base = f"http://127.0.0.1:{py_port}"
        rs_base = f"http://127.0.0.1:{rs_port}"

        def compare(
            label: str,
            method: str,
            path: str,
            api_key: str | None = "secret",
            body: object | None = None,
            raw: bytes | None = None,
            ignore_keys: tuple[str, ...] = (),
        ) -> None:
            py = http_call(py_base, method, path, api_key, body, raw)
            rs = http_call(rs_base, method, path, api_key, body, raw)
            py_status, py_partial, py_payload = py
            rs_status, rs_partial, rs_payload = rs
            if ignore_keys and isinstance(py_payload, dict) and isinstance(rs_payload, dict):
                py_payload = {
                    key: value
                    for key, value in py_payload.items()
                    if key not in ignore_keys
                }
                rs_payload = {
                    key: value
                    for key, value in rs_payload.items()
                    if key not in ignore_keys
                }
            if (py_status, py_partial) != (rs_status, rs_partial):
                fail(
                    f"{label}: status/partial {py_status}/{py_partial} != "
                    f"{rs_status}/{rs_partial}\n"
                    f"    python: {json.dumps(py_payload, ensure_ascii=False)[:600]}\n"
                    f"    rust:   {json.dumps(rs_payload, ensure_ascii=False)[:600]}"
                )
                return
            if py_payload != rs_payload:
                py_text = json.dumps(py_payload, ensure_ascii=False, indent=2)
                rs_text = json.dumps(rs_payload, ensure_ascii=False, indent=2)
                py_lines = py_text.splitlines()
                rs_lines = rs_text.splitlines()
                index = next(
                    (
                        i
                        for i, (a, b) in enumerate(zip(py_lines, rs_lines))
                        if a != b
                    ),
                    min(len(py_lines), len(rs_lines)),
                )
                fail(
                    f"{label}: body differs at line {index + 1}\n"
                    f"    python: {(py_lines[index] if index < len(py_lines) else '<end>')!r}\n"
                    f"    rust:   {(rs_lines[index] if index < len(rs_lines) else '<end>')!r}"
                )
                return
            ok(f"{label}")

        # Static routes.
        py_health = http_call(py_base, "GET", "/health", None)[2]
        rs_health = http_call(rs_base, "GET", "/health", None)[2]
        if isinstance(py_health, dict) and isinstance(rs_health, dict):
            py_layout = py_health.pop("layout_available", None)
            rs_layout = rs_health.pop("layout_available", None)
            if py_health == rs_health:
                ok("GET /health")
            else:
                fail(f"GET /health differ: {py_health} != {rs_health}")
            if py_layout != rs_layout:
                print(f"note layout_available differs: python={py_layout} rust={rs_layout}")
            else:
                ok("health layout_available")
        compare("GET /v1/models (no auth)", "GET", "/v1/models", api_key=None)
        compare("GET /v1/models", "GET", "/v1/models")
        compare("GET /models", "GET", "/models")
        compare("GET /v1/parse", "GET", "/v1/parse", api_key=None)
        compare("GET /parse", "GET", "/parse", api_key=None)
        compare("GET /nope", "GET", "/nope", api_key=None)
        compare("PUT /parse", "PUT", "/parse")
        compare("POST /nope", "POST", "/nope", body={})

        base_parse = {
            "model": "minicpm-ocr-doc",
            "content": [{"type": "image", "source": {"type": "base64", "data": uri}}],
        }
        for model in MODELS:
            compare(
                f"POST /v1/parse {model}",
                "POST",
                "/v1/parse",
                body={**base_parse, "model": model},
            )
        compare(
            "POST /parse no images",
            "POST",
            "/parse",
            body={"model": "minicpm-ocr-doc", "content": [{"type": "text", "text": "hi"}]},
        )
        compare(
            "POST /v1/parse unknown model",
            "POST",
            "/v1/parse",
            body={**base_parse, "model": "unknown-model"},
        )
        compare(
            "POST /v1/parse invalid content type",
            "POST",
            "/v1/parse",
            body={"content": [{"type": "foo"}]},
        )
        compare(
            "POST /v1/parse invalid source type",
            "POST",
            "/v1/parse",
            body={"content": [{"type": "image", "source": {"type": "foo"}}]},
        )
        compare(
            "POST /v1/parse invalid messages item",
            "POST",
            "/v1/parse",
            body={"messages": [1]},
        )
        compare(
            "POST /v1/parse no auth",
            "POST",
            "/v1/parse",
            api_key=None,
            body=base_parse,
        )
        compare(
            "POST /v1/parse bad auth",
            "POST",
            "/v1/parse",
            api_key="wrong",
            body=base_parse,
        )
        compare(
            "POST /v1/parse stream",
            "POST",
            "/v1/parse",
            body={**base_parse, "stream": True},
        )
        compare(
            "POST /v1/parse pydantic bool coercion",
            "POST",
            "/v1/parse",
            body={
                **base_parse,
                "stream": 0,
                "options": {"include_bounding_boxes": "no"},
            },
        )
        for name, options in [
            ("output_format", {"output_format": "html"}),
            ("table_format", {"table_format": "markdown"}),
            ("language", {"language": "zh"}),
            ("include_lines", {"include_lines": True}),
        ]:
            compare(
                f"POST /v1/parse unsupported {name}",
                "POST",
                "/v1/parse",
                body={**base_parse, "options": options},
            )
        compare(
            "POST /v1/parse response_schema",
            "POST",
            "/v1/parse",
            body={**base_parse, "response_schema": {"type": "object"}},
        )
        compare(
            "POST /v1/parse pages invalid",
            "POST",
            "/v1/parse",
            body={**base_parse, "options": {"pages": "x"}},
        )
        compare(
            "POST /v1/parse pages out of bounds",
            "POST",
            "/v1/parse",
            body={**base_parse, "options": {"pages": "2"}},
        )
        compare(
            "POST /v1/parse include flags",
            "POST",
            "/v1/parse",
            body={
                **base_parse,
                "options": {
                    "include_images": False,
                    "include_bounding_boxes": False,
                    "include_headers_footers": True,
                },
            },
        )
        compare(
            "POST /v1/parse ocr_options warning",
            "POST",
            "/v1/parse",
            body={**base_parse, "ocr_options": {}},
        )
        compare(
            "POST /v1/parse legacy messages",
            "POST",
            "/v1/parse",
            body={
                "model": "minicpm-ocr-table",
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "image_url", "image_url": {"url": uri}}
                        ],
                    }
                ],
            },
        )
        compare(
            "POST /v1/parse too many pages",
            "POST",
            "/v1/parse",
            body={
                **base_parse,
                "content": base_parse["content"] * 3,
            },
        )
        compare(
            "POST /v1/parse two pages",
            "POST",
            "/v1/parse",
            body={
                **base_parse,
                "content": base_parse["content"] * 2,
            },
        )
        compare(
            "POST /v1/parse page selection",
            "POST",
            "/v1/parse",
            body={
                **base_parse,
                "content": base_parse["content"] * 2,
                "options": {"pages": "2"},
            },
        )
        compare(
            "POST /v1/parse page range",
            "POST",
            "/v1/parse",
            body={
                **base_parse,
                "content": base_parse["content"] * 2,
                "options": {"pages": "1-2"},
            },
        )
        compare(
            "POST /v1/parse data url source",
            "POST",
            "/v1/parse",
            body={
                "model": "minicpm-ocr-text",
                "content": [
                    {"type": "image", "source": {"type": "url", "url": uri}}
                ],
            },
        )
        for label, url in [
            ("http url source", f"{image_base}/img.png"),
            ("http url redirect", f"{image_base}/redirect"),
            ("http url redirect without location", f"{image_base}/redirect-no-location"),
            ("http url 404", f"{image_base}/missing"),
            ("http url unsupported scheme", "file:///etc/passwd"),
        ]:
            compare(
                f"POST /v1/parse {label}",
                "POST",
                "/v1/parse",
                body={
                    "model": "minicpm-ocr-text",
                    "content": [
                        {"type": "image", "source": {"type": "url", "url": url}}
                    ],
                },
            )
        compare(
            "POST /v1/parse empty base64",
            "POST",
            "/v1/parse",
            body={
                "model": "minicpm-ocr-text",
                "content": [
                    {"type": "image", "source": {"type": "base64", "data": ""}}
                ],
            },
        )

        for model in MODELS:
            compare(
                f"POST /v1/chat/completions {model}",
                "POST",
                "/v1/chat/completions",
                body={
                    "model": model,
                    "messages": [
                        {
                            "role": "user",
                            "content": [
                                {"type": "image_url", "image_url": {"url": uri}}
                            ],
                        }
                    ],
                },
            )
        compare(
            "POST /chat/completions text only",
            "POST",
            "/chat/completions",
            body={
                "messages": [{"role": "user", "content": "hello"}],
            },
        )
        compare(
            "POST /v1/chat/completions too many images",
            "POST",
            "/v1/chat/completions",
            body={
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "image_url", "image_url": {"url": uri}},
                            {"type": "image_url", "image_url": {"url": uri}},
                        ],
                    }
                ]
            },
        )
        compare(
            "POST /v1/chat/completions invalid JSON",
            "POST",
            "/v1/chat/completions",
            raw=b"{not json",
        )
        compare(
            "POST /v1/chat/completions unknown model",
            "POST",
            "/v1/chat/completions",
            body={
                "model": "unknown-model",
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "image_url", "image_url": {"url": uri}}
                        ],
                    }
                ],
            },
        )
        compare(
            "POST /v1/parse invalid JSON",
            "POST",
            "/v1/parse",
            raw=b"{not json",
        )
        compare(
            "POST /v1/parse invalid escape",
            "POST",
            "/v1/parse",
            raw=b'{"model": "\\q"}',
        )
        for label, raw in [
            ("array body", b"[]"),
            ("string body", b'"abc"'),
            ("null body", b"null"),
            ("number body", b"123"),
            ("boolean body", b"true"),
        ]:
            compare(
                f"POST /v1/parse {label}",
                "POST",
                "/v1/parse",
                raw=raw,
            )
        compare(
            "POST /v1/parse invalid base64",
            "POST",
            "/v1/parse",
            body={
                "model": "minicpm-ocr-text",
                "content": [
                    {
                        "type": "image",
                        "source": {"type": "base64", "data": image_b64[:20] + "!!!!"},
                    }
                ],
            },
        )

        # Upstream failure path: every page fails -> 502 pipeline_failed.
        failing_server, failing_port = start_failing_upstream()
        aux_servers.append(failing_server)
        fail_env = dict(env)
        fail_env["OPENAI_API_BASE"] = f"http://127.0.0.1:{failing_port}/v1"
        fail_ports = (free_port(), free_port())
        for executable, port in zip((PY_SERVE, RUST_SERVE), fail_ports):
            process = subprocess.Popen(
                [
                    str(executable),
                    "--host",
                    "127.0.0.1",
                    "--port",
                    str(port),
                    "--api-key",
                    "secret",
                ],
                cwd=str(workdir),
                env=fail_env,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                text=True,
            )
            aux_processes.append(process)
            wait_health(f"http://127.0.0.1:{port}")
        fail_bases = tuple(f"http://127.0.0.1:{port}" for port in fail_ports)

        def compare_failure(label: str, path: str, body: object) -> None:
            py_resp = http_call(fail_bases[0], "POST", path, "secret", body=body)
            rs_resp = http_call(fail_bases[1], "POST", path, "secret", body=body)
            if py_resp == rs_resp:
                ok(label)
            else:
                fail(
                    f"{label}: differs\n"
                    f"    python: {json.dumps(py_resp[2], ensure_ascii=False)[:500]} "
                    f"(status {py_resp[0]})\n"
                    f"    rust:   {json.dumps(rs_resp[2], ensure_ascii=False)[:500]} "
                    f"(status {rs_resp[0]})"
                )

        compare_failure(
            "POST /v1/parse upstream 500",
            "/v1/parse",
            {
                "model": "minicpm-ocr-doc",
                "content": [
                    {"type": "image", "source": {"type": "base64", "data": wide_uri}}
                ],
            },
        )
        compare_failure(
            "POST /v1/chat/completions upstream 500",
            "/v1/chat/completions",
            {
                "model": "minicpm-ocr-doc",
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "image_url", "image_url": {"url": wide_uri}}
                        ],
                    }
                ],
            },
        )
        compare_failure(
            "POST /v1/parse partial pages",
            "/v1/parse",
            {
                "model": "minicpm-ocr-doc",
                "content": [
                    {"type": "image", "source": {"type": "base64", "data": uri}},
                    {"type": "image", "source": {"type": "base64", "data": wide_uri}},
                ],
            },
        )
        compare_failure(
            "POST /v1/chat/completions partial pages",
            "/v1/chat/completions",
            {
                "model": "minicpm-ocr-doc",
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "image_url", "image_url": {"url": uri}},
                            {"type": "image_url", "image_url": {"url": wide_uri}},
                        ],
                    }
                ],
            },
        )
    finally:
        for process in (py_server, rs_server, mock):
            process.terminate()
        for process in aux_processes:
            process.terminate()
        image_server.shutdown()
        image_server.server_close()
        for server in aux_servers:
            server.shutdown()
            server.server_close()
        for process in (py_server, rs_server, mock, *aux_processes):
            try:
                process.wait(timeout=10)
            except Exception:
                process.kill()


# ---------------------------------------------------------------------------
# Layout
# ---------------------------------------------------------------------------


def layout_section(workdir: Path) -> None:
    print("\n== Layout parity (PP-DocLayoutV3, mock upstream) ==")
    if not WORKSPACE_IMAGE.exists():
        fail(f"layout: missing image {WORKSPACE_IMAGE}")
        return
    mock, mock_port = start_mock(workdir)
    try:
        env = pipeline_env(mock_port, "minicpm-ocr-doc", layout=True)
        py_out = workdir / "layout-py"
        rs_out = workdir / "layout-rs"
        for directory in (py_out, rs_out):
            if directory.exists():
                shutil.rmtree(directory)
        py_proc = run_cli(PY_CLI, [str(WORKSPACE_IMAGE), str(py_out)], env, workdir)
        rs_proc = run_cli(RUST_CLI, [str(WORKSPACE_IMAGE), str(rs_out)], env, workdir)
        replacements = {
            str(py_out): "<OUT>",
            str(rs_out): "<OUT>",
            str(WORKSPACE_IMAGE): "<IN>",
        }
        compare_cli_output("layout-cli", py_proc, rs_proc, replacements)
        if py_proc.returncode != 0 or rs_proc.returncode != 0:
            fail(
                f"layout: cli failed python={py_proc.stderr[:400]!r} "
                f"rust={rs_proc.stderr[:400]!r}"
            )
            return
        py_file_dir = py_out / "1"
        rs_file_dir = rs_out / "1"
        py_json = json.loads((py_file_dir / "1.json").read_text(encoding="utf-8"))
        rs_json = json.loads((rs_file_dir / "1.json").read_text(encoding="utf-8"))
        compare_layout_json(py_json, rs_json)
        # Layout boxes may differ by a pixel or two (Pillow vs image-crate
        # resampling); crop filenames embed those boxes, so normalise them
        # before comparing the rendered text.
        for name in ("1.md", "1.html", "1_metadata.json"):
            py_text = normalize_layout_text((py_file_dir / name).read_text(encoding="utf-8"))
            rs_text = normalize_layout_text((rs_file_dir / name).read_text(encoding="utf-8"))
            if py_text == rs_text:
                ok(f"layout:{name}")
            else:
                py_lines = py_text.splitlines()
                rs_lines = rs_text.splitlines()
                index = next(
                    (
                        i
                        for i, (a, b) in enumerate(zip(py_lines, rs_lines))
                        if a != b
                    ),
                    min(len(py_lines), len(rs_lines)),
                )
                fail(
                    f"layout:{name}: differs at line {index + 1}\n"
                    f"    python: {(py_lines[index] if index < len(py_lines) else '<end>')[:200]!r}\n"
                    f"    rust:   {(rs_lines[index] if index < len(rs_lines) else '<end>')[:200]!r}"
                )
        py_assets = {
            normalize_layout_text(path.name)
            for path in (py_file_dir / "imgs").rglob("*.png")
        } if (py_file_dir / "imgs").exists() else set()
        rs_assets = {
            normalize_layout_text(path.name)
            for path in (rs_file_dir / "imgs").rglob("*.png")
        } if (rs_file_dir / "imgs").exists() else set()
        if py_assets == rs_assets:
            ok(f"layout: asset filenames ({len(py_assets)})")
        else:
            fail(
                "layout: asset filenames differ "
                f"missing={sorted(py_assets - rs_assets)[:6]} "
                f"extra={sorted(rs_assets - py_assets)[:6]}"
            )

        # Docling export from real layout output (headings/pictures/artifacts).
        py_docling = workdir / "layout-docling-py"
        rs_docling = workdir / "layout-docling-rs"
        for directory in (py_docling, rs_docling):
            if directory.exists():
                shutil.rmtree(directory)
        doc_args = [str(WORKSPACE_IMAGE), "--format", "docling"]
        py_proc = run_cli(PY_CLI, [doc_args[0], str(py_docling), *doc_args[1:]], env, workdir)
        rs_proc = run_cli(RUST_CLI, [doc_args[0], str(rs_docling), *doc_args[1:]], env, workdir)
        compare_cli_output(
            "layout-docling-cli",
            py_proc,
            rs_proc,
            {
                str(py_docling): "<OUT>",
                str(rs_docling): "<OUT>",
                str(WORKSPACE_IMAGE): "<IN>",
            },
        )
        if py_proc.returncode == 0 and rs_proc.returncode == 0:
            compare_layout_docling(py_docling / "1", rs_docling / "1")
        else:
            fail(
                f"layout-docling: cli failed python={py_proc.stderr[:300]!r} "
                f"rust={rs_proc.stderr[:300]!r}"
            )
    finally:
        mock.terminate()
        mock.wait(timeout=10)


IMAGE_BOX_RE = re.compile(r"img_in_image_box_\d+_\d+_\d+_\d+\.png")
DOCLING_IMAGE_RE = re.compile(r"(?:pictures[\\/])?image_\d+_[0-9a-f]{64}\.png")


def normalize_layout_text(text: str) -> str:
    """Blur crop filenames that embed sub-pixel-tolerant layout boxes."""
    text = IMAGE_BOX_RE.sub("img_in_image_box.png", text)
    return DOCLING_IMAGE_RE.sub("pictures/image.png", text)


def compare_docling_value(
    python_value, rust_value, path: str = "$", tolerance: float = 4.0
) -> None:
    """Compare Docling JSON, allowing bbox coordinates to differ slightly."""
    if (
        path.endswith("bbox")
        and isinstance(python_value, list)
        and isinstance(rust_value, list)
        and len(python_value) == len(rust_value)
    ):
        for py_coord, rs_coord in zip(python_value, rust_value):
            if (
                isinstance(py_coord, (int, float))
                and isinstance(rs_coord, (int, float))
                and abs(float(py_coord) - float(rs_coord)) > tolerance
            ):
                fail(
                    f"layout-docling: {path} differs: "
                    f"{python_value} != {rust_value} (tolerance {tolerance})"
                )
                return
        return
    if isinstance(python_value, dict) and isinstance(rust_value, dict):
        if set(python_value) != set(rust_value):
            fail(
                f"layout-docling: key sets differ at {path}: "
                f"missing={sorted(set(python_value) - set(rust_value))[:6]} "
                f"extra={sorted(set(rust_value) - set(python_value))[:6]}"
            )
        for key in python_value:
            if key in rust_value:
                compare_docling_value(
                    python_value[key], rust_value[key], f"{path}.{key}", tolerance
                )
        return
    if isinstance(python_value, list) and isinstance(rust_value, list):
        if len(python_value) != len(rust_value):
            fail(
                f"layout-docling: list length differs at {path}: "
                f"{len(python_value)} != {len(rust_value)}"
            )
            return
        for index, (py_item, rs_item) in enumerate(zip(python_value, rust_value)):
            compare_docling_value(py_item, rs_item, f"{path}[{index}]", tolerance)
        return
    if (
        path.endswith("bbox")
        and isinstance(python_value, list)
        and isinstance(rust_value, list)
        and len(python_value) == len(rust_value)
    ):
        return
    if isinstance(python_value, (int, float)) and isinstance(rust_value, (int, float)):
        allowed = 1e-9
        if path.endswith((".bbox.l", ".bbox.t", ".bbox.r", ".bbox.b")):
            allowed = tolerance
        elif path.endswith((".size.width", ".size.height")) and ".pictures[" in path:
            allowed = tolerance
        if abs(float(python_value) - float(rust_value)) > allowed:
            fail(
                f"layout-docling: {path} differs: "
                f"{python_value} != {rust_value}"
            )
        return
    if python_value != rust_value:
        fail(
            f"layout-docling: {path} differs: "
            f"{str(python_value)[:200]!r} != {str(rust_value)[:200]!r}"
        )


def compare_layout_docling(py_dir: Path, rs_dir: Path) -> None:
    py_path = py_dir / "1.docling.json"
    rs_path = rs_dir / "1.docling.json"
    py_doc = docling_normalized(json.loads(py_path.read_text(encoding="utf-8")))
    rs_doc = docling_normalized(json.loads(rs_path.read_text(encoding="utf-8")))
    before = len(FAILURES)
    compare_docling_value(py_doc, rs_doc)
    if len(FAILURES) == before:
        ok("layout-docling: document semantics")
    py_md = normalize_layout_text((py_dir / "1.docling.md").read_text(encoding="utf-8"))
    rs_md = normalize_layout_text((rs_dir / "1.docling.md").read_text(encoding="utf-8"))
    if py_md == rs_md:
        ok("layout-docling: markdown")
    else:
        fail("layout-docling: markdown differs")
    py_images = {
        DOCLING_IMAGE_RE.sub("image.png", path.name)
        for path in (py_dir / "pictures").glob("*.png")
    } if (py_dir / "pictures").is_dir() else set()
    rs_images = {
        DOCLING_IMAGE_RE.sub("image.png", path.name)
        for path in (rs_dir / "pictures").glob("*.png")
    } if (rs_dir / "pictures").is_dir() else set()
    if py_images == rs_images:
        ok(f"layout-docling: picture artifacts ({len(py_images)})")
    else:
        fail(
            f"layout-docling: picture artifacts differ "
            f"python={sorted(py_images)} rust={sorted(rs_images)}"
        )


def docling_normalized(value):
    if isinstance(value, dict):
        return {key: docling_normalized(item) for key, item in value.items()}
    if isinstance(value, list):
        return [docling_normalized(item) for item in value]
    if isinstance(value, str):
        return DOCLING_IMAGE_RE.sub("pictures/image.png", value)
    return value


def compare_layout_json(py_json: dict, rs_json: dict, tolerance: float = 4.0) -> None:
    if py_json.get("num_pages") != rs_json.get("num_pages"):
        fail(f"layout: num_pages {py_json.get('num_pages')} != {rs_json.get('num_pages')}")
        return
    for page_index, (py_page, rs_page) in enumerate(zip(py_json["pages"], rs_json["pages"])):
        py_blocks = py_page["blocks"]
        rs_blocks = rs_page["blocks"]
        if len(py_blocks) != len(rs_blocks):
            fail(
                f"layout: page {page_index + 1} block count {len(py_blocks)} != {len(rs_blocks)}"
            )
            continue
        py_labels = [block["label"] for block in py_blocks]
        rs_labels = [block["label"] for block in rs_blocks]
        if py_labels != rs_labels:
            fail(
                f"layout: page {page_index + 1} labels differ\n"
                f"    python: {py_labels}\n    rust:   {rs_labels}"
            )
            continue
        max_delta = 0.0
        bad_box = None
        content_mismatch = None
        for block_index, (py_block, rs_block) in enumerate(zip(py_blocks, rs_blocks)):
            if py_block.get("content") != rs_block.get("content"):
                content_mismatch = (block_index, py_block.get("content"), rs_block.get("content"))
                break
            for a, b in zip(py_block["bbox"], rs_block["bbox"]):
                max_delta = max(max_delta, abs(float(a) - float(b)))
            if any(
                abs(float(a) - float(b)) > tolerance
                for a, b in zip(py_block["bbox"], rs_block["bbox"])
            ):
                bad_box = (block_index, py_block["bbox"], rs_block["bbox"])
                break
        if content_mismatch:
            index, py_content, rs_content = content_mismatch
            fail(
                f"layout: page {page_index + 1} block {index} content differs\n"
                f"    python: {str(py_content)[:200]!r}\n"
                f"    rust:   {str(rs_content)[:200]!r}"
            )
        elif bad_box:
            index, py_box, rs_box = bad_box
            fail(
                f"layout: page {page_index + 1} block {index} bbox {py_box} != {rs_box} "
                f"(tolerance {tolerance})"
            )
        else:
            ok(
                f"layout: page {page_index + 1} labels/content/order "
                f"({len(py_blocks)} blocks, max bbox delta {max_delta:.2f}px)"
            )


# ---------------------------------------------------------------------------
# Benchmark
# ---------------------------------------------------------------------------


class ResourceSampler:
    """Sample a server process tree, the host and the GPU during a benchmark."""

    FIELDS = [
        "elapsed_s",
        "proc_cpu_s",
        "proc_cpu_cores",
        "proc_rss_mb",
        "proc_vms_mb",
        "proc_threads",
        "proc_handles",
        "host_cpu_pct",
        "host_mem_used_mb",
        "host_mem_available_mb",
        "gpu_util_pct",
        "gpu_mem_used_mb",
        "gpu_mem_total_mb",
        "upstream_cpu_cores",
        "upstream_rss_mb",
    ]

    def __init__(self, process: subprocess.Popen, label: str, upstream_port: int = 18016):
        self.process = process
        self.label = label
        self.upstream_port = upstream_port
        self.samples: list[dict] = []
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self._psutil = None
        self._started = time.time()
        self._upstream_pid: int | None = None
        self._nvidia_smi = shutil.which("nvidia-smi")

    def start(self) -> None:
        try:
            import psutil
        except ImportError:
            print(f"note: psutil not installed; no resource samples for {self.label}")
            return
        self._psutil = psutil
        self._upstream_pid = self._find_upstream()
        self._thread = threading.Thread(
            target=self._run, name=f"sample-{self.label}", daemon=True
        )
        self._thread.start()

    def _find_upstream(self) -> int | None:
        try:
            for conn in self._psutil.net_connections(kind="inet"):
                if (
                    conn.laddr
                    and conn.laddr.port == self.upstream_port
                    and conn.status == self._psutil.CONN_LISTEN
                    and conn.pid
                ):
                    return conn.pid
        except Exception:
            return None
        return None

    @staticmethod
    def _cpu_total(process) -> float:
        times = process.cpu_times()
        return times.user + times.system

    def _run(self) -> None:
        psutil = self._psutil
        previous_time = previous_cpu = previous_upstream = None
        upstream = None
        if self._upstream_pid:
            try:
                upstream = psutil.Process(self._upstream_pid)
            except Exception:
                upstream = None
        gpu = None
        counter = 0
        while not self._stop.wait(1.0):
            now = time.time()
            cpu_s = rss = vms = 0.0
            threads = handles = 0
            try:
                root = psutil.Process(self.process.pid)
                tree = [root, *root.children(recursive=True)]
            except Exception:
                tree = []
            if not tree:
                # The process exited (or is not visible yet); keep waiting for
                # stop and do not record a bogus zero-resource sample.
                continue
            for process in tree:
                try:
                    cpu_s += self._cpu_total(process)
                    info = process.memory_info()
                    rss += info.rss
                    vms += info.vms
                    threads += process.num_threads()
                    handles += getattr(process, "num_handles", lambda: 0)()
                except Exception:
                    continue
            upstream_cpu = upstream_rss = None
            if upstream is not None:
                try:
                    upstream_cpu = self._cpu_total(upstream)
                    upstream_rss = upstream.memory_info().rss
                except Exception:
                    upstream = None
            if counter % 5 == 0:
                gpu = self._gpu()
            counter += 1
            host = psutil.virtual_memory()
            cores = None
            if previous_time is not None and now > previous_time and tree:
                cores = (cpu_s - previous_cpu) / (now - previous_time)
            upstream_cores = None
            if (
                previous_time is not None
                and upstream_cpu is not None
                and previous_upstream is not None
            ):
                upstream_cores = (upstream_cpu - previous_upstream) / (now - previous_time)
            self.samples.append(
                {
                    "elapsed_s": round(now - self._started, 3),
                    "proc_cpu_s": round(cpu_s, 3),
                    "proc_cpu_cores": None if cores is None else round(cores, 3),
                    "proc_rss_mb": round(rss / 2**20, 2),
                    "proc_vms_mb": round(vms / 2**20, 2),
                    "proc_threads": threads,
                    "proc_handles": handles,
                    "host_cpu_pct": psutil.cpu_percent(None),
                    "host_mem_used_mb": round(host.used / 2**20, 2),
                    "host_mem_available_mb": round(host.available / 2**20, 2),
                    "gpu_util_pct": None if gpu is None else gpu[0],
                    "gpu_mem_used_mb": None if gpu is None else gpu[1],
                    "gpu_mem_total_mb": None if gpu is None else gpu[2],
                    "upstream_cpu_cores": None
                    if upstream_cores is None
                    else round(upstream_cores, 3),
                    "upstream_rss_mb": None
                    if upstream_rss is None
                    else round(upstream_rss / 2**20, 2),
                }
            )
            previous_time = now
            previous_cpu = cpu_s
            previous_upstream = upstream_cpu

    def _gpu(self):
        if not self._nvidia_smi:
            return None
        try:
            lines = subprocess.run(
                [
                    self._nvidia_smi,
                    "--query-gpu=utilization.gpu,memory.used,memory.total",
                    "--format=csv,noheader,nounits",
                ],
                capture_output=True,
                text=True,
                timeout=5,
            ).stdout.strip().splitlines()
            if not lines:
                return None
            parts = [part.strip() for part in lines[0].split(",")]
            return (float(parts[0]), float(parts[1]), float(parts[2]))
        except Exception:
            return None

    def stop(self) -> None:
        self._stop.set()
        if self._thread is not None:
            self._thread.join(timeout=5)

    def write(self, directory: Path) -> None:
        directory.mkdir(parents=True, exist_ok=True)
        if self.samples:
            with (directory / "resources.csv").open(
                "w", newline="", encoding="utf-8"
            ) as handle:
                writer = csv.DictWriter(handle, fieldnames=self.FIELDS)
                writer.writeheader()
                writer.writerows(self.samples)
        (directory / "resources.json").write_text(
            json.dumps(self.summary(), indent=2), encoding="utf-8"
        )

    def summary(self) -> dict:
        if not self.samples:
            return {"label": self.label, "samples": 0}

        def values(key):
            return [sample[key] for sample in self.samples if sample[key] is not None]

        def mean(items):
            return round(sum(items) / len(items), 3) if items else None

        cores = values("proc_cpu_cores")
        upstream_cores = values("upstream_cpu_cores")
        gpu_util = values("gpu_util_pct")
        gpu_mem = values("gpu_mem_used_mb")
        upstream_rss = values("upstream_rss_mb")
        first, last = self.samples[0], self.samples[-1]
        return {
            "label": self.label,
            "duration_s": round(last["elapsed_s"], 3),
            "samples": len(self.samples),
            "mean_cpu_cores": mean(cores),
            "peak_cpu_cores": max(cores) if cores else None,
            "cpu_time_s": round(last["proc_cpu_s"] - first["proc_cpu_s"], 3),
            "mean_rss_mb": round(
                sum(sample["proc_rss_mb"] for sample in self.samples)
                / len(self.samples),
                2,
            ),
            "peak_rss_mb": max(sample["proc_rss_mb"] for sample in self.samples),
            "peak_vms_mb": max(sample["proc_vms_mb"] for sample in self.samples),
            "peak_threads": max(sample["proc_threads"] for sample in self.samples),
            "peak_handles": max(sample["proc_handles"] for sample in self.samples),
            "host_mean_cpu_pct": round(
                sum(sample["host_cpu_pct"] for sample in self.samples)
                / len(self.samples),
                2,
            ),
            "host_peak_mem_used_mb": max(
                sample["host_mem_used_mb"] for sample in self.samples
            ),
            "upstream_mean_cpu_cores": mean(upstream_cores),
            "upstream_peak_rss_mb": max(upstream_rss) if upstream_rss else None,
            "gpu_mean_util_pct": mean(gpu_util),
            "gpu_peak_util_pct": max(gpu_util) if gpu_util else None,
            "gpu_peak_mem_used_mb": max(gpu_mem) if gpu_mem else None,
            "gpu_mem_total_mb": next(
                (
                    sample["gpu_mem_total_mb"]
                    for sample in self.samples
                    if sample["gpu_mem_total_mb"] is not None
                ),
                None,
            ),
        }


def benchmark_section(workdir: Path) -> None:
    print("\n== Real-upstream benchmark ==")
    if not WORKSPACE_IMAGE.exists():
        fail(f"bench: missing image {WORKSPACE_IMAGE}")
        return
    benchmark_script = PYREPO / "benchmarks" / "benchmark_minicpm.py"
    timestamp = time.strftime("%Y-%m-%d_%H%M%S")
    results_root = ROOT / "benchmarks" / "results" / timestamp
    results_root.mkdir(parents=True, exist_ok=True)
    py_port = free_port()
    rs_port = free_port()
    env = pipeline_env(18016, "minicpm-ocr-doc", layout=True)
    env["MAX_WORKERS"] = "8"
    env["MINICPM_OCR_SERVER_MAX_CONCURRENT"] = "8"
    for executable, port, name in (
        (PY_SERVE, py_port, "python"),
        (RUST_SERVE, rs_port, "rust"),
    ):
        output = results_root / name
        output.mkdir(parents=True, exist_ok=True)
        process = subprocess.Popen(
            [
                str(executable),
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
                "--max-concurrent",
                "8",
            ],
            cwd=str(workdir),
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            text=True,
        )
        sampler = ResourceSampler(process, name)
        sampler.start()
        try:
            wait_health(f"http://127.0.0.1:{port}", timeout=120)
            base = f"http://127.0.0.1:{port}"
            print(f"-- benchmark {name} @ {base}")
            proc = subprocess.run(
                [
                    str(PYTHON),
                    str(benchmark_script),
                    "--base-url",
                    base,
                    "--output",
                    str(output),
                ],
                cwd=str(PYREPO),
                env=env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=3600,
            )
            if proc.returncode != 0:
                fail(
                    f"bench {name}: exit {proc.returncode}\n"
                    f"{proc.stdout[-1000:]}\n{proc.stderr[-1000:]}"
                )
            else:
                ok(f"bench {name}: completed")
        finally:
            sampler.stop()
            sampler.write(output)
            process.terminate()
            try:
                process.wait(timeout=15)
            except Exception:
                process.kill()

    py_summary = results_root / "python" / "summary.json"
    rs_summary = results_root / "rust" / "summary.json"
    if py_summary.exists() and rs_summary.exists():
        write_benchmark_comparison(results_root, py_summary, rs_summary)
    else:
        fail("bench: summary.json missing")


def write_benchmark_comparison(
    results_root: Path, py_summary_path: Path, rs_summary_path: Path
) -> None:
    py_summary = json.loads(py_summary_path.read_text(encoding="utf-8"))
    rs_summary = json.loads(rs_summary_path.read_text(encoding="utf-8"))
    lines = [
        "# Python vs Rust benchmark comparison",
        "",
        f"Generated: {time.strftime('%Y-%m-%d %H:%M:%S')}",
        "",
        "| case | model | endpoint | concurrency | python rps | rust rps | speedup | python p95 ms | rust p95 ms |",
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- |",
    ]

    def key_of(case: dict) -> tuple:
        return (
            case.get("name", ""),
            case.get("model", ""),
            case.get("endpoint", ""),
            case.get("concurrency", 0),
        )

    def cases(summary: dict) -> dict[tuple, dict]:
        return {key_of(case): case for case in summary.get("cases", [])}

    def latency_p95(case: dict) -> float:
        latency = case.get("latency_ms") or {}
        return float(latency.get("p95") or case.get("p95_ms") or 0)

    py_cases = cases(py_summary)
    rs_cases = cases(rs_summary)
    for key, py_case in py_cases.items():
        rs_case = rs_cases.get(key)
        if rs_case is None:
            continue
        py_rps = float(py_case.get("rps") or 0)
        rs_rps = float(rs_case.get("rps") or 0)
        speedup = rs_rps / py_rps if py_rps else 0
        lines.append(
            "| {name} | {model} | {endpoint} | {conc} | {py:.2f} | {rs:.2f} | {speedup:.2f}x | "
            "{py_p95:.1f} | {rs_p95:.1f} |".format(
                name=key[0],
                model=key[1] or "-",
                endpoint=key[2],
                conc=key[3],
                py=py_rps,
                rs=rs_rps,
                speedup=speedup,
                py_p95=latency_p95(py_case),
                rs_p95=latency_p95(rs_case),
            )
        )

    def smoke(summary: dict) -> tuple[int, int]:
        checks = summary.get("smoke") or []
        failures = sum(1 for item in checks if not item.get("ok"))
        return len(checks), failures

    py_checks, py_failures = smoke(py_summary)
    rs_checks, rs_failures = smoke(rs_summary)
    lines += [
        "",
        "## Functional checks",
        "",
        f"- Python: {py_checks} checks, {py_failures} failures",
        f"- Rust: {rs_checks} checks, {rs_failures} failures",
        "",
        "## Errors",
        "",
        f"- Python: {py_summary.get('totals', {}).get('load_errors', 'n/a')} load errors",
        f"- Rust: {rs_summary.get('totals', {}).get('load_errors', 'n/a')} load errors",
    ]
    def load_resources(name: str) -> dict:
        path = results_root / name / "resources.json"
        try:
            return json.loads(path.read_text(encoding="utf-8"))
        except Exception:
            return {}

    py_resources = load_resources("python")
    rs_resources = load_resources("rust")
    if py_resources or rs_resources:
        def value(resources: dict, key: str) -> str:
            raw = resources.get(key)
            if raw is None:
                return "n/a"
            if isinstance(raw, float):
                return f"{raw:.2f}"
            return str(raw)

        resource_rows = [
            ("duration", "duration_s"),
            ("mean CPU (cores)", "mean_cpu_cores"),
            ("peak CPU (cores)", "peak_cpu_cores"),
            ("CPU time (s)", "cpu_time_s"),
            ("mean RSS (MB)", "mean_rss_mb"),
            ("peak RSS (MB)", "peak_rss_mb"),
            ("peak VMS (MB)", "peak_vms_mb"),
            ("peak threads", "peak_threads"),
            ("peak handles", "peak_handles"),
            ("host mean CPU (%)", "host_mean_cpu_pct"),
            ("host peak used memory (MB)", "host_peak_mem_used_mb"),
            ("upstream mean CPU (cores)", "upstream_mean_cpu_cores"),
            ("upstream peak RSS (MB)", "upstream_peak_rss_mb"),
            ("GPU mean util (%)", "gpu_mean_util_pct"),
            ("GPU peak util (%)", "gpu_peak_util_pct"),
            ("GPU peak memory (MB)", "gpu_peak_mem_used_mb"),
            ("GPU total memory (MB)", "gpu_mem_total_mb"),
        ]
        lines += [
            "",
            "## Resource usage",
            "",
            "Server process tree sampled at 1 s; host and upstream server included; "
            "GPU sampled every 5 s.",
            "",
            "| metric | python | rust |",
            "| --- | --- | --- |",
        ]
        lines += [
            f"| {label} | {value(py_resources, key)} | {value(rs_resources, key)} |"
            for label, key in resource_rows
        ]

    comparison = results_root / "comparison.md"
    comparison.write_text("\n".join(lines) + "\n", encoding="utf-8")
    ok(f"bench: comparison written to {comparison}")


# ---------------------------------------------------------------------------


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--sections",
        default="cli,http,layout",
        help="comma-separated: cli,http,layout",
    )
    parser.add_argument(
        "--bench",
        action="store_true",
        help="also run the real-upstream benchmark comparison",
    )
    args = parser.parse_args()
    sections = {section.strip() for section in args.sections.split(",") if section.strip()}

    for executable in (PYTHON, PY_CLI, PY_SERVE, RUST_CLI, RUST_SERVE):
        if not executable.exists():
            print(f"missing executable: {executable}", file=sys.stderr)
            return 2

    workdir = Path(tempfile.mkdtemp(prefix="minicpm-parity-"))
    print(f"workdir: {workdir}")
    try:
        if "cli" in sections:
            cli_section(workdir)
        if "http" in sections:
            http_section(workdir)
        if "layout" in sections:
            layout_section(workdir)
        if args.bench:
            benchmark_section(workdir)
    except Exception:
        traceback.print_exc()
        FAILURES.append("harness crashed")
    finally:
        shutil.rmtree(workdir, ignore_errors=True)

    print(f"\n{PASSES} checks passed, {len(FAILURES)} failed")
    if FAILURES:
        print("\nFailures:")
        for failure in FAILURES:
            print(f"- {failure}")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())