use std::fs::File;
use std::io::Write;

use arrow_array::{Array, BooleanArray, Date32Array, Decimal128Array, Int64Array, StringArray};
use arrow_schema::DataType;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use tbpx_engine::{
    run_file, ColumnConstraints, ColumnSpec, ErrorPolicy, OutputFormat, OutputSpec,
    QuarantineRecord, Spec, SpecValueType, StructureSpec,
};

fn sample_spec(format: OutputFormat) -> Spec {
    Spec {
        structure: StructureSpec {
            header_row: Some(0),
            ..StructureSpec::default()
        },
        columns: vec![
            ColumnSpec {
                name: "date".into(),
                target_type: SpecValueType::Date,
                constraints: ColumnConstraints {
                    not_null: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ColumnSpec {
                name: "region".into(),
                target_type: SpecValueType::Text,
                ..Default::default()
            },
            ColumnSpec {
                name: "amount".into(),
                target_type: SpecValueType::Decimal,
                decimal_scale: Some(2),
                ..Default::default()
            },
            ColumnSpec {
                name: "qty".into(),
                target_type: SpecValueType::Int,
                ..Default::default()
            },
            ColumnSpec {
                name: "closed".into(),
                target_type: SpecValueType::Bool,
                ..Default::default()
            },
        ],
        on_error: ErrorPolicy::QuarantineRow,
        output: OutputSpec {
            format,
            batch_size: 2, // force multiple Parquet RowGroups
        },
        ..Spec::default()
    }
}

fn write_sample_csv() -> tempfile::NamedTempFile {
    let mut f = tempfile::Builder::new().suffix(".csv").tempfile().unwrap();
    write!(
        f,
        "date,region,amount,qty,closed\n\
         113/05/01,台北,\"NT$ 1,250.50\",10,是\n\
         113/05/02,高雄,(300.25),2,否\n\
         BAD_DATE,台中,100,1,是\n\
         113/05/03,台中,2.5萬,5,Y\n\
         合計,,,18,\n"
    )
    .unwrap();
    f
}

#[test]
fn run_file_outputs_clean_csv_quarantine_and_report() {
    let input = write_sample_csv();
    let dir = tempfile::tempdir().unwrap();
    let out_csv = dir.path().join("clean.csv");
    let q_path = dir.path().join("quarantine.jsonl");
    let r_path = dir.path().join("report.json");

    let report = run_file(
        input.path(),
        &sample_spec(OutputFormat::Csv),
        &out_csv,
        Some(&q_path),
        Some(&r_path),
    )
    .unwrap();

    assert_eq!(report.rows_emitted, 3);
    assert_eq!(report.rows_quarantined, 1);
    assert_eq!(report.rows_skipped_summary, 1);

    let csv_text = std::fs::read_to_string(&out_csv).unwrap();
    let lines: Vec<&str> = csv_text.lines().collect();
    assert_eq!(lines[0], "date,region,amount,qty,closed");
    assert_eq!(lines[1], "2024-05-01,台北,1250.5,10,true");
    assert_eq!(lines[2], "2024-05-02,高雄,-300.25,2,false");
    assert_eq!(lines[3], "2024-05-03,台中,25000,5,true");

    let q_text = std::fs::read_to_string(&q_path).unwrap();
    let q_recs: Vec<QuarantineRecord> = q_text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(q_recs.len(), 1);
    assert_eq!(q_recs[0].row_index, 3);

    let report_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&r_path).unwrap()).unwrap();
    assert_eq!(report_json["rows_emitted"], 3);
}

#[test]
fn run_file_outputs_clean_jsonl() {
    let input = write_sample_csv();
    let dir = tempfile::tempdir().unwrap();
    let out_jsonl = dir.path().join("clean.jsonl");

    let report = run_file(
        input.path(),
        &sample_spec(OutputFormat::Jsonl),
        &out_jsonl,
        None,
        None,
    )
    .unwrap();
    assert_eq!(report.rows_emitted, 3);

    let text = std::fs::read_to_string(&out_jsonl).unwrap();
    let rows: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["date"], "2024-05-01");
    assert_eq!(rows[0]["amount"], "1250.5");
    assert_eq!(rows[0]["qty"], 10);
    assert_eq!(rows[0]["closed"], true);
    assert_eq!(rows[1]["amount"], "-300.25");
}

#[test]
fn run_file_outputs_typed_parquet_and_reads_back_accurately() {
    let input = write_sample_csv();
    let dir = tempfile::tempdir().unwrap();
    let out_parquet = dir.path().join("clean.parquet");

    let report = run_file(
        input.path(),
        &sample_spec(OutputFormat::Parquet),
        &out_parquet,
        None,
        None,
    )
    .unwrap();
    assert_eq!(report.rows_emitted, 3);

    // Read back Parquet using Arrow reader and verify schema & values
    let file = File::open(&out_parquet).unwrap();
    let builder = ParquetRecordBatchReaderBuilder::try_new(file).unwrap();
    let schema = builder.schema().clone();

    assert_eq!(schema.field(0).data_type(), &DataType::Date32);
    assert_eq!(schema.field(1).data_type(), &DataType::Utf8);
    assert_eq!(schema.field(2).data_type(), &DataType::Decimal128(38, 2));
    assert_eq!(schema.field(3).data_type(), &DataType::Int64);
    assert_eq!(schema.field(4).data_type(), &DataType::Boolean);

    let reader = builder.build().unwrap();
    let mut dates = Vec::new();
    let mut regions = Vec::new();
    let mut amounts = Vec::new();
    let mut qtys = Vec::new();
    let mut closed = Vec::new();

    for batch in reader {
        let batch = batch.unwrap();
        let d_arr = batch.column(0).as_any().downcast_ref::<Date32Array>().unwrap();
        let r_arr = batch.column(1).as_any().downcast_ref::<StringArray>().unwrap();
        let a_arr = batch
            .column(2)
            .as_any()
            .downcast_ref::<Decimal128Array>()
            .unwrap();
        let q_arr = batch.column(3).as_any().downcast_ref::<Int64Array>().unwrap();
        let c_arr = batch
            .column(4)
            .as_any()
            .downcast_ref::<BooleanArray>()
            .unwrap();

        for i in 0..batch.num_rows() {
            assert!(!d_arr.is_null(i));
            dates.push(d_arr.value(i));
            regions.push(r_arr.value(i).to_owned());
            amounts.push(a_arr.value(i));
            qtys.push(q_arr.value(i));
            closed.push(c_arr.value(i));
        }
    }

    // 2024-05-01 = 19844 days since 1970-01-01
    assert_eq!(dates, vec![19844, 19845, 19846]);
    assert_eq!(regions, vec!["台北", "高雄", "台中"]);
    // Decimal128(38, 2): 1250.50 -> 125050, -300.25 -> -30025, 25000.00 -> 2500000
    assert_eq!(amounts, vec![125_050, -30_025, 2_500_000]);
    assert_eq!(qtys, vec![10, 2, 5]);
    assert_eq!(closed, vec![true, false, true]);
}
