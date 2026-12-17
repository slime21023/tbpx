#![cfg(feature = "xlsx")]

use std::io::{Cursor, Write};

use tbpx::ingest::{format_excel_serial_date, parse_cell_ref, XlsxOptions, XlsxWorkbook};
use tbpx::ir::{CellFlags, RowStream, ValueType};
use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfiler};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn build_test_xlsx(entries: &[(&str, &str)]) -> Vec<u8> {
    let buf = Vec::new();
    let mut zw = ZipWriter::new(Cursor::new(buf));
    let opts = SimpleFileOptions::default();
    for (path, content) in entries {
        zw.start_file(*path, opts).unwrap();
        zw.write_all(content.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

#[test]
fn xlsx_cell_ref_and_serial_date_helpers() {
    assert_eq!(parse_cell_ref("A1"), Some((0, 0)));
    assert_eq!(parse_cell_ref("Z10"), Some((9, 25)));
    assert_eq!(parse_cell_ref("AA1"), Some((0, 26)));
    assert_eq!(parse_cell_ref("AB12"), Some((11, 27)));
    assert_eq!(parse_cell_ref("invalid"), None);

    // 1900 system
    assert_eq!(format_excel_serial_date(1.0, false).as_deref(), Some("1900-01-01"));
    assert_eq!(format_excel_serial_date(59.0, false).as_deref(), Some("1900-02-28"));
    assert_eq!(format_excel_serial_date(61.0, false).as_deref(), Some("1900-03-01"));
    assert_eq!(format_excel_serial_date(45413.0, false).as_deref(), Some("2024-05-01"));
    assert_eq!(
        format_excel_serial_date(45413.625, false).as_deref(),
        Some("2024-05-01T15:00:00")
    );

    // 1904 Mac system
    assert_eq!(format_excel_serial_date(0.0, true).as_deref(), Some("1904-01-01"));
}

#[test]
fn xlsx_two_pass_streaming_with_merges_dates_and_sparse_cells() {
    let workbook_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="銷售報表" sheetId="1" r:id="rId1"/>
    <sheet name="備註" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;

    let rels_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/>
</Relationships>"#;

    let shared_strings_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <si><t>區域</t></si>
  <si><t>Q1</t></si>
  <si><r><t>台</t></r><r><t>北</t></r></si>
  <si><t>日期</t></si>
  <si><t>金額</t></si>
  <si><t>備註頁</t></si>
</sst>"#;

    // Style 0: general, Style 1: built-in date (numFmtId=14), Style 2: custom date (numFmtId=164)
    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="1">
    <numFmt numFmtId="164" formatCode="yyyy/mm/dd"/>
  </numFmts>
  <cellXfs count="3">
    <xf numFmtId="0"/>
    <xf numFmtId="14"/>
    <xf numFmtId="164"/>
  </cellXfs>
</styleSheet>"#;

    // Sheet 1:
    // Row 1: A1="區域", B1="Q1" (merged B1:C1)
    // Row 2: A2="台北" (merged A2:A4), B2=45413 (date style 1), C2=1200.50
    // Row 3: (A3 omitted -> filled from merge A2:A4!), B3=45414 (custom date style 2), C3=850
    // Row 4: (A4 omitted -> filled from merge A2:A4!), B4=45415, C4=#N/A (error)
    // Note: <mergeCells> appears AFTER <sheetData>, requiring Pass 1 scan!
    let sheet1_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="s"><v>0</v></c>
      <c r="B1" t="s"><v>1</v></c>
    </row>
    <row r="2">
      <c r="A2" t="s"><v>2</v></c>
      <c r="B2" s="1"><v>45413</v></c>
      <c r="C2"><v>1200.5</v></c>
    </row>
    <row r="3">
      <c r="B3" s="2"><v>45414</v></c>
      <c r="C3"><v>850</v></c>
    </row>
    <row r="4">
      <c r="B4" s="1"><v>45415</v></c>
      <c r="C4" t="e"><v>#N/A</v></c>
    </row>
  </sheetData>
  <mergeCells count="2">
    <mergeCell ref="B1:C1"/>
    <mergeCell ref="A2:A4"/>
  </mergeCells>
</worksheet>"#;

    // Sheet 2: sparse row jump (r="1" -> r="3") and inline string + boolean
    let sheet2_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="s"><v>5</v></c>
      <c r="C1" t="inlineStr"><is><t>內嵌字串</t></is></c>
    </row>
    <row r="3">
      <c r="A3" t="b"><v>1</v></c>
    </row>
  </sheetData>
</worksheet>"#;

    let bytes = build_test_xlsx(&[
        ("xl/workbook.xml", workbook_xml),
        ("xl/_rels/workbook.xml.rels", rels_xml),
        ("xl/sharedStrings.xml", shared_strings_xml),
        ("xl/styles.xml", styles_xml),
        ("xl/worksheets/sheet1.xml", sheet1_xml),
        ("xl/worksheets/sheet2.xml", sheet2_xml),
    ]);

    let mut wb = XlsxWorkbook::open(Cursor::new(bytes)).unwrap();
    assert_eq!(wb.sheet_names(), vec!["銷售報表", "備註"]);

    // Verify Sheet 1 with two-pass merge expansion + serial date formatting
    {
        let mut sheet = wb
            .open_sheet_by_name("銷售報表", XlsxOptions::default())
            .unwrap();
        let mut rows = Vec::new();
        while let Some(r) = sheet.next_row().unwrap() {
            rows.push(r);
        }

        assert_eq!(rows.len(), 4);

        // Row 0 (Excel row 1): horizontal merge B1:C1
        assert_eq!(
            rows[0].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            vec!["區域", "Q1", "Q1"]
        );
        assert!(!rows[0].cells[1].flags.contains(CellFlags::FROM_MERGED_CELL));
        assert!(rows[0].cells[2].flags.contains(CellFlags::FROM_MERGED_CELL));

        // Row 1 (Excel row 2): rich-text shared string "台北" + serial date 2024-05-01
        assert_eq!(
            rows[1].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            vec!["台北", "2024-05-01", "1200.5"]
        );

        // Row 2 (Excel row 3): vertical merge expanded onto omitted A3!
        assert_eq!(
            rows[2].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            vec!["台北", "2024-05-02", "850"]
        );
        assert!(rows[2].cells[0].flags.contains(CellFlags::FROM_MERGED_CELL));

        // Row 3 (Excel row 4): vertical merge expanded onto omitted A4 + #N/A error cell
        assert_eq!(
            rows[3].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            vec!["台北", "2024-05-03", "#N/A"]
        );
        assert!(rows[3].cells[0].flags.contains(CellFlags::FROM_MERGED_CELL));

        // Feed data rows into TableProfiler to verify end-to-end XLSX -> profile
        let mut profiler =
            TableProfiler::with_headers(["區域", "日期", "金額"], ProfilerOptions::default());
        for r in &rows[1..] {
            profiler.feed_row(r);
        }
        let prof = profiler.finish();
        assert_eq!(prof.columns[0].inference.inferred_type, ValueType::Text);
        assert_eq!(prof.columns[1].inference.inferred_type, ValueType::Date);
        assert_eq!(prof.columns[2].inference.inferred_type, ValueType::Decimal);
        assert_eq!(prof.columns[2].null_count, 1); // #N/A recognized as null
    }

    // Verify Sheet 2: sparse row jump + sparse col jump + inlineStr + bool
    {
        let mut sheet2 = wb.open_sheet_by_index(1, XlsxOptions::default()).unwrap();
        let mut rows = Vec::new();
        while let Some(r) = sheet2.next_row().unwrap() {
            rows.push(r);
        }
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            vec!["備註頁", "", "內嵌字串"]
        );
        assert!(rows[1].is_empty()); // emitted gap row (Excel row 2)
        assert_eq!(rows[2].row_index, 2);
        assert_eq!(rows[2].cells[0].as_str(), "TRUE");
    }
}
