# Port map — docmore_minicpm_ocr (Python) → docmore_minicpm_ocr_rust

Goal: a standalone Rust application that reproduces `docmore.minicpm_ocr` 0.3.0:
library, `docmore-minicpm-ocr` CLI, and the OpenAI-compatible / unified-parse HTTP
server. The Python package stays as the reference and as the parity oracle.

## Reference

- Original: `../docmore_minicpm_ocr` (Python 3.12, package `docmore.minicpm_ocr`, version 0.3.0).
- Plan/decisions: `DECISIONS.md`.
- Domain terms: `GLOSSARY.md`.
- Parity harness: `parity/` (fixtures recorded from Python, comparison scripts).
- Benchmarks: `benchmarks/` (same harness/route coverage as the Python project).

This repository is the target app itself; the rust-anything whole-app documents
(`MAP.md`, `DECISIONS.md`, `GLOSSARY.md`, `parity/`) live at its root rather than
under `rust/`, because the deliverable is a separate repository, not a conversion
inside the Python tree.

## Units and state

| # | Unit | Rust module | State |
| - | ---- | ----------- | ----- |
| 1 | Settings + env precedence | `src/settings.rs`, `src/server/config.rs` | ported — covered by CLI/HTTP parity |
| 2 | Mode aliases / prompt routing | `src/mode.rs`, `src/prompts.rs` | ported — six aliases byte-equal |
| 3 | OTSL → HTML + post-processing | `src/table.rs`, `src/postprocess.rs` | ported — unit tests + docling parity |
| 4 | Layout geometry filtering | `src/geometry.rs` | ported — layout parity |
| 5 | ONNX layout + mask polygons + order | `src/layout.rs` | ported — ≤2 px box delta, same labels/order |
| 6 | Image / PDF loading | `src/input.rs`, `src/pdf.rs` | ported — image exact, PDF semantic |
| 7 | VLM client + repetition retry | `src/model/client.rs`, `src/model/util.rs` | ported — mock + real upstream |
| 8 | Two-stage pipeline / assembly | `src/model/mod.rs` | ported — exact with mock, layout tolerance |
| 9 | convert() + output files | `src/api.rs`, `src/jsonfmt.rs` | ported — files byte-identical |
| 10 | DoclingDocument export | `src/docling.rs` | ported — byte-identical on mock corpus |
| 11 | CLI | `src/cli.rs`, `src/bin/*` | ported — stdout/exit/files equal |
| 12 | HTTP server (routes/parse/images) | `src/server/*` | ported — 68 HTTP checks green |
| 13 | Parity harness + fixtures | `parity/` | done — 186 checks, 0 failures |
| 14 | Benchmark comparison | `benchmarks/` | done — 27 cases + CPU/RSS/host/GPU samples, `benchmarks/results/2026-11-26_194655/comparison.md` |

## Waves

1. Pure functions: 2, 3, 4, 1 (no IO).
2. Engine: 7, 8, 6 (PDF later), 5 (ONNX).
3. App edges: 9, 10, 11, 12.
4. Proof: 13, 14 (Python vs Rust E2E, layout tolerance, real-upstream load).

## Gate for every unit

- `cargo fmt --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`
- Parity fixtures (where the unit has observable output) match the Python recording.
- No `unwrap`/`expect`/`panic!` on paths where Python raises; errors are returned.

## Accepted differences (user-approved)

- PDF rasterization: pure-Rust `hayro` output is semantically equivalent, not
  pixel-identical to PyMuPDF.
- Docling export: same document semantics (pages, items, labels, bboxes, tables,
  pictures), not byte-identical to docling-core serialization.
- PNG/JPEG encoder bytes differ between Pillow and the Rust `image` crate; decoded
  pixels/dimensions are the parity check for image assets.
- Layout detection is compared with box-level tolerance (documented in
  `parity/README.md`); all downstream text/JSON parity uses the recorded layout
  boxes for deterministic comparison when exact ONNX preprocessing cannot match
  OpenCV bit-for-bit.
- Malformed-JSON errors reproduce CPython's positions/messages and FastAPI's
  `json_invalid`/`model_attributes_type` envelopes; pydantic type errors for
  individual fields with the wrong JSON type are approximated, not byte-equal
  (pydantic's lax boolean coercion is implemented).

## Out of scope

- `docmore_utility` (PDF/Magika) as a Python dependency: replaced by `hayro` and
  magic-byte sniffing.
- FastAPI/uvicorn process model: replaced by axum/tokio; HTTP contract is preserved.
- Python package installation/packaging; this is a Cargo crate.