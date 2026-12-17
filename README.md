# `tbpx`

A lightweight, pure-Rust **tabular dirty data preprocessing workspace** with first-class support for CJK / Taiwanese commercial reports (CSV and `.xlsx`), combining an ultra-lightweight primitives library with a declarative streaming engine and an Agent-first stateless CLI.

---

## Workspace Crates

| Crate | Path | Purpose |
| :--- | :--- | :--- |
| **`tbpx`** | [`crates/tbpx`](crates/tbpx) | Lightweight, framework-agnostic primitives library (IR, cleaners, dirty value parsers, streaming CSV/XLSX ingest, structural operators, online EDA profilers) |
| **`tbpx-engine`** | [`crates/tbpx-engine`](crates/tbpx-engine) | Declarative JSON `Spec` compiler, constraint validator, quarantine dead-letter engine, audit reporting, and streaming UTF-8 CSV / JSONL / Parquet writers |
| **`tbpx-cli`** (`tbpx`) | [`crates/tbpx-cli`](crates/tbpx-cli) | Agent-first stateless CLI (`inspect`, `plan`, `dry-run`, `run`, `schema`) with strict JSON stdout envelopes and deterministic exit codes |

See [GOAL.md](GOAL.md), [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), and [docs/ENGINE_CLI.md](docs/ENGINE_CLI.md) for detailed design specifications.

---

## Key Capabilities

- **Streaming-First & GB-Scale Ready**: Constant-memory `RowStream` / `RowStreamExt` with buffer reuse (`read_row_into`), bounded lookahead/trailing windows, and chunked Parquet RowGroup writing.
- **Two-Pass Streaming Excel (`.xlsx`)**: Pass 1 scans `<mergeCells>` only; Pass 2 streams `<sheetData>` rows with live merged-cell expansion (`CellFlags::FROM_MERGED_CELL`) and 1900/1904 serial date conversion.
- **Exact Financial Precision**: `TypedValue::Decimal` uses `rust_decimal::Decimal` directly and exports to Parquet `Decimal128(38, scale)`.
- **CJK Commercial Reports First-Class**: UTF-8 BOM / Big5 / GBK / UTF-16 detection & transcoding, full-width/half-width normalization, invisible character stripping, ROC calendar (`113/05/01`, `民國113年5月1日`), accounting negatives `(1,234)`, and extensible currencies / CJK units (`萬`, `億`, `兆`, `K`, `仟元`).
- **Bounded-Memory Streaming EDA (`profile`)**: Welford online statistics, Chan's parallel `merge()`, reservoir quantiles, Exact-to-HyperLogLog (4 KB) cardinality, Space-Saving Top-K, dirt counters, and type inference.
- **Built-In Constraints & Quarantine**: `not_null`, `min`/`max`, `min_len`/`max_len`, pre-compiled `regex`, `allowed_values`, JSONL dead-letter quarantine, and quality gates.

---

## Quick Start

### Agent-First CLI (`tbpx-cli`)

```powershell
# 1. Inspect a dirty CSV or .xlsx file (JSON envelope on stdout)
cargo run -p tbpx-cli -- inspect path/to/report.csv

# 2. Generate an editable draft Spec JSON
cargo run -p tbpx-cli -- plan path/to/report.csv --output-format parquet --out spec.json

# 3. Validate Spec & preview errors without writing output
cargo run -p tbpx-cli -- dry-run path/to/report.csv --spec spec.json

# 4. Execute in constant-memory streaming mode -> Parquet + Quarantine + Report
cargo run -p tbpx-cli -- run path/to/report.csv --spec spec.json --out clean.parquet --quarantine bad.jsonl --report report.json

# 5. Print the Spec JSON Schema for AI agent self-discovery
cargo run -p tbpx-cli -- schema
```

### Library Example (`tbpx`)

```powershell
cargo run -p tbpx --example tbpx_demo --all-features -- --demo
```

---

## `tbpx` Library Feature Flags

| Feature | Default | Description |
| :--- | :---: | :--- |
| `encoding` | Yes | `encoding_rs` + `chardetng` encoding detection and streaming transcoding |
| `csv` | Yes | Zero-dependency, fault-tolerant byte-level streaming CSV reader |
| `xlsx` | No | `zip` (`deflate` only) + `quick-xml` two-pass streaming `.xlsx` reader |
| `serde` | No | `Serialize`/`Deserialize` for IR, `TableProfile`, and configs (ISO strings for dates) |
| `chrono` | No | Bidirectional `SimpleDate`/`SimpleDateTime` ↔ `chrono::NaiveDate`/`NaiveDateTime` |

---

## Testing & Documentation

```powershell
# Run all workspace unit, integration, PBT (proptest), CLI E2E, and doc tests
cargo test --workspace --all-features
cargo test -p tbpx --no-default-features

# Lint and build rustdoc
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo doc --workspace --all-features --no-deps --open
```
