# docmore-minicpm-ocr-rust

A pure-Rust rewrite of the Python package
[`docmore_minicpm_ocr`](../docmore_minicpm_ocr) (0.3.0): a two-stage
document-OCR pipeline plus a CLI and an OpenAI-compatible HTTP service.

- **Stage 1 — layout:** PP-DocLayoutV3 ONNX detects text, titles, tables,
  formulas, charts, seals and pictures, and establishes reading order.
- **Stage 2 — recognition:** each region is cropped and sent to a
  MiniCPM-OCR OpenAI-compatible endpoint with a prompt chosen by label.
- Results are assembled in reading order into Markdown / HTML / structured
  JSON, optionally exported as a DoclingDocument.

The crate exposes the library `docmore_minicpm_ocr`, the CLI binaries
`docmore-minicpm-ocr` and `minicpm-ocr`, and the server binary
`docmore-minicpm-ocr-serve`.

## Build

```sh
cargo build --release
cargo test
```

Binaries are written to `target/release/`.

## Release package

`scripts/package_release.sh` builds a complete Linux deployment bundle. On
Windows, run it from Git Bash: it re-executes itself in WSL (set `WSL_DISTRO`
to choose the distro) and builds there. The default package contains the three
release binaries, ONNX Runtime 1.32.0, the PP-DocLayoutV3 ONNX model,
`run-server.sh`, an installer, a systemd unit, `.env.example`, checksums and a
smoke test (`/health` must report `layout_available:true`).

```sh
bash scripts/package_release.sh
# complete package (default): dist/docmore_minicpm_ocr_rust-<version>-linux-x86_64.tar.gz
```

Useful options:

- `--skip-build --bin-dir DIR` — package existing Linux release binaries.
- `--build-dir DIR` — Linux-filesystem cargo build directory (defaults to
  `~/.cache/docmore-minicpm-ocr/build` for a checkout under `/mnt`).
- `--model-dir DIR` / `--ort-version VER` / `--ort-wheel FILE` / `--ort-lib FILE`
  — choose the bundled layout assets.
- `--without-model` / `--without-ort` — produce a slim package (layout
  unavailable), or `--no-smoke` to skip the startup check.

The generated installer is intentionally non-destructive:

```sh
tar xzf dist/docmore_minicpm_ocr_rust-*.tar.gz
cd docmore_minicpm_ocr_rust-*
sudo ./install.sh --prefix /opt/docmore-minicpm-ocr
# edit /opt/docmore-minicpm-ocr/.env, then:
sudo systemctl start docmore-minicpm-ocr
```

Layout detection loads ONNX Runtime dynamically. `ort` 2.0.0-rc.15 needs
**ONNX Runtime ≥ 1.31**; set `ORT_DYLIB_PATH` to the runtime library
(`onnxruntime.dll` on Windows, `libonnxruntime.so` elsewhere). Without it the
loader tries, in order, the executable directory, the working directory,
Python virtualenvs beside this crate, common conda/Python installations and
`PATH`, and picks the first runtime the binding can actually load. If none is
found, the pipeline falls back to whole-page OCR exactly like the Python
implementation, and `/health` reports `layout_available: false`.

The PP-DocLayoutV3 model directory is discovered from
`models/PP-DocLayoutV3-onnx`, `../docmore_paddleocr_vl/models/PP-DocLayoutV3-onnx`
and `../docmore_glmocr/models/PP-DocLayoutV3-onnx`, or set `LAYOUT_MODEL_DIR`.

## CLI

```sh
docmore-minicpm-ocr INPUT_PATH OUTPUT_PATH [OPTIONS]
```

`INPUT_PATH` is a PDF/image file or a directory of them; `OUTPUT_PATH` is
created when missing. Each input `name.ext` writes into `OUTPUT_PATH/name/`:

| file | content |
| ---- | ------- |
| `name.md` | merged Markdown (reading order) |
| `name.html` | merged HTML |
| `name.json` | structured pages/blocks (unless `--no-json`) |
| `name_metadata.json` | per-page size/token/chunk counters |
| `imgs/page_NNNN/*.png` | cropped image assets |
| `name.docling.json`, `name.docling.md` | with `--format docling` |

Options mirror the Python CLI: `--page-range 1-5,7`, `--max-output-tokens`,
`--max-workers`, `--max-retries`, `--save-html/--no-html`,
`--save-json/--no-json`, `--batch-size`, `--paginate-output` and
`--format default|docling` (case-insensitive).

Model aliases select the pipeline:

| alias | behaviour |
| ----- | --------- |
| `minicpm-ocr-doc` | layout + per-region VLM (default) |
| `minicpm-ocr-table` | whole page, `Table Recognition:` |
| `minicpm-ocr-text` | whole page, `Text Recognition:` |
| `minicpm-ocr-formula` | whole page, `Formula Recognition:` |
| `minicpm-ocr-seal` | whole page, `Seal Recognition:` |
| `minicpm-ocr-chart` | whole page, `Chart to Table:` |

## Server

```sh
docmore-minicpm-ocr-serve --host 0.0.0.0 --port 18900 [--api-key KEY]... [--max-concurrent 4]
```

Routes (both with and without the `/v1` prefix):

