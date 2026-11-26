# docmore-minicpm-ocr HTTP benchmark

- Run: `2026-11-26_170439`
- Base URL: `http://127.0.0.1:7260`
- Image: `D:\Projects\docmore-projects\test_files\1.jpg` (759x1024, 57889 bytes, sha256 `ab586073c7695fd3…`)
- Server: `{'status': 'ok', 'backend': 'minicpm-ocr-doc', 'upstream': 'http://127.0.0.1:18016/v1', 'layout_available': True}`
- Platform: Windows-11-10.0.26200-SP0 / Python 3.12.3
- Load profile: server `MAX_WORKERS=8`, `MAX_CONCURRENT=8`; upstream `http://127.0.0.1:18016/v1`

## Functional checks

| Check | Method | Path | Status | Expected | Result | Latency (ms) |
| --- | --- | --- | --- | --- | --- | --- |
| health | GET | `/health` | 200 | 200 | PASS | 1 |
| models_v1 | GET | `/v1/models` | 200 | 200 | PASS | 1 |
| models_alias | GET | `/models` | 200 | 200 | PASS | 1 |
| parse_get_405 | GET | `/v1/parse` | 405 | 405 | PASS | 1 |
| parse_alias_get_405 | GET | `/parse` | 405 | 405 | PASS | 1 |
| parse_post_v1 | POST | `/v1/parse` | 200 | 200 | PASS | 2810 |
| parse_post_alias | POST | `/parse` | 200 | 200 | PASS | 2799 |
| chat_post_v1 | POST | `/v1/chat/completions` | 200 | 200 | PASS | 2884 |
| chat_post_alias | POST | `/chat/completions` | 200 | 200 | PASS | 2723 |

## Load cases

Latency excludes local semaphore wait; wall time and RPS include it. p50/p95 are nearest-rank over the requests in that case.

| Case | Model | Method | Path | C | N | OK | Errors | RPS | p50 ms | p95 ms | p99 ms | max ms | avg bytes |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| parse_alias | `minicpm-ocr-doc` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.28 | 10060 | 10805 | 10805 | 10805 | 25736 |
| parse_alias | `minicpm-ocr-table` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.09 | 34526 | 34526 | 34526 | 34526 | 1422 |
| parse_alias | `minicpm-ocr-text` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.09 | 34774 | 34774 | 34774 | 34774 | 1086 |
| parse_alias | `minicpm-ocr-formula` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.08 | 39544 | 39544 | 39544 | 39544 | 1696 |
| parse_alias | `minicpm-ocr-seal` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.10 | 29796 | 29797 | 29797 | 29797 | 619 |
| parse_alias | `minicpm-ocr-chart` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.08 | 35718 | 35722 | 35722 | 35722 | 1422 |
| chat_alias | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.20 | 13564 | 14930 | 14930 | 14930 | 508 |
| chat_alias | `minicpm-ocr-table` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.07 | 45682 | 45683 | 45683 | 45683 | 574 |
| chat_alias | `minicpm-ocr-text` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.07 | 44418 | 44420 | 44420 | 44420 | 453 |
| chat_alias | `minicpm-ocr-formula` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.06 | 48140 | 48144 | 48144 | 48144 | 649 |
| chat_alias | `minicpm-ocr-seal` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.07 | 40178 | 40178 | 40178 | 40178 | 306 |
| chat_alias | `minicpm-ocr-chart` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.07 | 42851 | 42851 | 42851 | 42851 | 574 |
| health_load | `-` | GET | `/health` | 1 | 100 | 100 | 0 | 1105.59 | 1 | 1 | 2 | 2 | 106 |
| health_load | `-` | GET | `/health` | 16 | 100 | 100 | 0 | 793.43 | 15 | 43 | 48 | 70 | 106 |
| health_load | `-` | GET | `/health` | 64 | 100 | 100 | 0 | 821.83 | 52 | 106 | 112 | 114 | 106 |
| models_load | `-` | GET | `/v1/models` | 1 | 100 | 100 | 0 | 1006.89 | 1 | 1 | 1 | 2 | 462 |
| models_load | `-` | GET | `/v1/models` | 16 | 100 | 100 | 0 | 829.92 | 12 | 45 | 57 | 91 | 462 |
| models_load | `-` | GET | `/v1/models` | 64 | 100 | 100 | 0 | 791.97 | 59 | 109 | 117 | 117 | 462 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.28 | 3497 | 3836 | 3836 | 3836 | 25736 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.18 | 16642 | 22012 | 22012 | 22012 | 25736 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.22 | 13345 | 18325 | 18325 | 18325 | 25736 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.13 | 4876 | 16166 | 16166 | 16166 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.09 | 46998 | 47000 | 47000 | 47000 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.13 | 30597 | 31021 | 31021 | 31021 | 1422 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 1 | 4 | 4 | 0 | 0.37 | 2658 | 2783 | 2783 | 2783 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 4 | 4 | 4 | 0 | 0.25 | 13759 | 16034 | 16034 | 16034 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 8 | 4 | 4 | 0 | 0.29 | 11366 | 14025 | 14025 | 14025 | 508 |

## Summary

- Load requests: **672**, errors: **0**
- Functional checks: **9**, failures: **0**
- Per-alias cases cover all six model aliases on both OCR endpoints; table mode is additionally loaded at C=1/4/8.

## Raw files

- `summary.json` — machine-readable metadata and aggregates
- `requests.csv` — per-request latency/status/size
- `run.log` — console output
