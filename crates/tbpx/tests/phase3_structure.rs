use tbpx::ir::{CellFlags, RawRow, RowStream};
use tbpx::structure::{
    align_row_width, flatten_multi_headers, horizontal_fill_row, normalize_header_names,
    HeaderNormOptions, SummaryRowDetector, TrailingWindow, WidthAlignMode,
};

#[cfg(feature = "csv")]
#[test]
fn end_to_end_dirty_commercial_report_normalization() {
    use std::io::Cursor;
    use tbpx::ingest::{CsvOptions, CsvReader};
    use tbpx::structure::{
        detect_header_row, is_empty_row, ForwardFiller, LookaheadWindow, RowFilterStream,
    };

    let dirty_report = concat!(
        "2024年度 台灣區銷售明細報表\n",
        "製表日期：113/05/15\n",
        "\n",
        "區域,日期,品項,金額\n",
        "台北,113/05/01,筆電,\"NT$ 32,000\"\n",
        ",113/05/02,滑鼠,850\n",
        "小計 (台北),,,\"NT$ 32,850\"\n",
        "\n",
        "高雄,113/05/03,鍵盤,2100,多餘欄位\n",
        "合 計,,,\"NT$ 34,950\"\n",
    );

    let reader = CsvReader::new(Cursor::new(dirty_report), CsvOptions::default()).unwrap();
    let mut window = LookaheadWindow::fill(reader, 10).unwrap();

    // 1. Detect header row automatically inside the lookahead window
    let header_cand = detect_header_row(window.peek_rows()).unwrap();
    assert_eq!(header_cand.row_offset, 3);
    assert_eq!(header_cand.row_index, 3);

    let raw_header: Vec<String> = window.peek_rows()[header_cand.row_offset]
        .cells
        .iter()
        .map(|c| c.as_str().to_owned())
        .collect();
    let headers = normalize_header_names(&raw_header, &HeaderNormOptions::default());
    assert_eq!(headers, vec!["區域", "日期", "品項", "金額"]);

    // 2. Skip preamble + header row and stream body rows
    window.skip_rows(header_cand.row_offset + 1).unwrap();

    // 3. Filter empty rows and summary/subtotal rows
    let summary_det = SummaryRowDetector::default();
    let mut filtered = RowFilterStream::new(window, |row| {
        !is_empty_row(row) && !summary_det.is_summary_row(row)
    });

    // 4. Align column width + forward-fill column 0 (區域)
    let mut ffill = ForwardFiller::new([0]);
    let mut clean_rows = Vec::new();
    let mut row = RawRow::default();
    while filtered.read_row_into(&mut row).unwrap() {
        let align = align_row_width(&mut row, headers.len(), WidthAlignMode::PadAndTruncate);
        if row.row_index == 8 {
            assert!(align.was_ragged());
            assert_eq!(align.truncated_count, 1);
        }
        ffill.apply(&mut row);
        clean_rows.push(row.clone());
    }

    assert_eq!(clean_rows.len(), 3);
    assert_eq!(clean_rows[0].cells[0].as_str(), "台北");
    assert_eq!(clean_rows[1].cells[0].as_str(), "台北");
    assert!(clean_rows[1].cells[0].flags.contains(CellFlags::WAS_FILLED));
    assert_eq!(clean_rows[2].cells[0].as_str(), "高雄");
    assert_eq!(clean_rows[2].len(), 4);
}

#[test]
fn multi_header_flattening_and_name_normalization() {
    // Parent row has horizontal merged headers ("Q1" spans 2 cols, "Q2" spans 2 cols)
    let r0 = RawRow::from_strs(0, ["品項", "Q1", "", "Q2", ""]);
    let r1 = RawRow::from_strs(1, ["品項", "營收", "成本", "營收", "成本"]);

    let flat = flatten_multi_headers(&[&r0, &r1], "_");
    assert_eq!(flat, vec!["品項", "Q1_營收", "Q1_成本", "Q2_營收", "Q2_成本"]);

    // Normalize with full-width, empty names, and duplicates
    let messy = ["　金額 ", "", "金額", "金額_2", "金額", "Ｎｏ．"];
    let norm = normalize_header_names(&messy, &HeaderNormOptions::default());
    assert_eq!(norm, vec!["金額", "col_2", "金額_2", "金額_2_2", "金額_3", "No."]);
}

#[test]
fn summary_row_detector_precision() {
    let det = SummaryRowDetector::default().with_extra_keywords(["期末餘額"]);

    for text in [
        "合計",
        "合 計",
        "總計：",
        "小計 (北區)",
        "Grand Total:",
        "Total",
        "期末餘額",
    ] {
        let row = RawRow::from_strs(0, [text, "1000"]);
        assert!(det.is_summary_row(&row), "expected summary for {text:?}");
    }

    // Should NOT falsely match normal column/product names containing "total" or "sum"
    for text in ["total_cost", "summary_report", "產品合計說明書"] {
        let row = RawRow::from_strs(0, [text, "1000"]);
        assert!(
            !det.is_summary_row(&row),
            "did not expect summary for {text:?}"
        );
    }
}

#[test]
fn trailing_window_separates_body_and_footer() {
    struct VecStream(std::vec::IntoIter<RawRow>);
    impl RowStream for VecStream {
        type Error = ();
        fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error> {
            Ok(self.0.next())
        }
    }

    let rows: Vec<RawRow> = (0..6u64)
        .map(|i| RawRow::from_strs(i, [format!("row_{i}")]))
        .collect();
    let mut tw = TrailingWindow::new(VecStream(rows.into_iter()), 2);

    let mut body = Vec::new();
    while let Some(r) = tw.next_body_row().unwrap() {
        body.push(r.row_index);
    }
    let trailing: Vec<u64> = tw.into_trailing_rows().into_iter().map(|r| r.row_index).collect();

    assert_eq!(body, vec![0, 1, 2, 3]);
    assert_eq!(trailing, vec![4, 5]);
}

#[test]
fn horizontal_fill_and_width_alignment_modes() {
    let mut row = RawRow::from_strs(0, ["北區", "", "", "南區", ""]);
    let filled = horizontal_fill_row(&mut row);
    assert_eq!(filled, 3);
    assert_eq!(
        row.cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec!["北區", "北區", "北區", "南區", "南區"]
    );
    assert!(row.cells[1].flags.contains(CellFlags::WAS_FILLED));

    let pad_res = align_row_width(&mut row, 7, WidthAlignMode::PadOnly);
    assert_eq!(pad_res.padded_count, 2);
    assert_eq!(row.len(), 7);

    let trunc_res = align_row_width(&mut row, 3, WidthAlignMode::TruncateOnly);
    assert_eq!(trunc_res.truncated_count, 4);
    assert_eq!(row.len(), 3);
}
