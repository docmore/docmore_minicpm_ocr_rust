# docmore-minicpm-ocr HTTP benchmark

- Run: `2026-11-26_194658`
- Base URL: `http://127.0.0.1:8174`
- Image: `D:\Projects\docmore-projects\test_files\1.jpg` (759x1024, 57889 bytes, sha256 `ab586073c7695fd3…`)
- Server: `{'status': 'ok', 'backend': 'minicpm-ocr-doc', 'upstream': 'http://127.0.0.1:18016/v1', 'layout_available': True}`
- Platform: Windows-11-10.0.26200-SP0 / Python 3.12.3
- Load profile: server `MAX_WORKERS=8`, `MAX_CONCURRENT=8`; upstream `http://127.0.0.1:18016/v1`

## Functional checks

| Check | Method | Path | Status | Expected | Result | Latency (ms) |
| --- | --- | --- | --- | --- | --- | --- |
| health | GET | `/health` | 200 | 200 | PASS | 2 |
| models_v1 | GET | `/v1/models` | 200 | 200 | PASS | 1 |
| models_alias | GET | `/models` | 200 | 200 | PASS | 2 |
| parse_get_405 | GET | `/v1/parse` | 405 | 405 | PASS | 1 |
| parse_alias_get_405 | GET | `/parse` | 405 | 405 | PASS | 1 |
| parse_post_v1 | POST | `/v1/parse` | 200 | 200 | PASS | 2925 |
| parse_post_alias | POST | `/parse` | 200 | 200 | PASS | 2496 |
| chat_post_v1 | POST | `/v1/chat/completions` | 200 | 200 | PASS | 2513 |
| chat_post_alias | POST | `/chat/completions` | 200 | 200 | PASS | 2551 |

## Load cases

Latency excludes local semaphore wait; wall time and RPS include it. p50/p95 are nearest-rank over the requests in that case.

| Case | Model | Method | Path | C | N | OK | Errors | RPS | p50 ms | p95 ms | p99 ms | max ms | avg bytes |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| parse_alias | `minicpm-ocr-doc` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.29 | 9994 | 10394 | 10394 | 10394 | 22648 |
| parse_alias | `minicpm-ocr-table` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.10 | 29706 | 29707 | 29707 | 29707 | 1422 |
| parse_alias | `minicpm-ocr-text` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.10 | 30730 | 30731 | 30731 | 30731 | 1089 |
| parse_alias | `minicpm-ocr-formula` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.08 | 36115 | 36168 | 36168 | 36168 | 1696 |
| parse_alias | `minicpm-ocr-seal` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.12 | 25552 | 25553 | 25553 | 25553 | 619 |
| parse_alias | `minicpm-ocr-chart` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.10 | 29535 | 29537 | 29537 | 29537 | 1422 |
| chat_alias | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.28 | 10448 | 10831 | 10831 | 10831 | 508 |
| chat_alias | `minicpm-ocr-table` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.10 | 29631 | 29631 | 29631 | 29631 | 574 |
| chat_alias | `minicpm-ocr-text` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.10 | 29339 | 29342 | 29342 | 29342 | 454 |
| chat_alias | `minicpm-ocr-formula` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.09 | 33900 | 33902 | 33902 | 33902 | 649 |
| chat_alias | `minicpm-ocr-seal` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.12 | 25575 | 25576 | 25576 | 25576 | 306 |
| chat_alias | `minicpm-ocr-chart` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.10 | 29611 | 29612 | 29612 | 29612 | 574 |
| health_load | `-` | GET | `/health` | 1 | 100 | 100 | 0 | 745.74 | 1 | 2 | 2 | 2 | 106 |
| health_load | `-` | GET | `/health` | 16 | 100 | 100 | 0 | 915.96 | 14 | 38 | 46 | 50 | 106 |
| health_load | `-` | GET | `/health` | 64 | 100 | 100 | 0 | 895.98 | 48 | 98 | 100 | 104 | 106 |
| models_load | `-` | GET | `/v1/models` | 1 | 100 | 100 | 0 | 683.50 | 1 | 2 | 2 | 2 | 462 |
| models_load | `-` | GET | `/v1/models` | 16 | 100 | 100 | 0 | 961.90 | 12 | 33 | 44 | 48 | 462 |
| models_load | `-` | GET | `/v1/models` | 64 | 100 | 100 | 0 | 908.48 | 49 | 97 | 105 | 108 | 462 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.42 | 2380 | 2464 | 2464 | 2464 | 22648 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.27 | 8997 | 14744 | 14744 | 14744 | 22648 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.28 | 11061 | 14207 | 14207 | 14207 | 22648 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.17 | 3858 | 11983 | 11983 | 11983 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.13 | 30922 | 30929 | 30929 | 30929 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.17 | 23395 | 23720 | 23720 | 23720 | 1422 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 1 | 4 | 4 | 0 | 0.41 | 2411 | 2453 | 2453 | 2453 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 4 | 4 | 4 | 0 | 0.29 | 8111 | 13859 | 13859 | 13859 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 8 | 4 | 4 | 0 | 0.24 | 12972 | 16578 | 16578 | 16578 | 508 |

## Summary

- Load requests: **672**, errors: **0**
- Functional checks: **9**, failures: **0**
- Per-alias cases cover all six model aliases on both OCR endpoints; table mode is additionally loaded at C=1/4/8.

## Raw files

- `summary.json` — machine-readable metadata and aggregates
- `requests.csv` — per-request latency/status/size
- `run.log` — console output
