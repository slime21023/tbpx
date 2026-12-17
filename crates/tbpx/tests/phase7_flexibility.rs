use std::str::FromStr;

use tbpx::ir::{
    Decimal, ParseFailReason, ParseOutcome, RawRow, RowStream, RowStreamExt, SimpleDate,
    TypedValue, ValueType,
};
use tbpx::parse::{
    parse_as, parse_bool_with_options, parse_decimal, BoolParseOptions, CellParser,
    NumberParseOptions, ParseConfig, TypedCellParser,
};
use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfiler};
use tbpx::structure::{align_row_width, is_empty_row, WidthAlignMode};

/// Example custom domain parser (Taiwan 8-digit company tax ID / 統一編號).
struct TwTaxIdParser;

impl CellParser for TwTaxIdParser {
    fn parse(&self, input: &str) -> ParseOutcome<TypedValue> {
        let s = input.trim();
        if s.is_empty() {
            return ParseOutcome::Null;
        }
        if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
            ParseOutcome::Parsed(TypedValue::Text(s.to_owned()))
        } else {
            ParseOutcome::Failed {
                raw: input.to_owned(),
                reason: ParseFailReason::UnsupportedFormat,
            }
        }
    }
}

#[test]
fn extensible_number_and_bool_options_with_schema_parsers() {
    // 1. Custom currency & units
    let num_opts = NumberParseOptions::commercial()
        .with_extra_currency_prefixes(["SGD", "台幣(仟)"])
        .with_extra_units([("仟元", 1_000), ("K", 1_000), ("M", 1_000_000)]);

    assert_eq!(
        parse_decimal("SGD 12.5K", &num_opts),
        ParseOutcome::Parsed(Decimal::from_str("12500").unwrap())
    );
    assert_eq!(
        parse_decimal("35仟元", &num_opts),
        ParseOutcome::Parsed(Decimal::from_str("35000").unwrap())
    );
    assert_eq!(
        parse_decimal("(2.5M)", &num_opts),
        ParseOutcome::Parsed(Decimal::from_str("-2500000").unwrap())
    );

    // 2. Custom domain boolean tokens
    let bool_opts = BoolParseOptions::commercial()
        .with_extra_true(["已核准", "啟用"])
        .with_extra_false(["退件", "停用"]);

    assert_eq!(
        parse_bool_with_options("已核准", &bool_opts),
        ParseOutcome::Parsed(true)
    );
    assert_eq!(
        parse_bool_with_options("退件", &bool_opts),
        ParseOutcome::Parsed(false)
    );

    // 3. Schema-driven heterogeneous `Vec<Box<dyn CellParser>>`
    let cfg = ParseConfig {
        number: num_opts,
        bool_opts,
        ..ParseConfig::default()
    };
    let schema: Vec<Box<dyn CellParser>> = vec![
        Box::new(TwTaxIdParser),
        Box::new(TypedCellParser::new(ValueType::Date, cfg.clone())),
        Box::new(TypedCellParser::new(ValueType::Decimal, cfg.clone())),
        Box::new(TypedCellParser::new(ValueType::Bool, cfg.clone())),
    ];

    let row = ["22099131", "113/05/01", "SGD 12.5K", "已核准"];
    let parsed: Vec<ParseOutcome<TypedValue>> = schema
        .iter()
        .zip(row.iter())
        .map(|(p, cell)| p.parse(cell))
        .collect();

    assert_eq!(parsed[0], ParseOutcome::Parsed(TypedValue::Text("22099131".into())));
    assert_eq!(
        parsed[1],
        ParseOutcome::Parsed(TypedValue::Date(SimpleDate::new(2024, 5, 1).unwrap()))
    );
    assert_eq!(
        parsed[2],
        ParseOutcome::Parsed(TypedValue::Decimal(Decimal::from_str("12500").unwrap()))
    );
    assert_eq!(parsed[3], ParseOutcome::Parsed(TypedValue::Bool(true)));

    // Direct `parse_as` nullification check
    assert_eq!(parse_as("N/A", ValueType::Decimal, &cfg), ParseOutcome::Null);
}

#[test]
fn row_stream_ext_filter_map_and_batches() {
    struct VecStream(std::vec::IntoIter<RawRow>);
    impl RowStream for VecStream {
        type Error = ();
        fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error> {
            Ok(self.0.next())
        }
    }

    let rows = vec![
        RawRow::from_strs(0, ["a", "1"]),
        RawRow::from_strs(1, ["", ""]),
        RawRow::from_strs(2, ["b"]),
        RawRow::from_strs(3, ["c", "3", "extra"]),
        RawRow::from_strs(4, ["d", "4"]),
    ];

    let mut batch_stream = VecStream(rows.into_iter())
        .filter_rows(|r| !is_empty_row(r))
        .map_rows(|r| {
            align_row_width(r, 2, WidthAlignMode::PadAndTruncate);
        })
        .batches(2);

    let b1 = batch_stream.next_batch().unwrap().unwrap();
    assert_eq!(b1.len(), 2);
    assert_eq!(b1.rows[0].len(), 2);
    assert_eq!(b1.rows[1].len(), 2); // padded from 1 -> 2

    let b2 = batch_stream.next_batch().unwrap().unwrap();
    assert_eq!(b2.len(), 2);
    assert_eq!(b2.rows[0].len(), 2); // truncated from 3 -> 2
    assert_eq!(b2.rows[1].row_index, 4);

    assert!(batch_stream.next_batch().unwrap().is_none());
}

#[test]
fn profiler_fast_type_inference_toggles_disable_heavy_sketches() {
    let mut profiler =
        TableProfiler::with_headers(["日期", "金額"], ProfilerOptions::fast_type_inference());

    profiler.feed_row(&RawRow::from_strs(0, ["１１３／０５／０１", "NT$ 1,000"]));
    profiler.feed_row(&RawRow::from_strs(1, ["113/05/02", "(250.50)"]));

    let prof = profiler.finish();
    assert_eq!(prof.columns[0].inference.inferred_type, ValueType::Date);
    assert_eq!(prof.columns[0].dirt.roc_dates, 2); // fullwidth ROC date counted accurately
    assert_eq!(prof.columns[0].cardinality.count, 0); // disabled
    assert!(prof.columns[0].top_k.is_empty()); // disabled

    assert_eq!(prof.columns[1].inference.inferred_type, ValueType::Decimal);
    assert!(prof.columns[1].numeric.is_none()); // disabled
    assert!(prof.columns[1].top_k.is_empty()); // disabled
}
