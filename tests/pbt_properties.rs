use std::collections::HashSet;

use proptest::prelude::*;
use tbpx::clean::{CellCleaner, CleanChain, WhitespaceCleaner, WidthCleaner};
use tbpx::ir::{CleanOutcome, Decimal, ParseOutcome, RawRow, SimpleDate};
use tbpx::parse::{
    parse_bool, parse_date, parse_datetime, parse_decimal, DateParseOptions, NumberParseOptions,
};
use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfiler, TopKSketch};
use tbpx::structure::{
    align_row_width, normalize_header_names, HeaderNormOptions, WidthAlignMode,
};

fn format_with_commas(int_part: &str) -> String {
    let bytes = int_part.as_bytes();
    let mut out = String::with_capacity(bytes.len() + bytes.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn ascii_to_fullwidth(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '!'..='~' => char::from_u32((c as u32) + 0xFEE0).unwrap_or(c),
            ' ' => '\u{3000}',
            _ => c,
        })
        .collect()
}

fn valid_date_strategy() -> impl Strategy<Value = SimpleDate> {
    (1912i32..=2150, 1u8..=12, 1u8..=31).prop_map(|(y, m, d)| {
        // Clamp day to valid calendar range for (y, m)
        let mut day = d;
        while SimpleDate::new(y, m, day).is_none() {
            day -= 1;
        }
        SimpleDate::new(y, m, day).unwrap()
    })
}

