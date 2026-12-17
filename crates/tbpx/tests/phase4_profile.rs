use tbpx::ir::{RawRow, ValueType};
use tbpx::profile::{
    CardinalitySketch, NumericAccumulator, ProfilerOptions, StreamingProfiler, TableProfiler,
    TopKSketch,
};

#[test]
fn table_profiler_commercial_report_eda() {
    let headers = ["交易日期", "區域", "銷售金額", "是否結案", "件數"];
    let mut profiler = TableProfiler::with_headers(headers, ProfilerOptions::default());

    let rows = [
        RawRow::from_strs(0, ["113/05/01", "台北", "NT$ 1,200.50", "是", "10"]),
        RawRow::from_strs(1, ["113/05/02", "台北", "(500.00)", "否", "2"]),
        RawRow::from_strs(2, ["民國113年5月3日", "高雄", "2.5萬", "是", "5"]),
        RawRow::from_strs(3, ["１１３／０５／０４", "台中", "N/A", "無", ""]),
        RawRow::from_strs(4, ["113/05/05", "台北", "NT$ 3,000", "Y", "3"]),
    ];

    for r in &rows {
        profiler.feed_row(r);
    }

    let profile = profiler.finish();
    assert_eq!(profile.row_count, 5);
    assert_eq!(profile.columns.len(), 5);

    // Col 0: Date with ROC dates & fullwidth (all 5 are ROC dates, including fullwidth `１１３／０５／０４`)
    let c0 = &profile.columns[0];
    assert_eq!(c0.inference.inferred_type, ValueType::Date);
    assert_eq!(c0.dirt.roc_dates, 5);
    assert_eq!(c0.dirt.fullwidth_chars, 1);

    // Col 1: Text with CJK & Top-K ("台北" = 3)
    let c1 = &profile.columns[1];
    assert_eq!(c1.inference.inferred_type, ValueType::Text);
    assert_eq!(c1.cardinality.count, 3);
    assert!(c1.cardinality.is_exact);
    assert_eq!(c1.top_k[0].value, "台北");
    assert_eq!(c1.top_k[0].count, 3);

    // Col 2: Decimal with currency, parens, thousands, CJK unit, 1 null ("N/A")
    let c2 = &profile.columns[2];
    assert_eq!(c2.inference.inferred_type, ValueType::Decimal);
    assert_eq!(c2.null_count, 1);
    assert_eq!(c2.non_null_count, 4);
    assert_eq!(c2.dirt.currency_symbols, 2);
    assert_eq!(c2.dirt.accounting_parens, 1);
    assert_eq!(c2.dirt.thousands_sep, 2);
    assert_eq!(c2.dirt.cjk_numeric_units, 1);
    let num = c2.numeric.unwrap();
    assert_eq!(num.count, 4);
    assert!((num.min - (-500.0)).abs() < 1e-9);
    assert!((num.max - 25000.0).abs() < 1e-9);
    assert!((num.sum - 28700.5).abs() < 1e-9);

    // Col 3: Bool ("無" is caught by commercial NullCleaner as null, remaining 4 are bool)
    let c3 = &profile.columns[3];
    assert_eq!(c3.null_count, 1);
    assert_eq!(c3.inference.inferred_type, ValueType::Bool);

    // Col 4: Int (4 integers + 1 empty)
    let c4 = &profile.columns[4];
    assert_eq!(c4.empty_count, 1);
    assert_eq!(c4.null_count, 1);
    assert_eq!(c4.inference.inferred_type, ValueType::Int);
    let q = c4.numeric.unwrap().quantiles.unwrap();
    assert!(q.is_exact);
    assert!((q.p50 - 4.0).abs() < 1e-9); // sorted: [2, 3, 5, 10] -> median 4.0
}

