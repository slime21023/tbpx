use std::io::Write;
use std::process::Command;

use serde_json::Value;

fn tbpx_bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tbpx"))
}

#[test]
fn agent_workflow_schema_inspect_plan_dry_run_and_run_parquet() {
    let dir = tempfile::tempdir().unwrap();
    let input_csv = dir.path().join("report.csv");
    let spec_path = dir.path().join("spec.json");
    let out_parquet = dir.path().join("clean.parquet");
    let q_path = dir.path().join("quarantine.jsonl");
    let r_path = dir.path().join("report.json");

    {
        let mut f = std::fs::File::create(&input_csv).unwrap();
        write!(
            f,
            "2024 Sales Report\n\n\
             date,region,amount,closed\n\
             113/05/01,台北,\"NT$ 1,250.50\",是\n\
             113/05/02,高雄,(300.25),否\n\
             113/05/03,台中,2.5萬,Y\n\
             合計,,\"NT$ 25,950.25\",\n"
        )
        .unwrap();
    }

    // 1. `tbpx schema`
    let schema_out = tbpx_bin().arg("schema").output().unwrap();
    assert!(schema_out.status.success());
    let schema_json: Value = serde_json::from_slice(&schema_out.stdout).unwrap();
    assert_eq!(schema_json["ok"], true);
    assert_eq!(schema_json["command"], "schema");
    assert_eq!(schema_json["data"]["title"], "Spec");

    // 2. `tbpx inspect`
    let inspect_out = tbpx_bin()
        .args(["inspect", input_csv.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(inspect_out.status.success());
    let inspect_json: Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
    assert_eq!(inspect_json["ok"], true);
    assert_eq!(inspect_json["data"]["suggested_header_row"], 2);

    // 3. `tbpx plan --output-format parquet --out spec.json`
    let plan_out = tbpx_bin()
        .args([
            "plan",
            input_csv.to_str().unwrap(),
            "--output-format",
            "parquet",
            "--out",
            spec_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(plan_out.status.success());
    assert!(spec_path.exists());

    // 4. `tbpx dry-run`
    let dry_out = tbpx_bin()
        .args([
            "dry-run",
            input_csv.to_str().unwrap(),
            "--spec",
            spec_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(dry_out.status.success());
    let dry_json: Value = serde_json::from_slice(&dry_out.stdout).unwrap();
    assert_eq!(dry_json["ok"], true);
    assert_eq!(dry_json["data"]["dry_run"], true);
    assert_eq!(dry_json["data"]["rows_emitted"], 3);
    assert_eq!(dry_json["data"]["rows_skipped_summary"], 1);

    // 5. `tbpx run` -> Parquet + Quarantine + Report
    let run_out = tbpx_bin()
        .args([
            "run",
            input_csv.to_str().unwrap(),
            "--spec",
            spec_path.to_str().unwrap(),
            "--out",
            out_parquet.to_str().unwrap(),
            "--quarantine",
            q_path.to_str().unwrap(),
            "--report",
            r_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(run_out.status.success());
    let run_json: Value = serde_json::from_slice(&run_out.stdout).unwrap();
    assert_eq!(run_json["ok"], true);
    assert_eq!(run_json["data"]["report"]["rows_emitted"], 3);
    assert!(out_parquet.exists());
    assert!(q_path.exists());
    assert!(r_path.exists());
}

#[test]
fn cli_exit_codes_for_invalid_spec_and_quality_gate() {
    let dir = tempfile::tempdir().unwrap();
    let input_csv = dir.path().join("bad.csv");
    std::fs::write(&input_csv, "id,amount\n1,100\n2,NOT_A_NUM\n").unwrap();

    // Exit code 1: invalid spec JSON
    let bad_spec = dir.path().join("bad_spec.json");
    std::fs::write(&bad_spec, "{not valid json").unwrap();
    let out1 = tbpx_bin()
        .args([
            "dry-run",
            input_csv.to_str().unwrap(),
            "--spec",
            bad_spec.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out1.status.code(), Some(1));
    let j1: Value = serde_json::from_slice(&out1.stdout).unwrap();
    assert_eq!(j1["ok"], false);
    assert_eq!(j1["error"]["code"], "INVALID_SPEC");

    // Exit code 3: quality_gate max_error_rate exceeded
    let strict_spec = dir.path().join("strict_spec.json");
    std::fs::write(
        &strict_spec,
        r#"{
          "schema_version": "1",
          "structure": { "header_row": 0 },
          "columns": [
            { "name": "id", "target_type": "int" },
            { "name": "amount", "target_type": "decimal" }
          ],
          "on_error": "quarantine_row",
          "quality_gate": { "max_error_rate": 0.0 }
        }"#,
    )
    .unwrap();
    let out3 = tbpx_bin()
        .args([
            "dry-run",
            input_csv.to_str().unwrap(),
            "--spec",
            strict_spec.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(out3.status.code(), Some(3));
    let j3: Value = serde_json::from_slice(&out3.stdout).unwrap();
    assert_eq!(j3["ok"], false);
    assert_eq!(j3["error"]["code"], "QUALITY_GATE_FAILED");
}
