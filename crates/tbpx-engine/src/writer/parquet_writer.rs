use std::io::Write;
use std::sync::Arc;

use arrow_array::builder::{
    BooleanBuilder, Date32Builder, Decimal128Builder, Float64Builder, Int64Builder, StringBuilder,
    TimestampMicrosecondBuilder,
};
use arrow_array::{ArrayRef, RecordBatch};
use arrow_schema::{DataType, Field, Schema, TimeUnit};
use parquet::arrow::ArrowWriter;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;
use tbpx::ir::{Decimal, SimpleDate, SimpleDateTime, TypedValue};

use crate::error::EngineError;
use crate::executor::{CompiledColumn, RowSink};
use crate::spec::SpecValueType;

enum ColumnBuilder {
    Bool(BooleanBuilder),
    Int(Int64Builder),
    Float(Float64Builder),
    Decimal {
        builder: Decimal128Builder,
        scale: u8,
    },
    Date(Date32Builder),
    DateTime(TimestampMicrosecondBuilder),
    Text(StringBuilder),
}

impl ColumnBuilder {
    fn new(col: &CompiledColumn, cap: usize) -> (Field, Self) {
        match col.target_type {
            SpecValueType::Bool => (
                Field::new(&col.name, DataType::Boolean, true),
                Self::Bool(BooleanBuilder::with_capacity(cap)),
            ),
            SpecValueType::Int => (
                Field::new(&col.name, DataType::Int64, true),
                Self::Int(Int64Builder::with_capacity(cap)),
            ),
            SpecValueType::Float => (
                Field::new(&col.name, DataType::Float64, true),
                Self::Float(Float64Builder::with_capacity(cap)),
            ),
            SpecValueType::Decimal => {
                let scale = col.decimal_scale.min(28);
                let dt = DataType::Decimal128(38, scale as i8);
                let builder = Decimal128Builder::with_capacity(cap)
                    .with_data_type(dt.clone());
                (
                    Field::new(&col.name, dt, true),
                    Self::Decimal { builder, scale },
                )
            }
            SpecValueType::Date => (
                Field::new(&col.name, DataType::Date32, true),
                Self::Date(Date32Builder::with_capacity(cap)),
            ),
            SpecValueType::DateTime => (
                Field::new(
                    &col.name,
                    DataType::Timestamp(TimeUnit::Microsecond, None),
                    true,
                ),
                Self::DateTime(TimestampMicrosecondBuilder::with_capacity(cap)),
            ),
            SpecValueType::Text | SpecValueType::Null => (
                Field::new(&col.name, DataType::Utf8, true),
                Self::Text(StringBuilder::with_capacity(cap, cap * 16)),
            ),
        }
    }

    fn append(&mut self, val: &TypedValue) {
        match (self, val) {
            (Self::Bool(b), TypedValue::Bool(v)) => b.append_value(*v),
            (Self::Bool(b), _) => b.append_null(),

            (Self::Int(b), TypedValue::Int(v)) => b.append_value(*v),
            (Self::Int(b), _) => b.append_null(),

            (Self::Float(b), TypedValue::Float(v)) if v.is_finite() => b.append_value(*v),
            (Self::Float(b), TypedValue::Int(v)) => b.append_value(*v as f64),
            (Self::Float(b), _) => b.append_null(),

            (Self::Decimal { builder, scale }, TypedValue::Decimal(d)) => {
                match decimal_to_i128_scaled(*d, *scale) {
                    Some(scaled) => builder.append_value(scaled),
                    None => builder.append_null(),
                }
            }
            (Self::Decimal { builder, .. }, _) => builder.append_null(),

            (Self::Date(b), TypedValue::Date(d)) => b.append_value(days_since_unix_epoch(*d)),
            (Self::Date(b), _) => b.append_null(),

            (Self::DateTime(b), TypedValue::DateTime(dt)) => {
                b.append_value(micros_since_unix_epoch(*dt))
            }
            (Self::DateTime(b), _) => b.append_null(),

            (Self::Text(b), TypedValue::Null) => b.append_null(),
            (Self::Text(b), TypedValue::Text(s)) => b.append_value(s),
            (Self::Text(b), TypedValue::Bool(v)) => {
                b.append_value(if *v { "true" } else { "false" })
            }
            (Self::Text(b), TypedValue::Int(v)) => b.append_value(v.to_string()),
            (Self::Text(b), TypedValue::Float(v)) => b.append_value(v.to_string()),
            (Self::Text(b), TypedValue::Decimal(v)) => b.append_value(v.to_string()),
            (Self::Text(b), TypedValue::Date(v)) => b.append_value(v.to_string()),
            (Self::Text(b), TypedValue::DateTime(v)) => b.append_value(v.to_string()),
        }
    }

