# docmore-minicpm-ocr HTTP benchmark

- Run: `2026-11-26_165549`
- Base URL: `http://127.0.0.1:7259`
- Image: `D:\Projects\docmore-projects\test_files\1.jpg` (759x1024, 57889 bytes, sha256 `ab586073c7695fd3…`)
- Server: `{'status': 'ok', 'backend': 'minicpm-ocr-doc', 'upstream': 'http://127.0.0.1:18016/v1', 'layout_available': True}`
- Platform: Windows-11-10.0.26200-SP0 / Python 3.12.3
- Load profile: server `MAX_WORKERS=8`, `MAX_CONCURRENT=8`; upstream `http://127.0.0.1:18016/v1`

## Functional checks

| Check | Method | Path | Status | Expected | Result | Latency (ms) |
| --- | --- | --- | --- | --- | --- | --- |
| health | GET | `/health` | 200 | 200 | PASS | 2 |
| models_v1 | GET | `/v1/models` | 200 | 200 | PASS | 2 |
| models_alias | GET | `/models` | 200 | 200 | PASS | 1 |
| parse_get_405 | GET | `/v1/parse` | 405 | 405 | PASS | 2 |
| parse_alias_get_405 | GET | `/parse` | 405 | 405 | PASS | 2 |
| parse_post_v1 | POST | `/v1/parse` | 200 | 200 | PASS | 2954 |
| parse_post_alias | POST | `/parse` | 200 | 200 | PASS | 2947 |
| chat_post_v1 | POST | `/v1/chat/completions` | 200 | 200 | PASS | 2839 |
| chat_post_alias | POST | `/chat/completions` | 200 | 200 | PASS | 2911 |

## Load cases

Latency excludes local semaphore wait; wall time and RPS include it. p50/p95 are nearest-rank over the requests in that case.

| Case | Model | Method | Path | C | N | OK | Errors | RPS | p50 ms | p95 ms | p99 ms | max ms | avg bytes |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| parse_alias | `minicpm-ocr-doc` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.32 | 8148 | 9433 | 9433 | 9433 | 22648 |
| parse_alias | `minicpm-ocr-table` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.12 | 25979 | 25981 | 25981 | 25981 | 1422 |
| parse_alias | `minicpm-ocr-text` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.09 | 33922 | 33923 | 33923 | 33923 | 1089 |
| parse_alias | `minicpm-ocr-formula` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.09 | 34655 | 34658 | 34658 | 34658 | 1696 |
| parse_alias | `minicpm-ocr-seal` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.11 | 26369 | 26369 | 26369 | 26369 | 619 |
| parse_alias | `minicpm-ocr-chart` | POST | `/v1/parse` | 3 | 3 | 3 | 0 | 0.10 | 29924 | 29926 | 29926 | 29926 | 1422 |
| chat_alias | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.21 | 14071 | 14565 | 14565 | 14565 | 508 |
| chat_alias | `minicpm-ocr-table` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.10 | 30479 | 30480 | 30480 | 30480 | 574 |
| chat_alias | `minicpm-ocr-text` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.10 | 30688 | 30689 | 30689 | 30689 | 454 |
| chat_alias | `minicpm-ocr-formula` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.08 | 36431 | 36434 | 36434 | 36434 | 649 |
| chat_alias | `minicpm-ocr-seal` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.11 | 26955 | 26957 | 26957 | 26957 | 306 |
| chat_alias | `minicpm-ocr-chart` | POST | `/v1/chat/completions` | 3 | 3 | 3 | 0 | 0.10 | 30963 | 30966 | 30966 | 30966 | 574 |
| health_load | `-` | GET | `/health` | 1 | 100 | 100 | 0 | 720.40 | 1 | 2 | 2 | 2 | 106 |
| health_load | `-` | GET | `/health` | 16 | 100 | 100 | 0 | 822.06 | 16 | 38 | 51 | 55 | 106 |
| health_load | `-` | GET | `/health` | 64 | 100 | 100 | 0 | 796.08 | 58 | 107 | 115 | 119 | 106 |
| models_load | `-` | GET | `/v1/models` | 1 | 100 | 100 | 0 | 671.43 | 1 | 2 | 2 | 2 | 462 |
| models_load | `-` | GET | `/v1/models` | 16 | 100 | 100 | 0 | 890.46 | 11 | 40 | 55 | 72 | 462 |
| models_load | `-` | GET | `/v1/models` | 64 | 100 | 100 | 0 | 832.53 | 50 | 102 | 105 | 106 | 462 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.39 | 2497 | 2651 | 2651 | 2651 | 22648 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.29 | 9873 | 14002 | 14002 | 14002 | 22648 |
| parse_load_doc | `minicpm-ocr-doc` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.28 | 10324 | 14351 | 14351 | 14351 | 22648 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 1 | 4 | 4 | 0 | 0.14 | 4879 | 13626 | 13626 | 13626 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 4 | 4 | 4 | 0 | 0.11 | 37949 | 37952 | 37952 | 37952 | 1422 |
| parse_load_table | `minicpm-ocr-table` | POST | `/v1/parse` | 8 | 4 | 4 | 0 | 0.14 | 27209 | 27576 | 27576 | 27576 | 1422 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 1 | 4 | 4 | 0 | 0.33 | 3064 | 3147 | 3147 | 3147 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 4 | 4 | 4 | 0 | 0.25 | 13227 | 15946 | 15946 | 15946 | 508 |
| chat_load_doc | `minicpm-ocr-doc` | POST | `/v1/chat/completions` | 8 | 4 | 4 | 0 | 0.18 | 20131 | 21743 | 21743 | 21743 | 508 |

## Summary

- Load requests: **672**, errors: **0**
- Functional checks: **9**, failures: **0**
- Per-alias cases cover all six model aliases on both OCR endpoints; table mode is additionally loaded at C=1/4/8.

## Raw files

- `summary.json` — machine-readable metadata and aggregates
- `requests.csv` — per-request latency/status/size
- `run.log` — console output
