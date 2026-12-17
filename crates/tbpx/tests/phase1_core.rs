use std::str::FromStr;

use tbpx::clean::{
    normalize_whitespace, strip_invisible_chars, to_halfwidth, CellCleaner, CleanChain,
    NullCleaner, WhitespaceCleaner, WidthCleaner, WidthMode,
};
use tbpx::ir::{
    CellFlags, CleanOutcome, Decimal, ParseFailReason, ParseOutcome, RawCell, RawRow, SimpleDate,
    SimpleDateTime, TypedValue, ValueType,
};
use tbpx::parse::{
    parse_bool, parse_date, parse_datetime, parse_decimal, parse_f64, parse_i64, DateParseOptions,
    NumberParseOptions,
};

#[test]
fn ir_cell_flags_and_row_basics() {
    let mut flags = CellFlags::NONE;
    assert!(flags.is_empty());
    flags.insert(CellFlags::FROM_MERGED_CELL);
    flags.insert(CellFlags::HAS_CONTROL_CHARS);
    assert!(flags.contains(CellFlags::FROM_MERGED_CELL));
    assert!(flags.contains(CellFlags::HAS_CONTROL_CHARS));
    assert!(!flags.contains(CellFlags::WAS_FILLED));

    let row = RawRow::from_strs(42, ["A", "B", "C"]);
    assert_eq!(row.row_index, 42);
    assert_eq!(row.len(), 3);
    assert_eq!(row.get(1).map(RawCell::as_str), Some("B"));

    let dec = Decimal::from_str("12345.67").unwrap();
    let tv = TypedValue::Decimal(dec);
    assert_eq!(tv.value_type(), ValueType::Decimal);
    assert!(!tv.is_null());
}

#[test]
fn ir_simple_date_validation_and_roc() {
    // Leap year check: 2024 (ROC 113) is a leap year; 2023 (ROC 112) is not
    assert_eq!(
        SimpleDate::from_roc(113, 2, 29),
        SimpleDate::new(2024, 2, 29)
    );
    assert_eq!(SimpleDate::from_roc(112, 2, 29), None);
    assert_eq!(SimpleDate::from_roc(0, 1, 1), None);

    let d = SimpleDate::new(2024, 5, 1).unwrap();
    assert_eq!(d.roc_year(), Some(113));
    assert_eq!(d.to_string(), "2024-05-01");
}

#[test]
fn clean_whitespace_and_invisible_chars() {
    // Zero-copy unchanged fast path
    let cleaner = WhitespaceCleaner::default();
    assert_eq!(cleaner.clean("clean text"), CleanOutcome::Unchanged("clean text"));

    // BOM + ZWSP + full-width space + multiple spaces
    let dirty = "\u{FEFF}\u{3000}台灣\u{200B}  商業\u{00A0}報表\u{3000}";
    assert_eq!(strip_invisible_chars(dirty), "\u{3000}台灣  商業\u{00A0}報表\u{3000}");
    assert_eq!(normalize_whitespace("  a\u{3000}\u{3000}b  "), "a b");

    let out = cleaner.clean(dirty);
    assert_eq!(out.as_str(), Some("台灣 商業 報表"));
    assert!(out.was_modified());
}

#[test]
fn clean_fullwidth_to_halfwidth() {
    assert_eq!(to_halfwidth("hello 123"), "hello 123");
    assert_eq!(
        to_halfwidth("ＮＴ＄　１，２３４．５６"),
        "NT$ 1,234.56"
    );

    let num_only = WidthCleaner {
        mode: WidthMode::NumericAndPunctuation,
        convert_fullwidth_space: false,
    };
    let out = num_only.clean("ＡＢＣ１２３，４５６");
    assert_eq!(out.as_str(), Some("ＡＢＣ123,456"));
}

#[test]
fn clean_null_tokens_and_chain() {
    let nuller = NullCleaner::commercial().with_extra_tokens(["N.A."]);
    for tok in ["", "  ", "N/A", "n/a", "#DIV/0!", "#N/A", "-", "--", "—", "無", "不適用", "N.A."]
    {
        assert!(nuller.is_null(tok), "expected {tok:?} to be null");
    }
    assert!(!nuller.is_null("0"));
    assert!(!nuller.is_null("有效"));

    let chain = CleanChain::default_commercial();
    assert_eq!(chain.clean("\u{FEFF}\u{3000}Ｎ／Ａ "), CleanOutcome::Nullified);
    assert_eq!(
        chain.clean("  \u{200B}１２３  ４５６ "),
        CleanOutcome::Cleaned("123 456".into())
    );
    assert_eq!(chain.clean("normal"), CleanOutcome::Unchanged("normal"));
}

