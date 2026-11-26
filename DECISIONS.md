# Decisions — docmore_minicpm_ocr → Rust

Numbered in decision order; never renumbered. Statuses: accepted / superseded.

## ADR-001: Deliver the full application, not a library fragment
Status: accepted (2026-11-26)

Context: the Python package exposes a library (`convert`, `InferenceManager`,
`to_docling_document`), two CLI entry points, and an HTTP service
(`/v1/models`, `/health`, `/v1/chat/completions`, `/v1/parse`, aliases without
`/v1`). The user selected “完整应用”.

Decision: the Rust crate contains the library, CLI binaries
`docmore-minicpm-ocr` / `minicpm-ocr`, and `docmore-minicpm-ocr-serve`.

Consequences: HTTP and filesystem contracts must be ported, not just the OCR
core. Library API is idiomatic Rust with the same semantics.

## ADR-002: Full feature parity, including all six model aliases
Status: accepted (2026-11-26)

Context: `minicpm-ocr-doc` runs PP-DocLayoutV3 + VLM; `-table`, `-text`,
`-formula`, `-seal`, `-chart` run whole-page single-block recognition with a
forced prompt. HTTP rejects unknown models with 404 `model_not_found`.

Decision: port all six aliases, all prompts/labels/switches, PDF and image
input, Markdown/HTML/JSON/metadata, Docling export, URL/base64 image sources,
SSRF guard, auth, pagination and parse options.

Consequences: every documented route, CLI flag and env var has a Rust
counterpart. Unsupported parse options keep their exact 400 envelopes.

## ADR-003: PDF and Docling are semantically equivalent
Status: accepted (2026-11-26)

Context: PyMuPDF rasterization and docling-core serialization are Python/C++
specific. A pure-Rust port cannot produce identical pixels or byte-identical
Docling JSON without reimplementing MuPDF and docling-core exactly.

Decision: rasterize PDF with the pure-Rust `hayro` renderer at the same
DPI/min-short-side policy, and emit a DoclingDocument-compatible JSON
(`schema_name: DoclingDocument`, `version: 1.12.0`, pages/items/provenance/
tables/pictures). Compare page size and decoded pixels within tolerance; compare
Docling content structurally.

Consequences: PDF pixels and Docling JSON ordering/IDs may differ; item
semantics, labels, bboxes, text and tables must match.

## ADR-004: Proof strategy — deterministic mock E2E + real benchmark
Status: accepted (2026-11-26)

Context: the real VLM is non-deterministic enough to obscure porting bugs, and
the Python `tests/mock_server.py` already provides prompt-keyed canned outputs.

Decision:
1. Record Python behavior on a fixture corpus (all six aliases, CLI, HTTP,
   error paths) against the mock upstream; replay the same corpus against the
   Rust app.
2. Compare pure functions via recorded JSON vectors (`parity/fixtures/`).
3. Compare ONNX layout box lists with tolerance, and use recorded layout boxes
   for deterministic downstream comparison.
4. Run the same HTTP load harness against Python and Rust with the real
   upstream on `test_files/1.jpg`; report latency/throughput side by side.

Consequences: parity claims are backed by executable evidence; intentional
differences are listed in `parity/README.md`.

## ADR-005: One crate with lib + three binaries
Status: accepted (2026-11-26)

Context: rust-anything’s whole-app layout assumes `rust/app` inside the original
repository; the user asked for a separate `docmore_minicpm_ocr_rust` project.

Decision: one Cargo package `docmore-minicpm-ocr-rust` whose library is named
`docmore_minicpm_ocr`, plus binaries `docmore-minicpm-ocr`, `minicpm-ocr`, and
`docmore-minicpm-ocr-serve`.

Consequences: simple builds and a stable `use docmore_minicpm_ocr::...` API. The
port plan lives at the repository root (`MAP.md`).

## ADR-006: ONNX Runtime through `ort` with a dynamic library
Status: accepted (2026-11-26)

Context: PP-DocLayoutV3 is an ONNX model (~124 MB) and Python uses
onnxruntime 1.32. `ort` 2.0.0-rc.15 supports `load-dynamic`, avoiding a build-time
download and C toolchain requirements.

Decision: depend on `ort` with `load-dynamic` + `api-31`; resolve the runtime
library from `ORT_DYLIB_PATH`, then the executable directory, working
directory, Python virtualenvs beside this crate, known conda/Python
installations and `PATH`. Every existing candidate is tried until one loads,
because a stale `onnxruntime.dll` on `PATH` must not shadow a compatible
runtime. If none can be loaded, layout falls back to whole-page OCR exactly as
Python does when onnxruntime is unavailable.

Consequences: the Rust binary can reuse an existing ONNX Runtime installation;
`ort` 2.0.0-rc.15 requires ONNX Runtime ≥ 1.31, so older system copies are
skipped rather than reported as available. Running layout requires a compatible
DLL; `layout_available` reports the same condition.

## ADR-007: PDF rendering with `hayro`
Status: accepted (2026-11-26)

Context: PyMuPDF is a C++ dependency; no pure-Rust crate matches it exactly.
`hayro` 0.9 is a pure-Rust PDF rasterizer with no unsafe code.

