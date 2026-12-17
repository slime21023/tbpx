//! Zero-dependency CLI example demonstrating how an upper-level Rust service
//! composes `tbpx` primitives into a streaming dirty-table cleaning & EDA tool.
//!
//! Usage:
//!   cargo run --example tbpx_demo --all-features -- --demo
//!   cargo run --example tbpx_demo --all-features -- path/to/report.csv
//!   cargo run --example tbpx_demo --all-features -- path/to/report.xlsx --sheet Sheet1
//!   cargo run --example tbpx_demo --all-features -- path/to/report.csv --json

use std::fs::File;
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::Instant;

use tbpx::clean::{CellCleaner, CleanChain};
use tbpx::ingest::{CsvOptions, CsvReader};
use tbpx::ir::{RawRow, RowStream, RowStreamExt, ValueType};
use tbpx::parse::{parse_as, ParseConfig};
use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfile, TableProfiler};
use tbpx::structure::{
    align_row_width, detect_header_row, is_empty_row, normalize_header_names, HeaderNormOptions,
    LookaheadWindow, SummaryRowDetector, WidthAlignMode,
};

struct CliArgs {
    input_path: Option<String>,
    use_demo: bool,
    sheet_name: Option<String>,
    preview_rows: usize,
    output_json: bool,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut args = std::env::args().skip(1);
    let mut cli = CliArgs {
        input_path: None,
        use_demo: false,
        sheet_name: None,
        preview_rows: 5,
        output_json: false,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => cli.use_demo = true,
            "--json" => cli.output_json = true,
            "--sheet" => {
                cli.sheet_name = Some(
                    args.next()
                        .ok_or_else(|| "--sheet requires a worksheet name".to_owned())?,
                );
            }
            "--preview" => {
                let n = args
                    .next()
                    .ok_or_else(|| "--preview requires a number".to_owned())?
                    .parse::<usize>()
                    .map_err(|_| "--preview must be a non-negative integer".to_owned())?;
                cli.preview_rows = n;
            }
            "-h" | "--help" => {
                print_usage();
                std::process::exit(0);
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {other}"));
            }
            path => {
                if cli.input_path.is_some() {
                    return Err("only one input file path is allowed".to_owned());
                }
                cli.input_path = Some(path.to_owned());
            }
        }
    }

    if !cli.use_demo && cli.input_path.is_none() {
        cli.use_demo = true;
    }
    Ok(cli)
}

fn print_usage() {
    println!(
        "tbpx_demo — Streaming dirty tabular data evaluation CLI\n\n\
         USAGE:\n  \
         cargo run --example tbpx_demo --all-features -- [OPTIONS] [FILE]\n\n\
         OPTIONS:\n  \
         --demo             Run on built-in dirty Taiwanese commercial report sample (Big5)\n  \
         --sheet <NAME>     Worksheet name for .xlsx files (defaults to first sheet)\n  \
         --preview <N>      Number of cleaned/parsed rows to preview (default: 5)\n  \
         --json             Print TableProfile as JSON (requires --features serde)\n  \
         -h, --help         Show this help message"
    );
}

struct EvalSummary {
    detected_header_row: Option<u64>,
    headers: Vec<String>,
    skipped_empty_rows: u64,
    skipped_summary_rows: u64,
    ragged_rows: u64,
    preview: Vec<(u64, Vec<String>)>,
    profile: TableProfile,
}

