# docmore-minicpm-ocr HTTP benchmark

- Run: `2026-11-26_195514`
- Base URL: `http://127.0.0.1:8175`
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
| parse_post_v1 | POST | `/v1/parse` | 200 | 200 | PASS | 2960 |
| parse_post_alias | POST | `/parse` | 200 | 200 | PASS | 3103 |
| chat_post_v1 | POST | `/v1/chat/completions` | 200 | 200 | PASS | 2782 |
| chat_post_alias | POST | `/chat/completions` | 200 | 200 | PASS | 2744 |

## Load cases

Latency excludes local semaphore wait; wall time and RPS include it. p50/p95 are nearest-rank over the requests in that case.

| Case | Model | Method | Path | C | N | OK | Errors | RPS | p50 ms | p95 ms | p99 ms | max ms | avg bytes |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| parse_alias | `minicpm-ocr-doc` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.27 | 9817 | 11222 | 11222 | 11222 | 25736 |
| parse_alias | `minicpm-ocr-table` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.13 | 23956 | 23960 | 23960 | 23960 | 1422 |
| parse_alias | `minicpm-ocr-text` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.11 | 28360 | 28360 | 28360 | 28360 | 1086 |
| parse_alias | `minicpm-ocr-formula` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.08 | 37415 | 37415 | 37415 | 37415 | 1696 |
| parse_alias | `minicpm-ocr-seal` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.10 | 30681 | 30683 | 30683 | 30683 | 619 |
| parse_alias | `minicpm-ocr-chart` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.09 | 34586 | 34589 | 34589 | 34589 | 1422 |
| chat_alias | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.26 | 10238 | 11577 | 11577 | 11577 | 508 |
| chat_alias | `minicpm-ocr-table` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.08 | 37525 | 37528 | 37528 | 37528 | 574 |
| chat_alias | `minicpm-ocr-text` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.09 | 32251 | 32251 | 32251 | 32251 | 453 |
| chat_alias | `minicpm-ocr-formula` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.08 | 35528 | 35529 | 35529 | 35529 | 649 |
| chat_alias | `minicpm-ocr-seal` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.11 | 26770 | 26772 | 26772 | 26772 | 306 |
| chat_alias | `minicpm-ocr-chart` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.10 | 30513 | 30513 | 30513 | 30513 | 574 |
| health_load | `-` | GET | `/health` | 1 | 100 | 100 | 0 | 1173.93 | 1 | 1 | 2 | 2 | 106 |
| health_load | `-` | GET | `/health` | 16 | 100 | 100 | 0 | 1009.73 | 12 | 32 | 42 | 55 | 106 |
| health_load | `-` | GET | `/health` | 64 | 100 | 100 | 0 | 984.72 | 48 | 90 | 97 | 100 | 106 |
| models_load | `-` | GET | `/v1/models` | 1 | 100 | 100 | 0 | 1242.48 | 1 | 1 | 1 | 2 | 462 |
| models_load | `-` | GET | `/v1/models` | 16 | 100 | 100 | 0 | 1043.39 | 10 | 35 | 44 | 74 | 462 |
| models_load | `-` | GET | `/v1/models` | 64 | 100 | 100 | 0 | 981.80 | 47 | 87 | 93 | 98 | 462 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.40 | 2492 | 2576 | 2576 | 2576 | 25736 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.30 | 10533 | 13356 | 13356 | 13356 | 25736 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.32 | 9822 | 12421 | 12421 | 12421 | 25736 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.14 | 4232 | 14880 | 14880 | 14880 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.12 | 32276 | 32277 | 32277 | 32277 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.16 | 25177 | 25519 | 25519 | 25519 | 1422 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 1 | 4 | 4 | 0 | 0.41 | 2376 | 2519 | 2519 | 2519 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 4 | 4 | 4 | 0 | 0.28 | 8865 | 14091 | 14091 | 14091 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 8 | 4 | 4 | 0 | 0.35 | 8873 | 11285 | 11285 | 11285 | 508 |

## Summary

- Load requests: **672**, errors: **0**
- Functional checks: **9**, failures: **0**
- Per-alias cases cover all six model aliases on both OCR endpoints; table mode is additionally loaded at C=1/4/8.

## Raw files

- `summary.json` — machine-readable metadata and aggregates
- `requests.csv` — per-request latency/status/size
- `run.log` — console output
