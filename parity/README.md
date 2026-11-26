# Parity harness — Python `docmore_minicpm_ocr` vs Rust port

`run_parity.py` starts the Python package's deterministic mock upstream
(`tests/mock_server.py`) and runs both implementations against it. Run it with
the Python project's virtualenv (it needs Pillow and httpx):

```sh
D:/Projects/docmore-projects/docmore_minicpm_ocr/.venv/Scripts/python.exe \
    parity/run_parity.py                 # cli + http + layout
D:/Projects/docmore-projects/docmore_minicpm_ocr/.venv/Scripts/python.exe \
    parity/run_parity.py --bench         # also real-upstream benchmark
```

Both release binaries must exist (`cargo build --release`).

## What is compared

**CLI (`--sections cli`)** — for each of the six aliases, plus docling exports
for doc/table/chart/formula, `--no-html --no-json`, a two-page PDF with
`--paginate-output`, and a text-mode PDF:

- exit code and stdout (paths normalised to `<IN>`/`<OUT>`),
- every output file byte for byte,
- PNG assets after decoding (identical dimensions and RGB bytes; the PNG
  container bytes differ between Pillow and the Rust `image` crate).

**HTTP (`--sections http`)** — both servers with an API key against the mock:

- `GET /health`, `/v1/models`, `/models`, the 405 on `GET /v1/parse`,
  unknown routes and methods,
- `POST /v1/parse` for all six aliases, legacy `messages[]`, data-URI sources,
  page selection, include flags, `ocr_options`, unsupported options and
  `response_schema`, no/bad auth, streaming, too many pages, empty/invalid
  base64 and invalid JSON,
- `POST /v1/chat/completions` for all six aliases, text-only, too many images,
  unknown model and invalid JSON.

Bodies are normalised only for generated `id`, `created` timestamps and base64
image payloads; status, headers (`X-MinicpmOcr-Partial`), warnings, errors and
all other fields must match exactly.

**Layout (`--sections layout`)** — `test_files/1.jpg` through the real
PP-DocLayoutV3 ONNX model (mock VLM):

- block count, labels, reading order and content must match exactly,
- each bbox coordinate may differ by at most 4 px (observed: ≤ 2 px),
- Markdown/HTML/metadata compare after normalising crop filenames that embed
  those boxes, and the crop file set must match.

**Benchmark (`--bench`)** — starts both servers against the real MiniCPM-OCR
endpoint (`OPENAI_API_BASE`, default `http://127.0.0.1:18016/v1`) and runs
`benchmarks/benchmark_minicpm.py` on `test_files/1.jpg` for each, sequentially.
Results go to `benchmarks/results/<timestamp>/{python,rust}/`, and
`comparison.md` tabulates throughput/latency plus functional-check results and
per-second CPU/RSS/thread/handle samples for the server, host, upstream model
process and GPU.

## Current result

`186 checks passed, 0 failed` (CLI 108, HTTP 68, layout 10) plus the
real-upstream benchmark; see the latest `benchmarks/results/*/comparison.md`.

## Accepted differences

- PDF rasterization: hayro vs PyMuPDF, semantically equivalent (page count,
  size policy and content; not pixel-identical).
- Docling export: same document semantics and exact JSON for mock inputs; the
  serializer is this crate's own, not docling-core. Layout-mode Docling is
  compared semantically with the same 4 px bbox (and picture-size) tolerance,
  because its boxes come from ONNX layout.
- PNG/JPEG encoder bytes.
- ONNX layout boxes: ≤ 4 px tolerance (observed ≤ 2 px).
- Malformed JSON errors emulate CPython's `json.JSONDecodeError` (`pos`, `msg`)
  and FastAPI's `json_invalid` envelope for the tested classes; schema-level
  pydantic type errors for wrong field types are approximated, not byte-equal.