proptest! {
    // 1. Total-function / No-panic fuzzing over arbitrary Unicode strings
    #[test]
    fn pbt_parsers_and_cleaners_never_panic(input in "\\PC{0,80}") {
        let chain = CleanChain::default_commercial();
        let _ = chain.clean(&input);
        let _ = parse_decimal(&input, &NumberParseOptions::commercial());
        let _ = parse_date(&input, &DateParseOptions::commercial());
        let _ = parse_datetime(&input, &DateParseOptions::commercial());
        let _ = parse_bool(&input);
    }

    // 2. Idempotence of text cleaners
    #[test]
    fn pbt_cleaners_are_idempotent(input in "[\\PC \t\u{3000}\u{00A0}\u{200B}\u{FEFF}０-９Ａ-Ｚ]{0,60}") {
        let ws = WhitespaceCleaner::default();
        if let Some(once) = ws.clean(&input).into_owned() {
            prop_assert_eq!(ws.clean(&once), CleanOutcome::Unchanged(once.as_str()));
        }

        let width = WidthCleaner::default();
        if let Some(once) = width.clean(&input).into_owned() {
            prop_assert_eq!(width.clean(&once), CleanOutcome::Unchanged(once.as_str()));
        }

        let chain = CleanChain::default_commercial();
        if let Some(once) = chain.clean(&input).into_owned() {
            prop_assert_eq!(chain.clean(&once), CleanOutcome::Unchanged(once.as_str()));
        }
    }

    // 3. Header normalization invariants: length preserved, non-empty, 100% unique
    #[test]
    fn pbt_normalize_header_names_invariants(
        raw in prop::collection::vec("[\\PC \u{3000}金額_0-9]{0,12}", 0..25)
    ) {
        let norm = normalize_header_names(&raw, &HeaderNormOptions::default());
        prop_assert_eq!(norm.len(), raw.len());
        prop_assert!(norm.iter().all(|h| !h.is_empty()));
        let unique: HashSet<&str> = norm.iter().map(String::as_str).collect();
        prop_assert_eq!(unique.len(), norm.len());
    }

    // 4. Width alignment idempotence
    #[test]
    fn pbt_align_row_width_is_idempotent(
        cells in prop::collection::vec("[a-z0-9]{0,6}", 0..20),
        target_width in 0usize..20,
    ) {
        let mut row = RawRow::from_strs(0, cells);
        let first = align_row_width(&mut row, target_width, WidthAlignMode::PadAndTruncate);
        prop_assert_eq!(first.final_width, target_width);
        prop_assert_eq!(row.len(), target_width);

        let second = align_row_width(&mut row, target_width, WidthAlignMode::PadAndTruncate);
        prop_assert!(!second.was_ragged());
        prop_assert_eq!(second.final_width, target_width);
    }

    // 5. Dirty commercial number round-trip
    #[test]
    fn pbt_dirty_decimal_roundtrip(
        mantissa in -999_999_999i64..=999_999_999,
        scale in 0u32..=4,
        use_commas in any::<bool>(),
        use_currency in any::<bool>(),
        use_parens in any::<bool>(),
        use_fullwidth in any::<bool>(),
    ) {
        let expected = Decimal::new(mantissa, scale).normalize();
        let abs_str = expected.abs().to_string();
        let formatted_num = if use_commas {
            if let Some((i, f)) = abs_str.split_once('.') {
                format!("{}.{}", format_with_commas(i), f)
            } else {
                format_with_commas(&abs_str)
            }
        } else {
            abs_str
        };

        let with_curr = if use_currency {
            format!("NT$ {formatted_num}")
        } else {
            formatted_num
        };

        let signed = if expected.is_sign_negative() {
            if use_parens {
                format!("({with_curr})")
            } else {
                format!("-{with_curr}")
            }
        } else {
            with_curr
        };

        let dirty = if use_fullwidth {
            ascii_to_fullwidth(&signed)
        } else {
            signed
        };

        let parsed = parse_decimal(&dirty, &NumberParseOptions::commercial());
        prop_assert_eq!(parsed, ParseOutcome::Parsed(expected));
    }

    // 6. Date & ROC calendar round-trip (+ serde & chrono when enabled)
    #[test]
    fn pbt_date_and_roc_roundtrip(date in valid_date_strategy()) {
        let opts = DateParseOptions::commercial();
        let roc_y = date.roc_year().unwrap();

        let formats = [
            format!("{:04}-{:02}-{:02}", date.year, date.month, date.day),
            format!("{:04}/{}/{}", date.year, date.month, date.day),
            format!("{roc_y}/{:02}/{:02}", date.month, date.day),
            format!("民國{roc_y}年{}月{}日", date.month, date.day),
        ];

        for s in formats {
            prop_assert_eq!(parse_date(&s, &opts), ParseOutcome::Parsed(date));
        }

        #[cfg(feature = "serde")]
        {
            let json = serde_json::to_string(&date).unwrap();
            let decoded: SimpleDate = serde_json::from_str(&json).unwrap();
            prop_assert_eq!(decoded, date);
        }

        #[cfg(feature = "chrono")]
        {
            let naive = chrono::NaiveDate::try_from(date).unwrap();
            prop_assert_eq!(SimpleDate::from(naive), date);
        }
    }

    // 7. TableProfiler parallel merge monoid law
    #[test]
    fn pbt_table_profiler_parallel_merge_equivalence(
        values in prop::collection::vec((-10_000i64..=10_000, 0u8..=4), 2..60),
        split_ratio in 1usize..99,
    ) {
        let rows: Vec<RawRow> = values
            .iter()
            .enumerate()
            .map(|(idx, &(num, cat))| {
                let region = match cat {
                    0 => "台北",
                    1 => "台中",
                    2 => "高雄",
                    3 => "台南",
                    _ => "N/A",
                };
                let amount = if cat == 4 {
                    "N/A".to_owned()
                } else {
                    format!("NT$ {num}")
                };
                RawRow::from_strs(idx as u64, [region.to_owned(), amount])
            })
            .collect();

        let split = ((rows.len() - 1) * split_ratio / 100).max(1);

        let mut single = TableProfiler::with_headers(["區域", "金額"], ProfilerOptions::default());
        for r in &rows {
            single.feed_row(r);
        }
        let s_out = single.finish();

        let mut left = TableProfiler::with_headers(["區域", "金額"], ProfilerOptions::default());
        let mut right = TableProfiler::with_headers(["區域", "金額"], ProfilerOptions::default());
        for r in &rows[..split] {
            left.feed_row(r);
        }
        for r in &rows[split..] {
            right.feed_row(r);
        }
        left.merge(right);
        let m_out = left.finish();

        prop_assert_eq!(s_out.row_count, m_out.row_count);
        for (sc, mc) in s_out.columns.iter().zip(m_out.columns.iter()) {
            prop_assert_eq!(sc.total_count, mc.total_count);
            prop_assert_eq!(sc.null_count, mc.null_count);
            prop_assert_eq!(sc.non_null_count, mc.non_null_count);
            prop_assert_eq!(sc.dirt, mc.dirt);
            prop_assert_eq!(sc.type_hits, mc.type_hits);
            prop_assert_eq!(sc.cardinality, mc.cardinality);
            if let (Some(sn), Some(mn)) = (sc.numeric, mc.numeric) {
                prop_assert_eq!(sn.count, mn.count);
                prop_assert!((sn.min - mn.min).abs() < 1e-9);
                prop_assert!((sn.max - mn.max).abs() < 1e-9);
                prop_assert!((sn.sum - mn.sum).abs() < 1e-5);
                prop_assert!((sn.mean - mn.mean).abs() < 1e-6);
                prop_assert!((sn.variance - mn.variance).abs() < 1e-4);
            }
        }
    }

    // 8. TopK bounded output invariant
    #[test]
    fn pbt_top_k_respects_bound(
        items in prop::collection::vec("[a-z]{1,4}", 0..200),
        k in 0usize..15,
    ) {
        let mut sketch = TopKSketch::new(k);
        for item in &items {
            sketch.feed(item);
        }
        let top = sketch.top_k(k);
        prop_assert!(top.len() <= k);
        // Verify sorted descending by count
        for w in top.windows(2) {
            prop_assert!(w[0].count >= w[1].count);
        }
    }
}

