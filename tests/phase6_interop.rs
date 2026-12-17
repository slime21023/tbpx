#[cfg(feature = "serde")]
mod serde_tests {
    use std::str::FromStr;

    use tbpx::ir::{Decimal, RawRow, SimpleDate, SimpleDateTime, TypedValue};
    use tbpx::parse::NumberParseOptions;
    use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfile, TableProfiler};

    #[test]
    fn simple_date_and_datetime_iso_string_serde() {
        let date = SimpleDate::new(2024, 5, 1).unwrap();
        let date_json = serde_json::to_string(&date).unwrap();
        assert_eq!(date_json, "\"2024-05-01\"");
        assert_eq!(serde_json::from_str::<SimpleDate>(&date_json).unwrap(), date);

        // Invalid calendar date must fail deserialization
        assert!(serde_json::from_str::<SimpleDate>("\"2023-02-29\"").is_err());

        let dt = SimpleDateTime::new(date, 14, 30, 15, 500_000_000).unwrap();
        let dt_json = serde_json::to_string(&dt).unwrap();
        assert_eq!(dt_json, "\"2024-05-01T14:30:15.5\"");
        assert_eq!(
            serde_json::from_str::<SimpleDateTime>(&dt_json).unwrap(),
            dt
        );
    }

    #[test]
    fn typed_value_lossless_json_roundtrip() {
        let values = vec![
            TypedValue::Null,
            TypedValue::Bool(true),
            TypedValue::Int(42),
            TypedValue::Decimal(Decimal::from_str("123456789012345678.95").unwrap()),
            TypedValue::Date(SimpleDate::new(2024, 5, 1).unwrap()),
            TypedValue::DateTime(
                SimpleDateTime::new(SimpleDate::new(2024, 5, 1).unwrap(), 9, 5, 0, 0).unwrap(),
            ),
            TypedValue::Text("台灣商業報表".to_owned()),
        ];

        let json = serde_json::to_string(&values).unwrap();
        assert!(json.contains("\"123456789012345678.95\""));
        assert!(json.contains("\"2024-05-01\""));

        let decoded: Vec<TypedValue> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, values);
    }

    #[test]
    fn table_profile_and_partial_config_serde() {
        let mut profiler =
            TableProfiler::with_headers(["日期", "金額"], ProfilerOptions::default());
        profiler.feed_row(&RawRow::from_strs(0, ["113/05/01", "NT$ 1,250.50"]));
        profiler.feed_row(&RawRow::from_strs(1, ["113/05/02", "(250.00)"]));
        let profile = profiler.finish();

        let json = serde_json::to_string(&profile).unwrap();
        let decoded: TableProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, profile);

        // Partial config JSON should fall back to defaults via #[serde(default)]
        let num_opts: NumberParseOptions =
            serde_json::from_str(r#"{"allow_cjk_units": false}"#).unwrap();
        assert!(!num_opts.allow_cjk_units);
        assert!(num_opts.allow_currency);
        assert!(num_opts.allow_accounting_parens);

        let prof_opts: ProfilerOptions = serde_json::from_str(r#"{"top_k": 5}"#).unwrap();
        assert_eq!(prof_opts.top_k, 5);
        assert_eq!(prof_opts.reservoir_size, 2048);
    }
}

#[cfg(feature = "chrono")]
mod chrono_tests {
    use chrono::{NaiveDate, NaiveDateTime};
    use tbpx::ir::{SimpleDate, SimpleDateTime};
    use tbpx::parse::{parse_date, parse_datetime, DateParseOptions};

    #[test]
    fn simple_date_and_datetime_chrono_roundtrip() {
        let parsed = parse_date("民國113年2月29日", &DateParseOptions::commercial())
            .into_option()
            .unwrap();
        let naive: NaiveDate = parsed.try_into().unwrap();
        assert_eq!(naive, NaiveDate::from_ymd_opt(2024, 2, 29).unwrap());
        assert_eq!(SimpleDate::from(naive), parsed);

        let parsed_dt = parse_datetime("113/05/01 下午 02:30:15.25", &DateParseOptions::commercial())
            .into_option()
            .unwrap();
        let naive_dt: NaiveDateTime = parsed_dt.try_into().unwrap();
        assert_eq!(
            naive_dt,
            NaiveDate::from_ymd_opt(2024, 5, 1)
                .unwrap()
                .and_hms_nano_opt(14, 30, 15, 250_000_000)
                .unwrap()
        );
        assert_eq!(SimpleDateTime::from(naive_dt), parsed_dt);
    }
}
