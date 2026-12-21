# NEXUS Phase 5 Hardware Benchmark Report

- **Timestamp (UTC):** 2026-12-12T18:03:21Z
- **Host Hardware:** Balanced (16 GB RAM) (8.03 GB free / 15.7 GB total, CPU 4.5%)

| Model | Status | Speed (`tok/s`) | Elapsed (ms) | RAM Delta |
| :--- | :--- | :--- | :--- | :--- |
| `qwen2.5:0.5b` | `ok` | 50.90 | 2967.1 | +0.53 GB |
| `gemma3:1b` | `ok` | 29.40 | 4308.7 | +0.94 GB |
| `qwen2.5-coder:1.5b` | `ok` | 25.70 | 5138.2 | +1.67 GB |
| `qwen2.5:3b` | `ok` | 12.80 | 7998.9 | +3.18 GB |

- **Regression Gate:** PASS
- **Passed:** qwen2.5:0.5b, gemma3:1b, qwen2.5-coder:1.5b, qwen2.5:3b
- **Skipped:** None
