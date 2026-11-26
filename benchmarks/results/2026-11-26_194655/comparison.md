# Python vs Rust benchmark comparison

Generated: 2026-11-26 20:03:47

| case | model | endpoint | concurrency | python rps | rust rps | speedup | python p95 ms | rust p95 ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| parse_alias | minicpm-ocr-doc | /v1/parse | 3 | 0.29 | 0.27 | 0.93x | 10394.5 | 11221.8 |
| parse_alias | minicpm-ocr-table | /v1/parse | 3 | 0.10 | 0.13 | 1.24x | 29706.6 | 23959.6 |
| parse_alias | minicpm-ocr-text | /v1/parse | 3 | 0.10 | 0.11 | 1.08x | 30730.7 | 28360.5 |
| parse_alias | minicpm-ocr-formula | /v1/parse | 3 | 0.08 | 0.08 | 0.97x | 36168.4 | 37415.1 |
| parse_alias | minicpm-ocr-seal | /v1/parse | 3 | 0.12 | 0.10 | 0.83x | 25553.5 | 30682.8 |
| parse_alias | minicpm-ocr-chart | /v1/parse | 3 | 0.10 | 0.09 | 0.85x | 29536.8 | 34588.6 |
| chat_alias | minicpm-ocr-doc | /v1/chat/completions | 3 | 0.28 | 0.26 | 0.94x | 10831.0 | 11577.3 |
| chat_alias | minicpm-ocr-table | /v1/chat/completions | 3 | 0.10 | 0.08 | 0.79x | 29630.7 | 37528.3 |
| chat_alias | minicpm-ocr-text | /v1/chat/completions | 3 | 0.10 | 0.09 | 0.91x | 29342.1 | 32251.4 |
| chat_alias | minicpm-ocr-formula | /v1/chat/completions | 3 | 0.09 | 0.08 | 0.95x | 33901.7 | 35528.6 |
| chat_alias | minicpm-ocr-seal | /v1/chat/completions | 3 | 0.12 | 0.11 | 0.96x | 25576.1 | 26771.8 |
| chat_alias | minicpm-ocr-chart | /v1/chat/completions | 3 | 0.10 | 0.10 | 0.97x | 29611.8 | 30512.8 |
| health_load | - | /health | 1 | 745.74 | 1173.93 | 1.57x | 1.7 | 1.1 |
| health_load | - | /health | 16 | 915.96 | 1009.73 | 1.10x | 38.3 | 31.5 |
| health_load | - | /health | 64 | 895.98 | 984.72 | 1.10x | 98.0 | 89.5 |
| models_load | - | /v1/models | 1 | 683.50 | 1242.48 | 1.82x | 1.8 | 1.1 |
| models_load | - | /v1/models | 16 | 961.90 | 1043.39 | 1.08x | 32.6 | 35.4 |
| models_load | - | /v1/models | 64 | 908.48 | 981.80 | 1.08x | 97.2 | 86.9 |
| parse_load_doc | minicpm-ocr-doc | /v1/parse | 1 | 0.42 | 0.40 | 0.95x | 2463.8 | 2575.6 |
| parse_load_doc | minicpm-ocr-doc | /v1/parse | 4 | 0.27 | 0.30 | 1.10x | 14743.9 | 13356.4 |
| parse_load_doc | minicpm-ocr-doc | /v1/parse | 8 | 0.28 | 0.32 | 1.14x | 14206.8 | 12420.8 |
| parse_load_table | minicpm-ocr-table | /v1/parse | 1 | 0.17 | 0.14 | 0.85x | 11983.4 | 14880.4 |
| parse_load_table | minicpm-ocr-table | /v1/parse | 4 | 0.13 | 0.12 | 0.96x | 30928.7 | 32277.0 |
| parse_load_table | minicpm-ocr-table | /v1/parse | 8 | 0.17 | 0.16 | 0.93x | 23720.5 | 25519.1 |
| chat_load_doc | minicpm-ocr-doc | /v1/chat/completions | 1 | 0.41 | 0.41 | 1.00x | 2452.8 | 2519.2 |
| chat_load_doc | minicpm-ocr-doc | /v1/chat/completions | 4 | 0.29 | 0.28 | 0.98x | 13859.1 | 14090.6 |
| chat_load_doc | minicpm-ocr-doc | /v1/chat/completions | 8 | 0.24 | 0.35 | 1.47x | 16578.4 | 11285.2 |

## Functional checks

- Python: 9 checks, 0 failures
- Rust: 9 checks, 0 failures

## Errors

- Python: 0 load errors
- Rust: 0 load errors

## Resource usage

Server process tree sampled at 1 s; host and upstream server included; GPU sampled every 5 s.

| metric | python | rust |
| --- | --- | --- |
| duration | 497.32 | 512.77 |
| mean CPU (cores) | 0.67 | 0.73 |
| peak CPU (cores) | 20.57 | 15.67 |
| CPU time (s) | 359.53 | 384.30 |
| mean RSS (MB) | 2363.17 | 1022.72 |
| peak RSS (MB) | 2751.64 | 1050.99 |
| peak VMS (MB) | 4751.26 | 1270.58 |
| peak threads | 118 | 76 |
| peak handles | 901 | 238 |
| host mean CPU (%) | 58.96 | 64.13 |
| host peak used memory (MB) | 29242.02 | 29000.96 |
| upstream mean CPU (cores) | 15.10 | 15.14 |
| upstream peak RSS (MB) | 2290.40 | 2559.62 |
| GPU mean util (%) | 0.00 | 0.00 |
| GPU peak util (%) | 0.00 | 0.00 |
| GPU peak memory (MB) | 114.00 | 21.00 |
| GPU total memory (MB) | 8151.00 | 8151.00 |
