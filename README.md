# `tbpx`

A lightweight, framework-agnostic, pure-Rust **tabular dirty data preprocessing primitives library**, with first-class support for CJK / Taiwanese commercial reports (CSV and `.xlsx`).

`tbpx` intentionally avoids forcing an opinionated execution engine, DataFrame runtime, or reporting framework. Instead, it provides composable **lightweight IR types, streaming readers, structural normalization operators, cell cleaners, dirty value parsers, and online EDA profilers** so upper-level Rust services can assemble custom data processing pipelines.

See [GOAL.md](GOAL.md) for project positioning and non-goals, and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the architecture and module design.

---

## Key Capabilities

- **Streaming-First & GB-Scale Ready**: [`RowStream`] and [`RowStreamExt`] (`.filter_rows()`, `.map_rows()`, `.batches()`) with zero-allocation buffer reuse (`read_row_into`) and bounded lookahead/trailing windows (`LookaheadWindow`, `TrailingWindow`).
- **Two-Pass Streaming Excel (`.xlsx`)**: Pass 1 scans `<mergeCells>` metadata only; Pass 2 streams `<sheetData>` rows with live merged-cell expansion (`CellFlags::FROM_MERGED_CELL`) and Excel serial date conversion (1900 & 1904 date systems).
- **Exact Financial Precision**: `TypedValue::Decimal` uses `rust_decimal::Decimal` directly.
- **CJK Commercial Reports First-Class**: UTF-8 BOM / Big5 / GBK / UTF-16 encoding detection and streaming transcoding, full-width/half-width normalization, invisible character stripping, ROC calendar (`113/05/01`, `民國113年5月1日`), accounting negatives `(1,234)`, currency symbols, and CJK magnitude units (`萬`, `億`, `兆`) with user-extensible rules.
- **Bounded-Memory Streaming EDA (`profile`)**: Single-pass Welford online statistics, Chan's parallel `merge()`, reservoir quantiles, Exact-to-HyperLogLog (4 KB) cardinality estimation, Space-Saving Top-K frequent items, dirt pattern counters, and dominant type inference with configurable feature toggles.

---

## Cargo Feature Flags

| Feature | Default | Description |
| :--- | :---: | :--- |
| `encoding` | Yes | `encoding_rs` + `chardetng` encoding detection and constant-memory streaming transcoding |
| `csv` | Yes | Zero-dependency, fault-tolerant byte-level streaming CSV reader with delimiter inference |
| `xlsx` | No | `zip` (`deflate` only) + `quick-xml` two-pass streaming `.xlsx` workbook/sheet reader |
| `serde` | No | `Serialize`/`Deserialize` for IR, `TableProfile`, and option structs (`SimpleDate`/`SimpleDateTime` as ISO strings) |
| `chrono` | No | Bidirectional conversions between `SimpleDate`/`SimpleDateTime` and `chrono::NaiveDate`/`NaiveDateTime` |

---

## Quick Start

### Run the Built-In CLI Evaluation Example

```powershell
# Run on the built-in dirty Taiwanese commercial CSV sample
cargo run --example tbpx_demo --all-features -- --demo

# Evaluate a real CSV or .xlsx file
cargo run --example tbpx_demo --all-features -- path/to/report.csv --preview 10
cargo run --example tbpx_demo --all-features -- path/to/report.xlsx --sheet Sheet1

# Output the streaming EDA TableProfile as JSON (requires `serde` feature)
cargo run --example tbpx_demo --all-features -- --demo --json
```

### Library Usage Example

```rust
use std::io::Cursor;
use tbpx::ingest::{CsvOptions, CsvReader};
use tbpx::ir::{RawRow, RowStream, RowStreamExt};
use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfiler};
use tbpx::structure::{
    align_row_width, detect_header_row, is_empty_row, normalize_header_names,
    HeaderNormOptions, LookaheadWindow, SummaryRowDetector, WidthAlignMode,
};

let csv_data = "2024 Sales Report\n\nDate,Region,Amount\n113/05/01,Taipei,\"NT$ 1,250.50\"\nTotal,,\"NT$ 1,250.50\"\n";
let reader = CsvReader::from_reader_auto_encoding(Cursor::new(csv_data), CsvOptions::default()).unwrap();

// 1. Bounded lookahead to locate the header row and skip preamble lines
let mut window = LookaheadWindow::fill(reader, 64).unwrap();
let header = detect_header_row(window.peek_rows()).unwrap();
let raw_names: Vec<String> = window.peek_rows()[header.row_offset]
    .cells.iter().map(|c| c.as_str().to_owned()).collect();
let headers = normalize_header_names(&raw_names, &HeaderNormOptions::default());
window.skip_rows(header.row_offset + 1).unwrap();

// 2. Stream body rows: filter empty/summary rows, align width, and run online EDA
let summary_det = SummaryRowDetector::default();
let width = headers.len();
let mut stream = window
    .filter_rows(|r| !is_empty_row(r) && !summary_det.is_summary_row(r))
    .map_rows(|r| { align_row_width(r, width, WidthAlignMode::PadAndTruncate); });

let mut profiler = TableProfiler::with_headers(headers, ProfilerOptions::default());
let mut row = RawRow::default();
while stream.read_row_into(&mut row).unwrap() {
    profiler.feed_row(&row);
}
let profile = profiler.finish();
```

---

## Testing & Documentation

```powershell
# Run all unit, integration, property-based (proptest), and doc tests
cargo test --all-features
cargo test --no-default-features

# Build and open rustdoc
cargo doc --all-features --no-deps --open
```