    fn finish_chunk(&mut self) -> ArrayRef {
        match self {
            Self::Bool(b) => Arc::new(b.finish()),
            Self::Int(b) => Arc::new(b.finish()),
            Self::Float(b) => Arc::new(b.finish()),
            Self::Decimal { builder, .. } => Arc::new(builder.finish()),
            Self::Date(b) => Arc::new(b.finish()),
            Self::DateTime(b) => Arc::new(b.finish()),
            Self::Text(b) => Arc::new(b.finish()),
        }
    }
}

/// Bounded-memory streaming Parquet writer flushing `RecordBatch`es every `batch_size` rows.
pub struct ParquetRowSink<W: Write + Send> {
    schema: Arc<Schema>,
    writer: Option<ArrowWriter<W>>,
    builders: Vec<ColumnBuilder>,
    batch_size: usize,
    buffered_rows: usize,
}

impl<W: Write + Send> ParquetRowSink<W> {
    pub fn new(
        inner: W,
        columns: &[CompiledColumn],
        batch_size: usize,
    ) -> Result<Self, EngineError> {
        let batch_size = batch_size.max(1);
        let mut fields = Vec::with_capacity(columns.len());
        let mut builders = Vec::with_capacity(columns.len());

        for col in columns {
            let (field, builder) = ColumnBuilder::new(col, batch_size.min(4096));
            fields.push(field);
            builders.push(builder);
        }

        let schema = Arc::new(Schema::new(fields));
        let props = WriterProperties::builder()
            .set_compression(Compression::SNAPPY)
            .build();
        let writer = ArrowWriter::try_new(inner, schema.clone(), Some(props))
            .map_err(|e| EngineError::Serialization(format!("failed to create parquet writer: {e}")))?;

        Ok(Self {
            schema,
            writer: Some(writer),
            builders,
            batch_size,
            buffered_rows: 0,
        })
    }

    fn flush_batch(&mut self) -> Result<(), EngineError> {
        if self.buffered_rows == 0 {
            return Ok(());
        }
        let arrays: Vec<ArrayRef> = self
            .builders
            .iter_mut()
            .map(ColumnBuilder::finish_chunk)
            .collect();
        let batch = RecordBatch::try_new(self.schema.clone(), arrays)
            .map_err(|e| EngineError::Serialization(format!("arrow batch build error: {e}")))?;

        if let Some(ref mut writer) = self.writer {
            writer
                .write(&batch)
                .map_err(|e| EngineError::Serialization(format!("parquet write error: {e}")))?;
        }
        self.buffered_rows = 0;
        Ok(())
    }
}

impl<W: Write + Send> RowSink for ParquetRowSink<W> {
    fn write_row(&mut self, values: &[TypedValue]) -> Result<(), EngineError> {
        for (idx, builder) in self.builders.iter_mut().enumerate() {
            let val = values.get(idx).unwrap_or(&TypedValue::Null);
            builder.append(val);
        }
        self.buffered_rows += 1;
        if self.buffered_rows >= self.batch_size {
            self.flush_batch()?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EngineError> {
        self.flush_batch()?;
        if let Some(writer) = self.writer.take() {
            writer
                .close()
                .map_err(|e| EngineError::Serialization(format!("parquet close error: {e}")))?;
        }
        Ok(())
    }
}

/// Rescale a `rust_decimal::Decimal` into an `i128` at `target_scale` for Arrow `Decimal128(38, target_scale)`.
fn decimal_to_i128_scaled(d: Decimal, target_scale: u8) -> Option<i128> {
    let target = u32::from(target_scale);
    let adjusted = if d.scale() > target {
        d.round_dp(target)
    } else {
        d
    };
    let diff = target.checked_sub(adjusted.scale())?;
    let factor = 10_i128.checked_pow(diff)?;
    adjusted.mantissa().checked_mul(factor)
}

/// Howard Hinnant's exact O(1) Gregorian date to Unix epoch days (`1970-01-01 = 0`).
fn days_since_unix_epoch(d: SimpleDate) -> i32 {
    let y = i64::from(d.year) - if d.month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(d.month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(d.day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    days as i32
}

fn micros_since_unix_epoch(dt: SimpleDateTime) -> i64 {
    let days = i64::from(days_since_unix_epoch(dt.date));
    let secs = days * 86_400
        + i64::from(dt.hour) * 3_600
        + i64::from(dt.minute) * 60
        + i64::from(dt.second);
    secs * 1_000_000 + i64::from(dt.nanosecond / 1_000)
}
