//! Agent-first stateless CLI for `tbpx`.
//!
//! All subcommands emit a strict JSON envelope on `stdout`:
//! - Success: `{ "ok": true, "command": "...", "data": { ... } }`
//! - Failure: `{ "ok": false, "command": "...", "error": { "code": "...", "message": "...", "hint": "...", "exit_code": N } }`
//!
//! Exit codes:
//! - `0`: Success
//! - `1`: CLI argument or Spec validation error
//! - `2`: I/O or input format error
//! - `3`: Data quality gate failure or `abort` policy triggered

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{json, Value};
use tbpx_engine::{
    dry_run_file, inspect_file, plan_from_inspect, run_file, EngineError, InspectOptions,
    OutputFormat, Spec,
};

#[derive(Parser)]
#[command(
    name = "tbpx",
    version,
    about = "Agent-first stateless CLI for dirty tabular data preprocessing (CSV / XLSX -> CSV / JSONL / Parquet)"
)]
struct Cli {
    /// Emit compact single-line JSON instead of pretty-printed JSON.
    #[arg(long, global = true)]
    compact: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
enum CliOutputFormat {
    Csv,
    Jsonl,
    Parquet,
}

impl From<CliOutputFormat> for OutputFormat {
    fn from(f: CliOutputFormat) -> Self {
        match f {
            CliOutputFormat::Csv => Self::Csv,
            CliOutputFormat::Jsonl => Self::Jsonl,
            CliOutputFormat::Parquet => Self::Parquet,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Read-only inspection of a CSV or .xlsx file (encoding, delimiter, headers, bounded preview, streaming EDA).
    Inspect {
        /// Path to the input CSV or .xlsx file.
        file: PathBuf,
        /// Worksheet name for .xlsx files (defaults to first sheet).
        #[arg(long)]
        sheet: Option<String>,
        /// Maximum number of body sample rows to include (default: 5).
        #[arg(long, default_value_t = 5)]
        sample: usize,
        /// Optional cap on body rows profiled (for rapid sampling of GB-scale files).
        #[arg(long)]
        max_rows: Option<u64>,
        /// Fast mode: skip quantiles, HLL cardinality, and Top-K for maximum GB-scale speed.
        #[arg(long)]
        fast: bool,
    },
    /// Generate an editable draft preprocessing Spec JSON from an input file.
    Plan {
        /// Path to the input CSV or .xlsx file.
        file: PathBuf,
        /// Worksheet name for .xlsx files (defaults to first sheet).
        #[arg(long)]
        sheet: Option<String>,
        /// Target output format recorded in the generated spec.
        #[arg(long, value_enum, default_value_t = CliOutputFormat::Csv)]
        output_format: CliOutputFormat,
        /// Write the generated spec JSON to a file path (also returned in stdout JSON).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Optional cap on body rows profiled (for rapid planning on GB-scale files).
        #[arg(long)]
        max_rows: Option<u64>,
        /// Fast mode during initial profiling.
        #[arg(long)]
        fast: bool,
    },
    /// Validate a Spec and simulate execution without writing cleaned output files.
    DryRun {
        /// Path to the input CSV or .xlsx file.
        file: PathBuf,
        /// Path to the Spec JSON file.
        #[arg(long)]
        spec: PathBuf,
        /// Maximum number of body rows to evaluate (omit to scan the entire file).
        #[arg(long)]
        limit: Option<u64>,
    },
    /// Execute a Spec in constant-memory streaming mode to produce clean output, optional quarantine, and audit report.
    Run {
        /// Path to the input CSV or .xlsx file.
        file: PathBuf,
        /// Path to the Spec JSON file.
        #[arg(long)]
        spec: PathBuf,
        /// Path to the cleaned output file (CSV, JSONL, or Parquet).
        #[arg(long)]
        out: PathBuf,
        /// Override the output format defined in the Spec.
        #[arg(long, value_enum)]
        format: Option<CliOutputFormat>,
        /// Optional path for quarantined (dead-letter) rows in JSONL format.
        #[arg(long)]
        quarantine: Option<PathBuf>,
        /// Optional path to write the standalone ExecutionReport JSON file.
        #[arg(long)]
        report: Option<PathBuf>,
    },
    /// Print the JSON Schema for Spec files so agents can self-discover valid fields.
    Schema,
}

#[derive(Serialize)]
struct SuccessEnvelope<T: Serialize> {
    ok: bool,
    command: &'static str,
    data: T,
}

#[derive(Serialize)]
struct ErrorDetail {
    code: &'static str,
    message: String,
    hint: &'static str,
    exit_code: i32,
}

#[derive(Serialize)]
struct ErrorEnvelope {
    ok: bool,
    command: &'static str,
    error: ErrorDetail,
}

fn emit_json<T: Serialize>(value: &T, compact: bool) {
    let serialized = if compact {
        serde_json::to_string(value)
    } else {
        serde_json::to_string_pretty(value)
    };
    match serialized {
        Ok(s) => println!("{s}"),
        Err(e) => eprintln!("fatal json serialization error: {e}"),
    }
}

fn load_spec(path: &Path) -> Result<Spec, EngineError> {
    let raw = fs::read_to_string(path)?;
    let spec: Spec = serde_json::from_str(&raw).map_err(|e| {
        EngineError::InvalidSpec(format!("failed to parse spec JSON {}: {e}", path.display()))
    })?;
    Ok(spec)
}

fn execute_command(cmd: Command) -> (&'static str, Result<Value, EngineError>) {
    match cmd {
        Command::Inspect {
            file,
            sheet,
            sample,
            max_rows,
            fast,
        } => {
            let opts = InspectOptions {
                sheet,
                sample_rows: sample,
                max_rows,
                fast,
                ..InspectOptions::default()
            };
            let res = inspect_file(&file, &opts)
                .and_then(|r| serde_json::to_value(r).map_err(EngineError::from));
            ("inspect", res)
        }
        Command::Plan {
            file,
            sheet,
            output_format,
            out,
            max_rows,
            fast,
        } => {
            let opts = InspectOptions {
                sheet,
                max_rows,
                fast,
                ..InspectOptions::default()
            };
            let res = inspect_file(&file, &opts).and_then(|inspected| {
                let spec = plan_from_inspect(&inspected, output_format.into());
                if let Some(ref out_path) = out {
                    let pretty = serde_json::to_string_pretty(&spec)?;
                    fs::write(out_path, format!("{pretty}\n"))?;
                }
                Ok(json!({
                    "spec_path": out.as_ref().map(|p| p.display().to_string()),
                    "spec": spec,
                }))
            });
            ("plan", res)
        }
        Command::DryRun { file, spec, limit } => {
            let res = load_spec(&spec)
                .and_then(|s| dry_run_file(&file, &s, limit))
                .and_then(|r| serde_json::to_value(r).map_err(EngineError::from));
            ("dry-run", res)
        }
        Command::Run {
            file,
            spec,
            out,
            format,
            quarantine,
            report,
        } => {
            let res = load_spec(&spec).and_then(|mut s| {
                if let Some(f) = format {
                    s.output.format = f.into();
                }
                let exec_report =
                    run_file(&file, &s, &out, quarantine.as_deref(), report.as_deref())?;
                Ok(json!({
                    "output_path": out.display().to_string(),
                    "quarantine_path": quarantine.as_ref().map(|p| p.display().to_string()),
                    "report_path": report.as_ref().map(|p| p.display().to_string()),
                    "report": exec_report,
                }))
            });
            ("run", res)
        }
        Command::Schema => ("schema", Ok(Spec::json_schema())),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let compact = cli.compact;
    let (cmd_name, result) = execute_command(cli.command);

    match result {
        Ok(data) => {
            emit_json(
                &SuccessEnvelope {
                    ok: true,
                    command: cmd_name,
                    data,
                },
                compact,
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            let code = err.exit_code();
            emit_json(
                &ErrorEnvelope {
                    ok: false,
                    command: cmd_name,
                    error: ErrorDetail {
                        code: err.code(),
                        message: err.to_string(),
                        hint: err.hint(),
                        exit_code: code,
                    },
                },
                compact,
            );
            ExitCode::from(code as u8)
        }
    }
}