- `GET /health`
- `GET /v1/models`, `GET /models`
- `POST /v1/parse`, `POST /parse` — unified-parse/v1 (`content[]` images as
  base64/data URI, optional URL; legacy `messages[]` accepted)
- `POST /v1/chat/completions`, `POST /chat/completions` — one page per image,
  `X-MinicpmOcr-Partial: 1` marks partial results

Errors use the OpenAI envelope `{"error": {message, type, param, code}}` with
the Python implementation's status codes and messages (including 405 on
`GET /parse`, auth, unsupported options, page ranges and image sources).

`/v1/parse` options: `output_format` (markdown only), `table_format` (html
only), `language` (`auto` only), `include_bounding_boxes`, `include_images`,
`pages` (`"1-5,7"`), `include_headers_footers`; `stream`,
`response_schema` and non-empty `ocr_options` are rejected/warned exactly as in
Python. Request bodies are parsed and reported with CPython-compatible JSON
error positions.

### Configuration

Pipeline (shared by CLI and server):

| variable | default | meaning |
| -------- | ------- | ------- |
| `OPENAI_API_BASE` | `http://127.0.0.1:18016/v1` | MiniCPM-OCR endpoint |
| `OPENAI_MODEL_NAME` | `minicpm-ocr-doc` | alias or explicit mode |
| `OPENAI_API_KEY` | empty | upstream bearer token |
| `PIPELINE_MODE` | empty | `doc`/`table`/`text`/`formula`/`seal`/`chart` override |
| `MAX_WORKERS` | `8` | recognition worker threads |
| `MAX_OUTPUT_TOKENS`, `MAX_RETRIES`, `TIMEOUT`, `TEMPERATURE`, `TOP_P` | Python defaults | VLM client |
| `USE_LAYOUT_DETECTION` | `true` | stage 1 on/off |
| `LAYOUT_MODEL_DIR` | auto | directory with `inference.onnx` |
| `LAYOUT_TARGET_SIZE`, `LAYOUT_THRESHOLD`, `LAYOUT_NMS`, `LAYOUT_UNCLIP_RATIO`, `LAYOUT_PROVIDER` | `800`, `0.3`, `true`, `1,1`, `auto` | layout runtime |
| `IMAGE_DPI`, `MIN_IMAGE_DIM`, `MIN_PDF_IMAGE_DIM` | `200`, `1536`, `1024` | input rendering |
| `INCLUDE_HEADERS_FOOTERS`, `USE_SEAL_RECOGNITION`, `USE_CHART_RECOGNITION`, `SHOW_FORMULA_NUMBER`, `PRETTIFY_MARKDOWN` | Python defaults | output policy |

Server (`MINICPM_OCR_SERVER_` prefix): `HOST`, `PORT`, `API_KEYS` (comma
separated), `MAX_PAGES`, `MAX_IMAGE_BYTES`, `MAX_CONCURRENT`, `PAGE_SEPARATOR`,
`ALLOW_URL_FETCH`, `ALLOW_PRIVATE_URLS`, `URL_FETCH_TIMEOUT`,
`URL_FETCH_MAX_REDIRECTS`.

`.env` and `local.env` are read from the working directory; process
environment wins. `DOCMORE_MINICPM_OCR_BASE_DIR` overrides the project base
directory used for model discovery.

## Behavioral parity

`parity/run_parity.py` runs the Python package and this crate against the same
deterministic mock upstream and compares outputs and the HTTP contract; the
current run passes 186 checks (CLI 108, HTTP 68, layout 10), see
[`parity/README.md`](parity/README.md). A real-upstream load comparison uses
the Python project's `benchmarks/benchmark_minicpm.py` against both servers and
writes `benchmarks/results/<timestamp>/comparison.md` (27 cases, 672 load
requests, plus per-second server/host/upstream/GPU resource samples; latest:
`benchmarks/results/2026-11-26_194655/comparison.md`).

Accepted differences (user-approved): PDF rasterization is semantically
equivalent (hayro vs PyMuPDF), Docling export is semantically equivalent
(docling-core vs this crate's document model), image encoder bytes differ with
identical decoded pixels, and ONNX layout boxes may differ by a couple of
pixels from OpenCV/Pillow preprocessing. Everything downstream — prompts,
reading order, block labels/content, Markdown/HTML/JSON, HTTP bodies and error
envelopes — is compared.

## Layout

```
src/
  lib.rs            crate root (settings, schema, error, ...)
  mode.rs           six aliases, pipeline modes
  prompts.rs        label → prompt/task routing
  table.rs          OTSL → HTML
  postprocess.rs    markdown cleanup/formatting
  geometry.rs       overlap filtering, mask polygons
  layout.rs         PP-DocLayoutV3 ONNX, ORT discovery, reading order
  input.rs, pdf.rs  image/PDF loading (hayro)
  model/            VLM client + two-stage pipeline
  api.rs            convert() and per-file output writing
  docling.rs        DoclingDocument construction and serialization
  cli.rs            CLI
  server/           axum routes, schemas, image sources, unified-parse
  jsonfmt.rs        Python-compatible JSON formatting
parity/             Python-vs-Rust comparison harness
benchmarks/         real-upstream load-comparison results
scripts/            Linux release/deployment package generator
```