#[test]
fn table_profiler_parallel_merge_matches_single_pass() {
    let rows: Vec<RawRow> = (0..1_000u64)
        .map(|i| {
            let region = match i % 4 {
                0 => "台北",
                1 => "台中",
                2 => "高雄",
                _ => "台南",
            };
            let amount = if i % 10 == 0 {
                "N/A".to_owned()
            } else {
                format!("NT$ {:.2}", (i as f64) * 1.5 - 200.0)
            };
            RawRow::from_strs(i, [region.to_owned(), amount])
        })
        .collect();

    // Single pass
    let mut single = TableProfiler::with_headers(["區域", "金額"], ProfilerOptions::default());
    for r in &rows {
        single.feed_row(r);
    }
    let single_out = single.finish();

    // Split into 2 chunks and merge
    let mut left = TableProfiler::with_headers(["區域", "金額"], ProfilerOptions::default());
    let mut right = TableProfiler::with_headers(["區域", "金額"], ProfilerOptions::default());
    for r in &rows[..400] {
        left.feed_row(r);
    }
    for r in &rows[400..] {
        right.feed_row(r);
    }
    left.merge(right);
    let merged_out = left.finish();

    assert_eq!(single_out.row_count, merged_out.row_count);
    for (s_col, m_col) in single_out.columns.iter().zip(merged_out.columns.iter()) {
        assert_eq!(s_col.total_count, m_col.total_count);
        assert_eq!(s_col.null_count, m_col.null_count);
        assert_eq!(s_col.non_null_count, m_col.non_null_count);
        assert_eq!(s_col.dirt, m_col.dirt);
        assert_eq!(s_col.type_hits, m_col.type_hits);
        assert_eq!(s_col.cardinality, m_col.cardinality);
        // Top-K is exact when distinct items fit within sketch capacity (e.g. categorical column)
        if s_col.cardinality.count <= 80 {
            assert_eq!(s_col.top_k, m_col.top_k);
        }

        if let (Some(sn), Some(mn)) = (s_col.numeric, m_col.numeric) {
            assert_eq!(sn.count, mn.count);
            assert!((sn.min - mn.min).abs() < 1e-9);
            assert!((sn.max - mn.max).abs() < 1e-9);
            assert!((sn.sum - mn.sum).abs() < 1e-6);
            assert!((sn.mean - mn.mean).abs() < 1e-9);
            assert!((sn.variance - mn.variance).abs() < 1e-6);
            assert!((sn.std_dev - mn.std_dev).abs() < 1e-6);
        }
    }
}

#[test]
fn cardinality_hll_promotion_and_merge_accuracy() {
    let mut sk_a = CardinalitySketch::new(1024);
    let mut sk_b = CardinalitySketch::new(1024);

    for i in 0..10_000u64 {
        sk_a.feed(&format!("user_a_{i}"));
    }
    for i in 0..10_000u64 {
        sk_b.feed(&format!("user_b_{i}"));
    }

    let est_a = sk_a.estimate();
    assert!(!est_a.is_exact);
    let err_a = (est_a.count as f64 - 10_000.0).abs() / 10_000.0;
    assert!(err_a < 0.05, "HLL error too large: {est_a:?}");

    sk_a.merge(&sk_b);
    let est_merged = sk_a.estimate();
    assert!(!est_merged.is_exact);
    let err_merged = (est_merged.count as f64 - 20_000.0).abs() / 20_000.0;
    assert!(err_merged < 0.05, "merged HLL error too large: {est_merged:?}");
}

#[test]
fn top_k_and_reservoir_quantiles_under_large_stream() {
    let mut topk = TopKSketch::new(5);
    for i in 0..10_000u64 {
        if i % 5 == 0 {
            topk.feed("待補");
        } else if i % 7 == 0 {
            topk.feed("台北");
        } else {
            topk.feed(&format!("rare_{i}"));
        }
    }
    let top = topk.top_k(2);
    assert_eq!(top[0].value, "待補");
    assert_eq!(top[1].value, "台北");

    let mut num = NumericAccumulator::new(1024);
    for i in 1..=10_000u64 {
        num.feed(i as f64);
    }
    let stats = num.finish().unwrap();
    let q = stats.quantiles.unwrap();
    assert!(!q.is_exact);
    assert!((q.p50 - 5000.0).abs() < 400.0, "p50={}", q.p50);
    assert!((q.p95 - 9500.0).abs() < 400.0, "p95={}", q.p95);
}
