# `tbpx` Architecture Design & Development Plan

This document specifies the module boundaries, lightweight IR types, streaming execution model, dependency/feature strategy, and phased implementation roadmap for `tbpx`. See [GOAL.md](../GOAL.md) for positioning and non-goals.

---

## 1. Layered Module Architecture

`tbpx` follows a framework-agnostic, layered primitives architecture organized into 6 core modules:

```text
tbpx/src/
├── lib.rs                 # Crate root, overview docs, and top-level re-exports
├── ir/                    # Lightweight two-layer IR, streaming traits, and errors
│   ├── cell.rs            # RawCell, CellFlags, CleanOutcome, ParseOutcome
│   ├── row.rs             # RawRow, RowBatch, RowStream, RowStreamExt (filter/map/batches)
│   ├── value.rs           # TypedValue (rust_decimal::Decimal), SimpleDate, SimpleDateTime (+ ISO serde)
│   ├── chrono_interop.rs  # [feature = "chrono"] SimpleDate/SimpleDateTime <-> chrono NaiveDate/NaiveDateTime
│   └── error.rs           # ParseFailReason, TbpxError (hand-written Display + Error)
├── ingest/                # Fault-tolerant streaming readers & transcoders
│   ├── encoding.rs        # [feature = "encoding"] BOM/UTF-8/Big5/GBK/UTF-16 detection & TranscodingReader
│   ├── csv.rs             # [feature = "csv"] Delimiter inference & zero-dep fault-tolerant CsvReader
│   └── xlsx/              # [feature = "xlsx"] Two-pass streaming .xlsx reader
│       ├── mod.rs         # XlsxWorkbook entry point
│       ├── metadata.rs    # workbook.xml, rels, sharedStrings, styles, Pass-1 <mergeCells> scan
│       ├── sheet.rs       # Pass-2 XlsxSheetReader (RowStream) with live merged-cell expansion
│       └── serial_date.rs # A1 cell/range parser & Excel serial date conversion (1900 & 1904)
├── structure/             # Windowed & streaming structural normalization operators
│   ├── window.rs          # Bounded LookaheadWindow & TrailingWindow
│   ├── header.rs          # Header detection/ranking, multi-header flattening, name normalization/dedup
│   ├── filter.rs          # Empty-row check, SummaryRowDetector, RowFilterStream
│   └── align.rs           # Ragged width alignment, vertical ForwardFiller, horizontal_fill_row
├── clean/                 # Cell-level text normalization & localized null detection
│   ├── whitespace.rs      # Invisible/control char stripping & whitespace collapsing
│   ├── width.rs           # Full-width <-> half-width conversion (AllAscii / NumericAndPunctuation)
│   ├── null.rs            # Commercial ASCII/Excel-error & CJK null-token matcher
│   └── pipeline.rs        # CellCleaner trait & composable CleanChain
├── parse/                 # Dirty value parsers & schema-driven CellParser
│   ├── number.rs          # Dirty numbers -> Decimal / i64 / f64 (extensible currencies & units)
│   ├── date.rs            # Multi-format & ROC calendar date/datetime parser
│   ├── bool.rs            # English/CJK boolean parser with extensible BoolParseOptions
│   └── typed.rs           # CellParser trait, ParseConfig, parse_as, TypedCellParser
└── profile/               # Bounded-memory, parallel-mergeable streaming EDA profilers
    ├── column.rs          # ColumnProfiler, ColumnProfile, ProfilerOptions (with feature toggles)
    ├── table.rs           # TableProfiler, TableProfile (dynamic ragged expansion + merge)
    ├── numeric.rs         # Welford online stats, Chan parallel merge, reservoir quantiles
    ├── sketch.rs          # Exact-to-HLL (4 KB) cardinality & Space-Saving Top-K
    └── dirt.rs            # DirtStats, TypeHits, TypeInference
```

---

## 2. Core Data Model (Lightweight IR)

### Two-Layer Representation
Separating raw ingestion from typed parsing avoids premature coercion before structural normalization:

- **Raw Layer (`RawCell`, `RawRow`, `RowBatch`)**:
  - `RawRow` uses `u64` `row_index` (supporting >4B rows) and allows ragged column counts.
  - `CellFlags` is a compact `u8` bitflag recording provenance (`FROM_MERGED_CELL`, `HAS_CONTROL_CHARS`, `WAS_TRUNCATED`, `WAS_FILLED`).
- **Typed Layer (`TypedValue`, `ValueType`)**:
  - Variants: `Null`, `Bool(bool)`, `Int(i64)`, `Float(f64)`, `Decimal(rust_decimal::Decimal)`, `Date(SimpleDate)`, `DateTime(SimpleDateTime)`, `Text(String)`.
  - `SimpleDate` and `SimpleDateTime` are zero-dependency validated calendar structs; under `serde` they serialize as strict ISO strings (`"YYYY-MM-DD"`, `"YYYY-MM-DDTHH:MM:SS[.fff]"`), and under `chrono` they convert bidirectionally with `NaiveDate` / `NaiveDateTime`.

### Outcome Semantics (Replacing Built-In `report`)
Every cleaning and parsing primitive returns a typed outcome rather than writing to an internal report:
- `CleanOutcome<'a>`: `Unchanged(&'a str)` | `Cleaned(Cow<'a, str>)` | `Nullified`
- `ParseOutcome<T>`: `Parsed(T)` | `Null` | `Failed { raw: String, reason: ParseFailReason }`
- `AlignResult`: `{ original_width, final_width, padded_count, truncated_count }`

