# Python vs Rust benchmark comparison

Generated: 2026-11-26 17:15:38

| case | model | endpoint | concurrency | python rps | rust rps | speedup | python p95 ms | rust p95 ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| parse_alias | minicpm-ocr-doc | /v1/parse | 3 | 0.32 | 0.28 | 0.87x | 9432.9 | 10804.9 |
| parse_alias | minicpm-ocr-table | /v1/parse | 3 | 0.12 | 0.09 | 0.75x | 25980.5 | 34526.4 |
| parse_alias | minicpm-ocr-text | /v1/parse | 3 | 0.09 | 0.09 | 0.98x | 33922.6 | 34774.1 |
| parse_alias | minicpm-ocr-formula | /v1/parse | 3 | 0.09 | 0.08 | 0.88x | 34657.7 | 39543.7 |
| parse_alias | minicpm-ocr-seal | /v1/parse | 3 | 0.11 | 0.10 | 0.88x | 26369.4 | 29796.6 |
| parse_alias | minicpm-ocr-chart | /v1/parse | 3 | 0.10 | 0.08 | 0.84x | 29925.7 | 35721.6 |
| chat_alias | minicpm-ocr-doc | /v1/chat/completions | 3 | 0.21 | 0.20 | 0.98x | 14564.6 | 14930.3 |
| chat_alias | minicpm-ocr-table | /v1/chat/completions | 3 | 0.10 | 0.07 | 0.67x | 30480.1 | 45683.4 |
| chat_alias | minicpm-ocr-text | /v1/chat/completions | 3 | 0.10 | 0.07 | 0.69x | 30689.1 | 44420.4 |
| chat_alias | minicpm-ocr-formula | /v1/chat/completions | 3 | 0.08 | 0.06 | 0.76x | 36433.5 | 48144.3 |
| chat_alias | minicpm-ocr-seal | /v1/chat/completions | 3 | 0.11 | 0.07 | 0.67x | 26957.0 | 40178.1 |
| chat_alias | minicpm-ocr-chart | /v1/chat/completions | 3 | 0.10 | 0.07 | 0.72x | 30966.1 | 42850.6 |
| health_load | - | /health | 1 | 720.40 | 1105.59 | 1.53x | 1.6 | 1.2 |
| health_load | - | /health | 16 | 822.06 | 793.43 | 0.97x | 38.3 | 43.2 |
| health_load | - | /health | 64 | 796.08 | 821.83 | 1.03x | 107.5 | 106.5 |
| models_load | - | /v1/models | 1 | 671.43 | 1006.89 | 1.50x | 1.9 | 1.3 |
| models_load | - | /v1/models | 16 | 890.46 | 829.92 | 0.93x | 40.1 | 45.0 |
| models_load | - | /v1/models | 64 | 832.53 | 791.97 | 0.95x | 101.9 | 108.8 |
| parse_load_doc | minicpm-ocr-doc | /v1/parse | 1 | 0.39 | 0.28 | 0.71x | 2651.0 | 3835.5 |
| parse_load_doc | minicpm-ocr-doc | /v1/parse | 4 | 0.29 | 0.18 | 0.64x | 14001.8 | 22011.6 |
| parse_load_doc | minicpm-ocr-doc | /v1/parse | 8 | 0.28 | 0.22 | 0.78x | 14350.6 | 18324.8 |
| parse_load_table | minicpm-ocr-table | /v1/parse | 1 | 0.14 | 0.13 | 0.89x | 13625.7 | 16166.0 |
| parse_load_table | minicpm-ocr-table | /v1/parse | 4 | 0.11 | 0.09 | 0.81x | 37951.7 | 47000.1 |
| parse_load_table | minicpm-ocr-table | /v1/parse | 8 | 0.14 | 0.13 | 0.89x | 27576.4 | 31021.5 |
| chat_load_doc | minicpm-ocr-doc | /v1/chat/completions | 1 | 0.33 | 0.37 | 1.14x | 3147.0 | 2782.8 |
| chat_load_doc | minicpm-ocr-doc | /v1/chat/completions | 4 | 0.25 | 0.25 | 0.99x | 15946.2 | 16033.9 |
| chat_load_doc | minicpm-ocr-doc | /v1/chat/completions | 8 | 0.18 | 0.29 | 1.55x | 21742.7 | 14025.4 |

## Functional checks

- Python: 9 checks, 0 failures
- Rust: 9 checks, 0 failures

## Errors

- Python: 0 load errors
- Rust: 0 load errors