fn evaluate_stream<S>(stream: S, preview_limit: usize) -> Result<EvalSummary, String>
where
    S: RowStream,
    S::Error: std::fmt::Display,
{
    let mut window = LookaheadWindow::fill(stream, 64).map_err(|e| e.to_string())?;
    let header_cand = detect_header_row(window.peek_rows());

    let (detected_header_row, headers) = match header_cand {
        Some(cand) => {
            let raw_names: Vec<String> = window.peek_rows()[cand.row_offset]
                .cells
                .iter()
                .map(|c| c.as_str().to_owned())
                .collect();
            let norm = normalize_header_names(&raw_names, &HeaderNormOptions::default());
            window
                .skip_rows(cand.row_offset + 1)
                .map_err(|e| e.to_string())?;
            (Some(cand.row_index), norm)
        }
        None => (None, Vec::new()),
    };

    let summary_det = SummaryRowDetector::default();
    let mut skipped_empty_rows = 0u64;
    let mut skipped_summary_rows = 0u64;
    let target_width = headers.len();
    let mut ragged_rows = 0u64;

    let mut pipeline = window
        .filter_rows(|row| {
            if is_empty_row(row) {
                skipped_empty_rows += 1;
                return false;
            }
            if summary_det.is_summary_row(row) {
                skipped_summary_rows += 1;
                return false;
            }
            true
        })
        .map_rows(|row| {
            if target_width > 0
                && align_row_width(row, target_width, WidthAlignMode::PadAndTruncate).was_ragged()
            {
                ragged_rows += 1;
            }
        });

    let mut profiler = if headers.is_empty() {
        TableProfiler::new(ProfilerOptions::default())
    } else {
        TableProfiler::with_headers(headers.clone(), ProfilerOptions::default())
    };

    let cleaner = CleanChain::default_commercial();
    let mut preview = Vec::with_capacity(preview_limit);
    let mut row = RawRow::default();

    while pipeline.read_row_into(&mut row).map_err(|e| e.to_string())? {
        profiler.feed_row(&row);

        if preview.len() < preview_limit {
            let cleaned_cells: Vec<String> = row
                .cells
                .iter()
                .map(|c| {
                    cleaner
                        .clean(c.as_str())
                        .into_owned()
                        .unwrap_or_else(|| "<NULL>".to_owned())
                })
                .collect();
            preview.push((row.row_index, cleaned_cells));
        }
    }

    let profile = profiler.finish();
    Ok(EvalSummary {
        detected_header_row,
        headers,
        skipped_empty_rows,
        skipped_summary_rows,
        ragged_rows,
        preview,
        profile,
    })
}

fn format_parsed_preview(raw: &str, col_type: ValueType, cfg: &ParseConfig) -> String {
    if raw == "<NULL>" {
        return "<NULL>".to_owned();
    }
    format!("{:?}", parse_as(raw, col_type, cfg))
}

fn print_summary(source_label: &str, summary: &EvalSummary, elapsed_ms: f64, output_json: bool) {
    if output_json {
        #[cfg(feature = "serde")]
        {
            println!(
                "{}",
                serde_json::to_string_pretty(&summary.profile).unwrap()
            );
            return;
        }
        #[cfg(not(feature = "serde"))]
        {
            eprintln!("error: --json requires compiling with `--features serde`");
            std::process::exit(1);
        }
    }

    println!("=== tbpx Evaluation Summary ===");
    println!("Source            : {source_label}");
    println!("Elapsed           : {elapsed_ms:.2} ms");
    println!(
        "Header Row (0-idx): {}",
        summary
            .detected_header_row
            .map(|r| r.to_string())
            .unwrap_or_else(|| "none".to_owned())
    );
    println!("Normalized Headers: {:?}", summary.headers);
    println!(
        "Rows              : {} body | {} empty skipped | {} summary skipped | {} ragged aligned",
        summary.profile.row_count,
        summary.skipped_empty_rows,
        summary.skipped_summary_rows,
        summary.ragged_rows
    );

    println!("\n--- Column Profiles (Streaming EDA) ---");
    for (idx, col) in summary.profile.columns.iter().enumerate() {
        let name = col.name.as_deref().unwrap_or("<unnamed>");
        println!(
            "[{idx}] {name:<12} | type={:?} ({:.0}%) | null={}/{} | distinct={}{} | dirt(fullwidth={}, curr={}, parens={}, roc={})",
            col.inference.inferred_type,
            col.inference.confidence * 100.0,
            col.null_count,
            col.total_count,
            col.cardinality.count,
            if col.cardinality.is_exact { "" } else { "~" },
            col.dirt.fullwidth_chars,
            col.dirt.currency_symbols,
            col.dirt.accounting_parens,
            col.dirt.roc_dates,
        );
        if let Some(num) = col.numeric {
            let p50 = num
                .quantiles
                .map(|q| format!("{:.2}", q.p50))
                .unwrap_or_else(|| "-".to_owned());
            println!(
                "      numeric -> min={:.2}, max={:.2}, mean={:.2}, std={:.2}, p50={}",
                num.min, num.max, num.mean, num.std_dev, p50
            );
        }
    }

    if !summary.preview.is_empty() {
        let parse_cfg = ParseConfig::default();
        println!(
            "\n--- Cleaned & Typed Preview (first {} rows) ---",
            summary.preview.len()
        );
        for (row_idx, cells) in &summary.preview {
            let typed: Vec<String> = cells
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let ty = summary
                        .profile
                        .columns
                        .get(i)
                        .map(|col| col.inference.inferred_type)
                        .unwrap_or(ValueType::Text);
                    format_parsed_preview(c, ty, &parse_cfg)
                })
                .collect();
            println!("  row #{row_idx}: {typed:?}");
        }
    }
}