#[test]
fn parse_dirty_commercial_numbers() {
    let opts = NumberParseOptions::commercial();

    let cases = [
        ("1,234,567.89", "1234567.89"),
        ("NT$ 1,234.50", "1234.5"),
        ("新台幣 500元", "500"),
        ("(1,234.56)", "-1234.56"),
        ("(NT$ 2,500)", "-2500"),
        ("-NT$ 999.95", "-999.95"),
        ("NT$ -999.95", "-999.95"),
        ("１，２３４．５６", "1234.56"),
        ("12.5%", "0.125"),
        ("（５０％）", "-0.5"),
        ("1.5萬", "15000"),
        ("2.35億", "235000000"),
        ("3.2萬元", "32000"),
        ("1.2e3", "1200"),
        ("0.1", "0.1"),
    ];

    for (raw, expected) in cases {
        let parsed = parse_decimal(raw, &opts);
        assert_eq!(
            parsed,
            ParseOutcome::Parsed(Decimal::from_str(expected).unwrap()),
            "failed on input {raw:?}"
        );
    }

    // Exact financial decimal precision check (0.1 + 0.2 == 0.3)
    let a = parse_decimal("NT$ 0.1", &opts).into_option().unwrap();
    let b = parse_decimal("NT$ 0.2", &opts).into_option().unwrap();
    assert_eq!(a + b, Decimal::from_str("0.3").unwrap());

    // Null & failures
    assert_eq!(parse_decimal("   ", &opts), ParseOutcome::Null);
    assert!(matches!(
        parse_decimal("1,,234", &opts),
        ParseOutcome::Failed {
            reason: ParseFailReason::InvalidNumber,
            ..
        }
    ));
    assert!(matches!(
        parse_decimal("NT$", &opts),
        ParseOutcome::Failed {
            reason: ParseFailReason::InvalidNumber,
            ..
        }
    ));

    // i64 & f64 helpers
    assert_eq!(parse_i64("NT$ 1.5萬", &opts), ParseOutcome::Parsed(15_000));
    assert!(matches!(
        parse_i64("12.34", &opts),
        ParseOutcome::Failed {
            reason: ParseFailReason::InvalidNumber,
            ..
        }
    ));
    assert_eq!(parse_f64("50%", &opts), ParseOutcome::Parsed(0.5));
}

#[test]
fn parse_dirty_dates_and_roc_calendar() {
    let opts = DateParseOptions::commercial();

    let cases = [
        ("2024-05-01", (2024, 5, 1)),
        ("2024/5/1", (2024, 5, 1)),
        ("2024.05.01", (2024, 5, 1)),
        ("20240501", (2024, 5, 1)),
        ("2024年5月1日", (2024, 5, 1)),
        ("113/05/01", (2024, 5, 1)),
        ("113.5.1", (2024, 5, 1)),
        ("113-02-29", (2024, 2, 29)),
        ("1130501", (2024, 5, 1)),
        ("民國113年5月1日", (2024, 5, 1)),
        ("中華民國 113年05月01日", (2024, 5, 1)),
        ("１１３／０５／０１", (2024, 5, 1)),
        ("05/25/2024", (2024, 5, 25)),
        ("25/05/2024", (2024, 5, 25)),
    ];

    for (raw, (y, m, d)) in cases {
        assert_eq!(
            parse_date(raw, &opts),
            ParseOutcome::Parsed(SimpleDate::new(y, m, d).unwrap()),
            "failed on date {raw:?}"
        );
    }

    assert_eq!(parse_date("", &opts), ParseOutcome::Null);
    assert!(matches!(
        parse_date("112/02/29", &opts),
        ParseOutcome::Failed {
            reason: ParseFailReason::InvalidDate,
            ..
        }
    ));

    // DateTime cases
    let dt1 = parse_datetime("2024-05-01T14:30:15.5Z", &opts);
    assert_eq!(
        dt1,
        ParseOutcome::Parsed(
            SimpleDateTime::new(SimpleDate::new(2024, 5, 1).unwrap(), 14, 30, 15, 500_000_000)
                .unwrap()
        )
    );

    let dt2 = parse_datetime("民國113年5月1日 下午 02:30", &opts);
    assert_eq!(
        dt2,
        ParseOutcome::Parsed(
            SimpleDateTime::new(SimpleDate::new(2024, 5, 1).unwrap(), 14, 30, 0, 0).unwrap()
        )
    );
}

#[test]
fn parse_dirty_booleans() {
    for t in ["true", "YES", "1", "是", "有", "✓", "Ｙ"] {
        assert_eq!(parse_bool(t), ParseOutcome::Parsed(true), "expected true for {t:?}");
    }
    for f in ["false", "No", "0", "否", "無", "✗", "Ｎ"] {
        assert_eq!(parse_bool(f), ParseOutcome::Parsed(false), "expected false for {f:?}");
    }
    assert_eq!(parse_bool(" \u{3000} "), ParseOutcome::Null);
    assert!(matches!(
        parse_bool("maybe"),
        ParseOutcome::Failed {
            reason: ParseFailReason::InvalidBool,
            ..
        }
    ));
}
