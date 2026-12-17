use std::io::{Cursor, Write};

use tbpx::ingest::{CsvOptions, CsvReader};
use tbpx::ir::TypedValue;
use tbpx_engine::{
    dry_run_file, execute_stream, inspect_file, plan_from_inspect, ColumnConstraints, ColumnSpec,
    CompiledSpec, EngineError, ErrorPolicy, InspectOptions, JsonlQuarantineWriter, OutputFormat,
    QualityGateSpec, QuarantineRecord, RowSink, Spec, SpecValueType, StructureSpec,
};

#[derive(Default)]
struct CollectSink {
    rows: Vec<Vec<TypedValue>>,
}

impl RowSink for CollectSink {
    fn write_row(&mut self, values: &[TypedValue]) -> Result<(), EngineError> {
        self.rows.push(values.to_vec());
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
}

#[test]
fn spec_json_schema_is_valid_and_contains_core_fields() {
    let schema = Spec::json_schema();
    assert_eq!(schema["title"], "Spec");
    assert!(schema["properties"]["columns"].is_object());
    assert!(schema["properties"]["quality_gate"].is_object());
}

#[test]
fn inspect_plan_and_dry_run_end_to_end() {
    let mut tmp = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    write!(
        tmp,
        "2024 商業銷售報表\n\n\
         交易日期,區域,銷售金額,是否結案\n\
         113/05/01,台北,\"NT$ 1,200.50\",是\n\
         113/05/02,高雄,(500.00),否\n\
         合計,,\"NT$ 700.50\",\n"
    )
    .unwrap();

    let inspect = inspect_file(tmp.path(), &InspectOptions::default()).unwrap();
    assert_eq!(inspect.format, "csv");
    assert_eq!(inspect.suggested_header_row, Some(2));
    assert_eq!(
        inspect.suggested_headers,
        vec!["交易日期", "區域", "銷售金額", "是否結案"]
    );

    let spec = plan_from_inspect(&inspect, OutputFormat::Parquet);
    assert_eq!(spec.output.format, OutputFormat::Parquet);
    assert_eq!(spec.columns.len(), 4);
    assert_eq!(spec.columns[0].target_type, SpecValueType::Date);
    assert_eq!(spec.columns[2].target_type, SpecValueType::Decimal);
    assert_eq!(spec.columns[3].target_type, SpecValueType::Bool);

    let report = dry_run_file(tmp.path(), &spec, None).unwrap();
    assert!(report.dry_run);
    assert_eq!(report.rows_emitted, 2);
    assert_eq!(report.rows_quarantined, 0);
    assert_eq!(report.rows_skipped_summary, 1);
    assert_eq!(report.error_rate, 0.0);
}

#[test]
fn constraints_quarantine_and_quality_gate() {
    let csv = "\
tax_id,region,amount
22099131,台北,1500
BAD_ID,台北,2000
04541302,新竹,500
12345678,高雄,-10
87654321,台中,3000
";

    let spec = Spec {
        structure: StructureSpec {
            header_row: Some(0),
            ..StructureSpec::default()
        },
        columns: vec![
            ColumnSpec {
                name: "tax_id".into(),
                target_type: SpecValueType::Text,
                constraints: ColumnConstraints {
                    not_null: true,
                    regex: Some(r"^\d{8}$".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            ColumnSpec {
                name: "region".into(),
                target_type: SpecValueType::Text,
                constraints: ColumnConstraints {
                    allowed_values: Some(vec!["台北".into(), "台中".into(), "高雄".into()]),
                    ..Default::default()
                },
                ..Default::default()
            },
            ColumnSpec {
                name: "amount".into(),
                target_type: SpecValueType::Decimal,
                constraints: ColumnConstraints {
                    not_null: true,
                    min: Some(0.0),
                    ..Default::default()
                },
                ..Default::default()
            },
        ],
        on_error: ErrorPolicy::QuarantineRow,
        ..Spec::default()
    };

    let compiled = CompiledSpec::compile(&spec).unwrap();
    let reader = CsvReader::new(Cursor::new(csv), CsvOptions::default()).unwrap();
    let mut sink = CollectSink::default();
    let mut q_buf = Vec::new();
    let mut quarantine = JsonlQuarantineWriter::new(&mut q_buf);

    let report = execute_stream(reader, &compiled, None, false, &mut sink, &mut quarantine).unwrap();
    drop(quarantine);

    // 2 valid rows (row 1 and row 5), 3 quarantined rows (regex, allowed_values, min)
    assert_eq!(report.rows_emitted, 2);
    assert_eq!(report.rows_quarantined, 3);
    assert_eq!(sink.rows.len(), 2);
    assert_eq!(report.columns[0].constraint_violation_count, 1);
    assert_eq!(report.columns[1].constraint_violation_count, 1);
    assert_eq!(report.columns[2].constraint_violation_count, 1);

    let q_text = String::from_utf8(q_buf).unwrap();
    let q_records: Vec<QuarantineRecord> = q_text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(q_records.len(), 3);
    assert_eq!(q_records[0].violations[0].kind, "constraint:regex_mismatch");
    assert_eq!(
        q_records[1].violations[0].kind,
        "constraint:not_in_allowed_values"
    );
    assert_eq!(q_records[2].violations[0].kind, "constraint:below_min");

    // Verify quality_gate max_error_rate triggers exit code 3
    let mut strict_spec = spec.clone();
    strict_spec.quality_gate = QualityGateSpec {
        max_error_rate: Some(0.1),
        max_quarantined_rows: None,
    };
    let strict_compiled = CompiledSpec::compile(&strict_spec).unwrap();
    let reader2 = CsvReader::new(Cursor::new(csv), CsvOptions::default()).unwrap();
    let err = execute_stream(
        reader2,
        &strict_compiled,
        None,
        true,
        &mut CollectSink::default(),
        &mut tbpx_engine::NoopQuarantineSink,
    )
    .unwrap_err();
    assert_eq!(err.code(), "QUALITY_GATE_FAILED");
    assert_eq!(err.exit_code(), 3);
}

#[test]
fn invalid_regex_in_spec_fails_fast_with_exit_code_1() {
    let spec = Spec {
        columns: vec![ColumnSpec {
            name: "code".into(),
            constraints: ColumnConstraints {
                regex: Some("[unclosed".into()),
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Spec::default()
    };

    let err = CompiledSpec::compile(&spec).unwrap_err();
    assert_eq!(err.code(), "INVALID_SPEC");
    assert_eq!(err.exit_code(), 1);
}
