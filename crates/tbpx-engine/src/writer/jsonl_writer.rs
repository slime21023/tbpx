use std::io::{BufWriter, Write};

use serde_json::{Map, Number, Value};
use tbpx::ir::TypedValue;

use crate::error::EngineError;
use crate::executor::RowSink;

/// Streaming JSON Lines (JSONL) writer emitting one JSON object per row.
///
/// `Decimal`, `Date`, and `DateTime` values are serialized as exact strings to prevent
/// precision loss in JSON consumers.
pub struct JsonlRowSink<W: Write> {
    headers: Vec<String>,
    writer: BufWriter<W>,
}

impl<W: Write> JsonlRowSink<W> {
    pub fn new(inner: W, headers: Vec<String>) -> Self {
        Self {
            headers,
            writer: BufWriter::new(inner),
        }
    }
}

impl<W: Write> RowSink for JsonlRowSink<W> {
    fn write_row(&mut self, values: &[TypedValue]) -> Result<(), EngineError> {
        let mut obj = Map::with_capacity(self.headers.len());
        for (i, val) in values.iter().enumerate() {
            let key = self
                .headers
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("col_{}", i + 1));
            let json_val = match val {
                TypedValue::Null => Value::Null,
                TypedValue::Bool(b) => Value::Bool(*b),
                TypedValue::Int(n) => Value::Number(Number::from(*n)),
                TypedValue::Float(f) => Number::from_f64(*f)
                    .map(Value::Number)
                    .unwrap_or(Value::Null),
                TypedValue::Decimal(d) => Value::String(d.to_string()),
                TypedValue::Date(d) => Value::String(d.to_string()),
                TypedValue::DateTime(dt) => Value::String(dt.to_string()),
                TypedValue::Text(s) => Value::String(s.clone()),
            };
            obj.insert(key, json_val);
        }

        serde_json::to_writer(&mut self.writer, &Value::Object(obj))?;
        self.writer.write_all(b"\n")?;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EngineError> {
        self.writer.flush()?;
        Ok(())
    }
}