### Core Traits
- `RowStream`: `next_row(&mut self)` and buffer-reusing `read_row_into(&mut self, buf: &mut RawRow)`.
- `RowStreamExt`: `.filter_rows()`, `.map_rows()`, and `.batches(n)` combinators.
- `CellCleaner`: `clean<'a>(&self, input: &'a str) -> CleanOutcome<'a>`.
- `CellParser`: `parse(&self, input: &str) -> ParseOutcome<TypedValue>` (enables mixing built-in `TypedCellParser` with custom domain parsers).
- `StreamingProfiler<T>`: `feed`, `merge`, `finish`.

---

## 3. GB-Scale Streaming & Key Technical Strategies

### Streaming-First + Bounded Lookahead
1. **Byte-level peek (64 KB)**: `TranscodingReader` detects BOM/encoding (UTF-8 fast path bypasses decoder) and `CsvReader` infers the delimiter (`,`, `\t`, `;`, `|`).
2. **Row-level lookahead (`LookaheadWindow`)**: Buffers up to $N$ leading rows for `detect_header_row` / `flatten_multi_headers`, then chains seamlessly into constant-memory streaming.
3. **Trailing footer handling (`TrailingWindow`)**: Bounded ring buffer of the last $N$ rows for inspecting/discarding footer notes without full-file buffering.
4. **Runaway quote protection**: `CsvOptions::max_field_bytes` (default 16 MB) prevents OOM on unclosed quotes in multi-GB files by truncating and setting `CellFlags::WAS_TRUNCATED`.

### Two-Pass Streaming `.xlsx`
Because `<mergeCells>` appears *after* `<sheetData>` in OOXML worksheet XML, `XlsxWorkbook` uses a two-pass streaming design over `zip` + `quick-xml`:
- **Pass 1**: Stream the target sheet XML and index only `<mergeCells>` into `MergeRange` entries.
- **Pass 2**: Re-open the sheet entry and stream `<sheetData>` rows sequentially, caching only currently active merged-cell values (`start_row <= r <= end_row`), expanding them onto omitted/empty cells with `CellFlags::FROM_MERGED_CELL`, and evicting immediately past `end_row`.

### Bounded-Memory Streaming EDA (`profile`)
- **Numeric stats**: Welford's online algorithm ($O(1)$ memory) + Chan's parallel variance formula for exact `merge()`.
- **Quantiles**: Fixed-capacity Reservoir Sampling (Algorithm R with deterministic SplitMix64, zero `rand` dependency); exact when `count <= capacity`.
- **Cardinality**: Exact `HashSet<u64>` (deterministic FNV-1a + SplitMix64 hash) up to `exact_cardinality_limit` (default 4096), automatically promoting to a 4 KB HyperLogLog (`p = 12`).
- **Top-K**: Space-Saving algorithm with bounded counter map (`k * 4`).
- **Feature toggles**: `ProfilerOptions` allows disabling numeric stats, quantiles, cardinality, or Top-K independently (with `ProfilerOptions::fast_type_inference()` preset).

---

## 4. Lightweight Dependency & Feature Flag Matrix

| Feature Flag | Default | Dependencies | Purpose |
| :--- | :---: | :--- | :--- |
| *(core)* | Always | `rust_decimal` (`no-default-features`, `std`) | `ir`, `clean`, `parse`, `structure`, `profile` |
| `encoding` | Yes | `encoding_rs`, `chardetng` | Encoding detection & streaming transcoding |
| `csv` | Yes | *(none)* | Zero-dependency fault-tolerant streaming CSV reader |
| `xlsx` | No | `zip` (`deflate` only), `quick-xml` | Two-pass streaming `.xlsx` reader |
| `serde` | No | `serde` (`derive`), `rust_decimal/serde` | JSON/YAML/TOML serialization for IR, profiles, configs |
| `chrono` | No | `chrono` (`no-default-features`, `std`) | `SimpleDate`/`SimpleDateTime` ↔ `chrono` interop |

---

## 5. Phased Development Status

- [x] **Phase 1 — Core IR, `clean`, and `parse`**: Two-layer IR (`Decimal`, `SimpleDate`, outcomes), text/width/null cleaners, commercial number/date/ROC/bool parsers.
- [x] **Phase 2 — Streaming CSV & Encoding (`ingest`)**: BOM/Big5/GBK/UTF-16 `TranscodingReader`, delimiter inference, fault-tolerant `CsvReader` with `read_row_into` buffer reuse.
- [x] **Phase 3 — Structural Normalization (`structure`)**: `LookaheadWindow`, `TrailingWindow`, header detection, multi-header flattening, name normalization/dedup, `SummaryRowDetector`, width alignment, `ForwardFiller`.
- [x] **Phase 4 — Streaming EDA (`profile`)**: Welford + Chan merge, reservoir quantiles, Exact-to-HLL, Space-Saving Top-K, `DirtStats`, `ColumnProfiler`, `TableProfiler`.
- [x] **Phase 5 — Two-Pass Streaming `.xlsx`**: `XlsxWorkbook`, `XlsxSheetReader`, live merged-cell expansion, sparse row/col handling, 1900/1904 serial date conversion.
- [x] **Phase 6 — Ecosystem Interop & Flexibility**: `serde` (ISO date strings) & `chrono` features, `CellParser`/`parse_as`, extensible `NumberParseOptions`/`BoolParseOptions`, `RowStreamExt` combinators, `ProfilerOptions` toggles, `proptest` PBT suite, and `examples/tbpx_demo.rs`.
