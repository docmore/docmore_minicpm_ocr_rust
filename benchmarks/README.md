# Benchmarks — Python vs Rust

The comparison reuses the Python project's load harness
(`../docmore_minicpm_ocr/benchmarks/benchmark_minicpm.py`) so both servers see
exactly the same 27 cases and 672 load requests:

- alias smoke/load: `/v1/parse` and `/v1/chat/completions` for all six aliases,
- `GET /health` and `GET /v1/models` at concurrency 1/16/64,
- heavy `/v1/parse` (doc and table) and chat (doc) load at concurrency 1/4/8,
- nine functional checks per server.

Run it with the Python virtualenv (needs the real upstream at
`OPENAI_API_BASE`, default `http://127.0.0.1:18016/v1`):

```sh
D:/Projects/docmore-projects/docmore_minicpm_ocr/.venv/Scripts/python.exe \
    parity/run_parity.py --sections "" --bench
```

Each run writes `results/<timestamp>/{python,rust}/` with `summary.json`,
`summary.md`, `requests.csv`, `resources.json`, `resources.csv` and `run.log`,
plus `comparison.md` that joins the two summaries case by case (throughput,
p95 latency, speedup, functional checks, and server/host/upstream/GPU resource
usage sampled at 1 s). Results depend on the upstream model/GPU; the servers
themselves are contract-compatible (see the crate README's “Behavioral parity”
section).