Decision: use `hayro::render` with `x_scale = y_scale = max(dpi/72, min_dim /
short_side)` and a white background, mirroring `pdf_to_images` policy.

Consequences: semantic PDF support (multi-page, page ranges, white background);
pixel differences are accepted per ADR-003.

## ADR-008: Python-compatible JSON emission
Status: accepted (2026-11-26)

Context: the Python outputs use `json.dumps(..., indent=2)`; the structured
document uses `ensure_ascii=False` while metadata uses the default
`ensure_ascii=True`. Byte parity of `.json` files is part of the evidence.

Decision: construct ordered JSON values and serialize with a small formatter
that matches Python’s `indent=2` layout and string escaping (including
`ensure_ascii`), rather than relying on serde_json’s pretty format.

Consequences: `.json` and `_metadata.json` are byte-identical for the same
inputs; floats use Python `repr`-compatible formatting where they occur.

## ADR-009: Settings precedence and env compatibility
Status: accepted (2026-11-26)

Context: pydantic-settings reads `.env` and `local.env` from the current working
directory, with real environment variables winning. Server settings use the
`MINICPM_OCR_SERVER_` prefix and only `local.env`.

Decision: implement a small dotenv loader; merge `.env` then `local.env` then the
process environment (highest). Implement typed getters with pydantic-compatible
boolean/int/float/list parsing. `LAYOUT_MODEL_DIR=""` resolves by auto-detection.

Consequences: existing deployments keep working; no Python runtime needed.

## ADR-010: HTTP framework and concurrency
Status: accepted (2026-11-26)

Context: FastAPI handlers offload pipeline work to threads and bound
`/v1/parse` with `MAX_CONCURRENT`. The pipeline itself uses nested thread pools.

Decision: axum 0.8 on tokio; image decoding and pipeline calls run in
`spawn_blocking`; a `tokio::sync::Semaphore` with `MAX_CONCURRENT` permits wraps
`/v1/parse` and `/v1/chat/completions` pipeline calls; the pipeline uses a
scoped thread pool bounded by `MAX_WORKERS`.

Consequences: the event loop never blocks; concurrency limits match the Python
service; responses keep the same headers/status codes.

## ADR-011: Layout preprocessing parity policy
Status: accepted (2026-11-26)

Context: Python uses OpenCV `INTER_CUBIC` for 800×800 layout preprocessing and
cv2 mask contours/unclip; bit-exact OpenCV emulation is out of scope.

Decision: implement cubic resampling with the OpenCV coefficient convention
(a = -0.75, 11-bit fixed-point weights) and pure-Rust contour extraction
(Suzuki-style border following, `approxPolyDP`, rect fallback). Compare layout
outputs on the fixture image at box level (label + order exact, coordinates
within a documented tolerance) and verify that resulting crops/prompts/assembly
produce equal Markdown/JSON on the mock upstream.

Consequences: layout coordinates may differ by a few pixels on
borderline regions; downstream behavior is proven separately with recorded
layout boxes.

## ADR-012: Docling export schema
Status: accepted (2026-11-26)

Context: Python delegates Docling serialization to `docling-core` 1.12.0.
Docling JSON contains generated `self_ref`s, `orig` strings and base64 picture
data.

Decision: emit the same schema version and item semantics ourselves:
`DoclingDocument` with `body`/`furniture`, `texts`, `tables`, `pictures`,
`pages`, provenance with TOPLEFT bboxes, heading levels, table cells with
spans, and referenced pictures. `self_ref`/`#/texts/N` numbering follows
docling-core’s order; picture images are written as referenced PNG artifacts.

Consequences: consumers of Docling JSON can read the output; byte equality is
not claimed (ADR-003).

## ADR-013: Image assets: pixels and dimensions, not encoder bytes
Status: accepted (2026-11-26)

Context: Pillow and `image` encode PNG/JPEG differently.

Decision: save crops via the `image` crate with the same filenames and formats;
parity checks decode both sides and compare dimensions/pixels. HTTP base64
assets are compared after decoding (dimensions and pixel content).

Consequences: image files are not byte-identical; everything referencing them
(paths, Markdown links, asset metadata) is identical.
## ADR-014: CPython-compatible JSON decode errors
Status: accepted (2026-11-26)

Context: FastAPI parses request bodies with `json.loads` and returns a
`json_invalid` validation error whose `loc` is `('body', e.pos)` and whose
`ctx.error` is `e.msg`. `serde_json` reports different messages and byte/line
positions, so passing its error through would change the HTTP contract for
malformed bodies.

Decision: a small scanner (`src/server/pyjson.rs`) reproduces CPython's
positions and messages (expecting value/property/colon/comma, extra data,
unterminated string, invalid escape/unicode escape/control character) for the
bodies serde rejects. Valid JSON that is not an object produces pydantic's
`model_attributes_type` error with a Python `repr()` of the input.

Consequences: malformed-JSON error envelopes match Python for the tested
classes and positions; pydantic type errors for individual fields with wrong
types are still approximated rather than reproduced verbatim (listed as an
accepted difference in `parity/README.md`).
