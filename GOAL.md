# `tbpx` — Project Goals & Scope (GOAL)

## 1. One-Liner Positioning

**`tbpx` is a lightweight, framework-agnostic, pure-Rust primitives library for preprocessing dirty tabular data, with CJK / Taiwanese commercial reports as a first-class citizen.**

Rather than embedding a monolithic execution engine or reporting system, `tbpx` provides composable **lightweight IR types, streaming readers, structural normalization operators, cell text cleaners, dirty value parsers, and streaming EDA profilers**, enabling upper-level Rust services to build either heuristic auto-cleaning pipelines or strict rule-driven ingestion engines.

---

## 2. Core Problem Domain

Covers both **structural dirt** and **value-level dirt**, targeting **CSV and Excel (`.xlsx`) commercial reports** as primary data sources:

- **Structural Dirt**
  - Mixed/legacy encodings (UTF-8 BOM, Big5, GBK, UTF-16) and inconsistent delimiters
  - Broken quotes, embedded newlines, and ragged column counts
  - Preamble title/metadata rows, blank separator rows, and trailing subtotal/total/note rows
  - Multi-row headers and duplicate/messy column names
  - Excel merged cells and grouped vertical forward-fill (`ffill`)
- **Value-Level Dirt**
  - Invisible/control characters (BOM, ZWSP, ZWNJ, etc.), full-width spaces (`\u{3000}`), and mixed full-width/half-width text
  - Diverse null/missing-value tokens (`N/A`, `#DIV/0!`, `-`, `—`, `無`, `不適用`, blank, etc.)
  - Commercial dirty numbers: thousands commas, currency prefixes/suffixes (`NT$`, `$`, `¥`, `元`, `新台幣`), percentages, accounting negatives `(1,234)`, and CJK magnitude units (`萬`, `億`, `兆`)
  - Mixed date and boolean formats: ISO, slash/dot delimited, compact (`20240501`, `1130501`), **ROC calendar** (`113/05/01`, `民國113年5月1日`), and localized booleans (`是/否`, `有/無`, `Y/N`)

---

## 3. Core Design Principles

1. **Primitives over Framework**
   - Separate detection (`Detect`) from transformation (`Transform`) so upper-level services decide orchestration, retry, quarantine, and reporting strategies.
2. **Streaming-First & GB-Scale Bounded Memory**
   - Process rows sequentially with buffer reuse (`RowStream::read_row_into`) and bounded lookahead/trailing windows so memory usage scales with $O(\text{window})$ rather than $O(\text{file size})$.
   - Excel (`.xlsx`) uses a **two-pass scan**: Pass 1 extracts `<mergeCells>` metadata; Pass 2 streams `<sheetData>` rows while expanding active merged regions on the fly.
3. **Exact Financial Precision**
   - Adopt `rust_decimal::Decimal` directly in the core IR to prevent floating-point precision loss on financial amounts.
4. **CJK Commercial Reports First-Class**
   - Big5/GBK transcoding, full-width/half-width conversion, ROC calendar, CJK numeric units, and localized null tokens are native built-in capabilities.
5. **Lightweight Dependencies & Idiomatic Rust API**
   - Gate optional formats and ecosystem integrations behind Cargo feature flags (`csv`, `encoding`, `xlsx`, `serde`, `chrono`).
   - Favor zero-copy fast paths (`Cow<'a, str>`), buffer reuse, and strongly-typed errors without proc-macro bloat in core.
6. **Online Streaming EDA (`profile`)**
   - Provide bounded-memory, parallel-mergeable (`merge`) streaming column/table profilers for type inference, dirt diagnostics, and distribution estimation.

---

## 4. Explicit Non-Goals

To keep the underlying library focused and lightweight, the following are explicitly **out of scope** for `tbpx`:

- **No built-in audit/reporting module (`report`)**: Cleaning reports, audit logs, and dead-letter export formats belong to the calling Rust service. `tbpx` exposes structured per-cell outcomes (`CleanOutcome`, `ParseOutcome`, `AlignResult`) so callers can aggregate metrics cleanly.
- **No heavy DataFrame lock-in**: Do not require `polars` or `arrow` in the core IR.
- **No async runtime, CLI framework, or FFI bindings in core**: Focus strictly on synchronous/streaming pure-Rust APIs (no `tokio`, PyO3, or CLI dependencies in the library crate).
- **No opaque black-box auto-fixer**: Heuristic detectors return structured scores and candidates rather than mutating data silently without caller control.

---

## 5. Success Criteria (v0.x)

- **Performance & Memory**: Single-threaded streaming over GB-scale dirty CSVs (transcoding + cleaning + parsing + profiling) stays within constant bounded memory (tens of MB).
- **Correctness**: Verified by both deterministic commercial-report regression tests and property-based tests (`proptest`) covering round-trip, idempotence, no-panic, and parallel merge equivalence.
- **Composability**: Upper-level Rust services can build both strict schema-driven ingestion pipelines and exploratory EDA tools cleanly using only `tbpx`'s public primitives.