#[cfg(feature = "csv")]
mod csv_pbt {
    use std::io::Cursor;

    use proptest::prelude::*;
    use tbpx::ingest::{CsvOptions, CsvReader};
    use tbpx::ir::{RawRow, RowStream};

    fn encode_rfc4180_csv(grid: &[Vec<String>]) -> String {
        let mut out = String::new();
        for row in grid {
            let force_quote = row.len() == 1 && row[0].is_empty();
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if force_quote || cell.contains([',', '"', '\n', '\r']) {
                    out.push('"');
                    for ch in cell.chars() {
                        if ch == '"' {
                            out.push('"');
                        }
                        out.push(ch);
                    }
                    out.push('"');
                } else {
                    out.push_str(cell);
                }
            }
            out.push('\n');
        }
        out
    }

    proptest! {
        #[test]
        fn pbt_csv_rfc4180_roundtrip(
            grid in prop::collection::vec(
                prop::collection::vec("[a-zA-Z0-9, \"'\n\r台灣]{0,12}", 1..6),
                1..20,
            )
        ) {
            let encoded = encode_rfc4180_csv(&grid);
            let mut reader = CsvReader::new(
                Cursor::new(encoded),
                CsvOptions::default().with_delimiter(b','),
            )
            .unwrap();

            let mut decoded = Vec::new();
            let mut row = RawRow::default();
            while reader.read_row_into(&mut row).unwrap() {
                decoded.push(row.cells.iter().map(|c| c.as_str().to_owned()).collect::<Vec<_>>());
            }

            prop_assert_eq!(decoded, grid);
        }

        #[test]
        fn pbt_csv_arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
            let mut reader = CsvReader::new(Cursor::new(bytes), CsvOptions::default()).unwrap();
            let mut row = RawRow::default();
            while reader.read_row_into(&mut row).unwrap() {}
        }
    }
}

#[cfg(feature = "encoding")]
mod encoding_pbt {
    use std::io::{self, Cursor, Read};

    use proptest::prelude::*;
    use tbpx::ingest::TranscodingReader;

    struct ChunkedReader<R> {
        inner: R,
        chunk_size: usize,
    }

    impl<R: Read> Read for ChunkedReader<R> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let limit = buf.len().min(self.chunk_size);
            self.inner.read(&mut buf[..limit])
        }
    }

    proptest! {
        #[test]
        fn pbt_transcoding_utf8_bom_and_utf16le_chunked_roundtrip(
            text in "[a-zA-Z0-9台灣商業報表,\n ]{0,120}",
            chunk_size in 1usize..=19,
        ) {
            // UTF-8 with BOM
            let mut utf8_bom = b"\xEF\xBB\xBF".to_vec();
            utf8_bom.extend_from_slice(text.as_bytes());
            let mut tr = TranscodingReader::new(ChunkedReader {
                inner: Cursor::new(utf8_bom),
                chunk_size,
            })
            .unwrap();
            let mut decoded = String::new();
            tr.read_to_string(&mut decoded).unwrap();
            prop_assert_eq!(&decoded, &text);

            // UTF-16LE with BOM
            let mut utf16 = vec![0xFF, 0xFE];
            for u in text.encode_utf16() {
                utf16.extend_from_slice(&u.to_le_bytes());
            }
            let mut tr16 = TranscodingReader::new(ChunkedReader {
                inner: Cursor::new(utf16),
                chunk_size,
            })
            .unwrap();
            let mut decoded16 = String::new();
            tr16.read_to_string(&mut decoded16).unwrap();
            prop_assert_eq!(&decoded16, &text);
        }
    }
}