fn run_csv<R: Read>(reader: R, label: &str, cli: &CliArgs) -> Result<(), String> {
    let start = Instant::now();
    let csv = CsvReader::from_reader_auto_encoding(reader, CsvOptions::default())
        .map_err(|e| e.to_string())?;
    let delim = csv.delimiter() as char;
    let summary = evaluate_stream(csv, cli.preview_rows)?;
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    print_summary(
        &format!("{label} (CSV, delimiter={delim:?})"),
        &summary,
        elapsed_ms,
        cli.output_json,
    );
    Ok(())
}

fn main() {
    let cli = match parse_args() {
        Ok(c) => c,
        Err(msg) => {
            eprintln!("error: {msg}\n");
            print_usage();
            std::process::exit(1);
        }
    };

    let result = if cli.use_demo {
        // Built-in dirty Taiwanese commercial CSV sample (encoded as UTF-8 with BOM + dirty values)
        let sample = "\u{FEFF}2024年度 台灣區銷售明細報表（內部稽核用）\r\n\
                      製表日期：113/05/15\r\n\
                      \r\n\
                      交易日期,區域,品項,銷售金額,是否結案\r\n\
                      113/05/01,台北,筆記型電腦,\"NT$ 32,500.50\",是\r\n\
                      民國113年5月2日,台北,無線滑鼠,(850.00),否\r\n\
                      １１３／０５／０３,高雄,企業伺服器,2.5萬,Y\r\n\
                      113/05/04,台中,維護合約,N/A,無,多餘欄\r\n\
                      小計 (北區),,,\"NT$ 31,650.50\",\r\n\
                      113/05/05,台北,機械鍵盤,\"NT$ 3,200\",是\r\n\
                      合 計,,,\"NT$ 59,850.50\",\r\n";
        run_csv(Cursor::new(sample.as_bytes()), "<built-in demo>", &cli)
    } else {
        let path_str = cli.input_path.as_deref().unwrap();
        let path = Path::new(path_str);
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase());

        if ext.as_deref() == Some("xlsx") {
            #[cfg(feature = "xlsx")]
            {
                let start = Instant::now();
                let file = File::open(path).map_err(|e| format!("failed to open {path_str}: {e}"));
                file.and_then(|f| {
                    let mut wb = tbpx::ingest::XlsxWorkbook::open(f).map_err(|e| e.to_string())?;
                    let sheet_label = match &cli.sheet_name {
                        Some(name) => name.clone(),
                        None => wb
                            .sheet_names()
                            .first()
                            .copied()
                            .unwrap_or("<empty>")
                            .to_owned(),
                    };
                    let sheet = match &cli.sheet_name {
                        Some(name) => wb.open_sheet_by_name(name, tbpx::ingest::XlsxOptions::default()),
                        None => wb.open_sheet_by_index(0, tbpx::ingest::XlsxOptions::default()),
                    }
                    .map_err(|e| e.to_string())?;
                    let summary = evaluate_stream(sheet, cli.preview_rows)?;
                    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                    print_summary(
                        &format!("{path_str} (XLSX, sheet={sheet_label:?})"),
                        &summary,
                        elapsed_ms,
                        cli.output_json,
                    );
                    Ok(())
                })
            }
            #[cfg(not(feature = "xlsx"))]
            {
                Err("reading .xlsx requires compiling with `--features xlsx`".to_owned())
            }
        } else {
            File::open(path)
                .map_err(|e| format!("failed to open {path_str}: {e}"))
                .and_then(|f| run_csv(f, path_str, &cli))
        }
    };

    if let Err(err) = result {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
