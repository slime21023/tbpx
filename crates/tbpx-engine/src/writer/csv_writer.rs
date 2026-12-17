use std::io::{BufWriter, Write};

use tbpx::ir::TypedValue;

use crate::error::EngineError;
use crate::executor::RowSink;

/// Streaming RFC-4180 UTF-8 CSV writer (no BOM, `\n` line endings).
pub struct CsvRowSink<W: Write> {
    writer: BufWriter<W>,
}

impl<W: Write> CsvRowSink<W> {
    /// Create a CSV sink and immediately write the header row.
    pub fn new(inner: W, headers: &[String]) -> Result<Self, EngineError> {
        let mut writer = BufWriter::new(inner);
        for (i, h) in headers.iter().enumerate() {
            if i > 0 {
                writer.write_all(b",")?;
            }
            write_csv_field(&mut writer, h)?;
        }
        writer.write_all(b"\n")?;
        Ok(Self { writer })
    }
}

impl<W: Write> RowSink for CsvRowSink<W> {
    fn write_row(&mut self, values: &[TypedValue]) -> Result<(), EngineError> {
        for (i, val) in values.iter().enumerate() {
            if i > 0 {
                self.writer.write_all(b",")?;
            }
            match val {
                TypedValue::Null => {}
                TypedValue::Bool(b) => {
                    self.writer
                        .write_all(if *b { b"true" } else { b"false" })?;
                }
                TypedValue::Int(n) => {
                    write!(self.writer, "{n}")?;
                }
                TypedValue::Float(f) => {
                    if f.is_finite() {
                        write!(self.writer, "{f}")?;
                    }
                }
                TypedValue::Decimal(d) => {
                    write!(self.writer, "{d}")?;
                }
                TypedValue::Date(d) => {
                    write!(self.writer, "{d}")?;
                }
                TypedValue::DateTime(dt) => {
                    write!(self.writer, "{dt}")?;
                }
                TypedValue::Text(s) => {
                    write_csv_field(&mut self.writer, s)?;
                }
            }
        }
        self.writer.write_all(b"\n")?;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EngineError> {
        self.writer.flush()?;
        Ok(())
    }
}

fn write_csv_field<W: Write>(w: &mut W, s: &str) -> Result<(), std::io::Error> {
    if s.contains([',', '"', '\n', '\r']) {
        w.write_all(b"\"")?;
        for b in s.as_bytes() {
            if *b == b'"' {
                w.write_all(b"\"\"")?;
            } else {
                w.write_all(&[*b])?;
            }
        }
        w.write_all(b"\"")
    } else {
        w.write_all(s.as_bytes())
    }
}
