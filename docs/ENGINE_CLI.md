# `tbpx-engine` & `tbpx-cli` — Agent-First Preprocessing Engine & CLI Specification

This document describes the declarative preprocessing engine (`tbpx-engine`) and stateless Agent-first CLI (`tbpx-cli`, binary name `tbpx`) built on top of [`tbpx`](ARCHITECTURE.md).

---

## 1. Agent-First Design Contract

`tbpx` CLI is explicitly designed for autonomous AI agents and automated pipelines:

- **Strict JSON Envelope on `stdout`**: Every subcommand prints a machine-readable JSON envelope (add `--compact` for single-line output):
  - Success:
    ```json
    { "ok": true, "command": "inspect", "data": { ... } }
    ```
  - Error:
    ```json
    {
      "ok": false,
      "command": "run",
      "error": {
        "code": "QUALITY_GATE_FAILED",
        "message": "...",
        "hint": "...",
        "exit_code": 3
      }
    }
    ```
- **Context-Window Safe**: Large datasets are never dumped to `stdout`. Inspection returns bounded previews, top-5 header candidates, and streaming EDA summaries; execution reports cap `sample_errors` at 5 per column and write full cleaned/quarantined outputs to disk.
- **Deterministic Exit Codes**:
  - `0` — Success
  - `1` — Invalid CLI arguments or Spec validation error (`INVALID_SPEC`)
  - `2` — I/O or input format error (`IO_ERROR`, `TBPX_ERROR`)
  - `3` — Quality gate threshold exceeded or `abort` error policy triggered (`QUALITY_GATE_FAILED`)
- **Self-Describing Schema**: `tbpx schema` emits the full JSON Schema of `Spec`, allowing agents to inspect valid fields without guessing.

---

## 2. Recommended Agent Workflow

```text
1. tbpx schema                                   # (Optional) Discover Spec JSON Schema
2. tbpx inspect report.csv --sample 5            # Read-only encoding, header, and EDA probe
3. tbpx plan report.csv --output-format parquet --out spec.json
                                                 # Auto-generate an editable draft Spec
4. (Agent edits spec.json: add constraints, custom units, ffill, quality_gate)
5. tbpx dry-run report.csv --spec spec.json      # Validate & preview errors without writing output
6. tbpx run report.csv --spec spec.json --out clean.parquet --quarantine bad.jsonl --report report.json
                                                 # Constant-memory streaming execution
```

---

## 3. Subcommand Reference

| Subcommand | Purpose | Key Flags |
| :--- | :--- | :--- |
| `tbpx inspect <FILE>` | Read-only probe (format, delimiter, sheets, header candidates, EDA `TableProfile`, sample rows) | `--sheet <NAME>`, `--sample <N>`, `--fast` |
| `tbpx plan <FILE>` | Synthesize an editable draft `Spec` JSON from `inspect` | `--sheet <NAME>`, `--output-format csv\|jsonl\|parquet`, `--out <SPEC>`, `--fast` |
| `tbpx dry-run <FILE>` | Compile `Spec` and simulate execution without writing output files | `--spec <SPEC>`, `--limit <N>` |
| `tbpx run <FILE>` | Stream clean output (CSV / JSONL / Parquet), optional JSONL quarantine, and audit report | `--spec <SPEC>`, `--out <PATH>`, `--format csv\|jsonl\|parquet`, `--quarantine <PATH>`, `--report <PATH>` |
| `tbpx schema` | Emit the JSON Schema for `Spec` (`schema_version: "1"`) | `--compact` |

---

## 4. Declarative `Spec` Capabilities

- **`input`**: `format` (`auto` | `csv` | `xlsx`), `sheet`, `delimiter`, `expand_merged_cells`, `format_serial_dates`.
- **`structure`**: `header_row`, `header_row_count`, `multi_header_sep`, `skip_empty_rows`, `skip_summary_rows`, `extra_summary_keywords`, `align_width`, `ffill_columns`.
- **`columns[]`**: `name`, `target_type` (`null`, `bool`, `int`, `float`, `decimal`, `date`, `datetime`, `text`), `decimal_scale` (for Parquet `Decimal128(38, scale)`), `constraints`, and optional per-column `on_error` override.
- **`constraints`**:
  - `not_null` — reject null cells
  - `min` / `max` — inclusive numeric/decimal bounds
  - `min_len` / `max_len` — Unicode scalar character length bounds
  - `regex` — pre-compiled regular expression (invalid syntax fails fast with exit code `1`)
  - `allowed_values` — domain whitelist
- **`parse`**: `extra_null_tokens`, `extra_currency_prefixes`, `extra_currency_suffixes`, `extra_units` (e.g. `[["K", 1000], ["仟元", 1000]]`), `extra_true_tokens`, `extra_false_tokens`, `allow_roc_dates`.
- **`on_error`**: `nullify` | `keep_raw` | `quarantine_row` (default) | `abort`.
- **`quality_gate`**: `max_error_rate` (`0.0..=1.0`) and `max_quarantined_rows`.

---

## 5. Streaming Output Formats & Parquet Type Mapping

| `SpecValueType` | UTF-8 CSV | JSONL | Parquet / Arrow (`Snappy`) |
| :--- | :--- | :--- | :--- |
| `bool` | `true` / `false` | JSON boolean | `Boolean` |
| `int` | integer text | JSON integer | `Int64` |
| `float` | float text | JSON number | `Float64` |
| `decimal` | exact decimal text | JSON string (lossless) | `Decimal128(38, scale)` |
| `date` | `YYYY-MM-DD` | ISO JSON string | `Date32` (days since 1970-01-01) |
| `datetime` | `YYYY-MM-DDTHH:MM:SS` | ISO JSON string | `Timestamp(Microsecond, None)` |
| `text` / `null` | RFC-4180 quoted text | JSON string / `null` | `Utf8` |

Parquet output flushes Arrow `RecordBatch`es every `output.batch_size` rows (default `16384`), keeping memory usage constant at $O(\text{batch\_size})$ for GB-scale files.
