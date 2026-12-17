#![cfg(all(feature = "csv", feature = "encoding"))]

use std::io::{self, Cursor, Read};
use std::str::FromStr;

use encoding_rs::{BIG5, GBK, UTF_16LE, UTF_8};
use tbpx::ingest::{
    detect_encoding, infer_delimiter, CsvOptions, CsvReader, TranscodingReader,
};
use tbpx::ir::{CellFlags, Decimal, ParseOutcome, RawRow, RowStream, SimpleDate};
use tbpx::parse::{parse_date, parse_decimal, DateParseOptions, NumberParseOptions};

/// A `Read` wrapper that yields at most `chunk_size` bytes per `read()` call,
/// stressing multi-byte character splitting across chunk boundaries.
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

#[test]
fn encoding_detect_and_transcode_big5_gbk_bom() {
    // 1. UTF-8 with BOM
    let mut utf8_bom = b"\xEF\xBB\xBF".to_vec();
    utf8_bom.extend_from_slice("品項,金額\n筆記型電腦,NT$ 32,000\n".as_bytes());
    let mut tr = TranscodingReader::new(Cursor::new(utf8_bom)).unwrap();
    assert_eq!(tr.detected_encoding().encoding, UTF_8);
    assert!(tr.detected_encoding().had_bom());
    let mut out = String::new();
    tr.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("品項,金額"));

    // 2. Big5 Traditional Chinese with tiny 3-byte chunked reads
    let big5_text = "公司名稱,統一編號,交易日期,銷售金額,備註\n\
                     台灣積體電路製造股份有限公司,22099131,113/05/01,\"NT$ 1,234,500\",正常出貨\n\
                     鴻海精密工業股份有限公司,04541302,113/05/02,\"(50,000)\",退貨折讓\n";
    let (big5_bytes, _, _) = BIG5.encode(big5_text);
    let detected = detect_encoding(&big5_bytes);
    assert_eq!(detected.encoding, BIG5);

    let chunked = ChunkedReader {
        inner: Cursor::new(big5_bytes.into_owned()),
        chunk_size: 3,
    };
    let mut tr = TranscodingReader::with_sample_size(chunked, 512).unwrap();
    assert_eq!(tr.detected_encoding().encoding, BIG5);
    let mut decoded = String::new();
    tr.read_to_string(&mut decoded).unwrap();
    assert_eq!(decoded, big5_text);

    // 3. GBK Simplified Chinese
    let gbk_text = "客户名称,订单编号,金额,备注\n\
                    北京科技有限公司,ORD001,12345.67,已完成发货\n\
                    上海贸易有限公司,ORD002,98765.43,待确认收款\n";
    let (gbk_bytes, _, _) = GBK.encode(gbk_text);
    let mut tr = TranscodingReader::new(Cursor::new(gbk_bytes.into_owned())).unwrap();
    assert_eq!(tr.detected_encoding().encoding, GBK);
    let mut decoded = String::new();
    tr.read_to_string(&mut decoded).unwrap();
    assert_eq!(decoded, gbk_text);

    // 4. UTF-16LE with BOM
    let mut u16_bytes = vec![0xFF, 0xFE];
    for unit in "日期,金額\n113/05/01,500\n".encode_utf16() {
        u16_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let mut tr = TranscodingReader::new(Cursor::new(u16_bytes)).unwrap();
    assert_eq!(tr.detected_encoding().encoding, UTF_16LE);
    assert!(tr.detected_encoding().had_bom());
    let mut decoded = String::new();
    tr.read_to_string(&mut decoded).unwrap();
    assert_eq!(decoded, "日期,金額\n113/05/01,500\n");
}

#[test]
fn csv_delimiter_inference() {
    assert_eq!(infer_delimiter(b"a,b,c\n1,2,3\n4,5,6\n", b'"'), b',');
    assert_eq!(infer_delimiter(b"a\tb\tc\n1\t2\t3\n4\t5\t6\n", b'"'), b'\t');
    assert_eq!(infer_delimiter(b"a;b;c\n\"1,000\";2;3\n\"4,000\";5;6\n", b'"'), b';');
    assert_eq!(infer_delimiter(b"a|b|c\n1|2|3\n4|5|6\n", b'"'), b'|');
}

#[test]
fn csv_fault_tolerant_dirty_cases() {
    let dirty_csv = concat!(
        "id,desc,amount,note\r\n",
        "1,\"quoted, with \"\"comma\"\" and\nnewline\",\"NT$ 1,234\",ok\r\n",
        "\r\n",                                        // blank line -> 0 cells
        "2,12\" monitor,500\n",                        // ragged (3 cols) + stray quote in unquoted field
        "3,\"abc\"def,200,extra,overflow_col\n",       // stray chars after closing quote + 5 cols
        "4,trail,,\n",                                 // trailing empty fields
        "5,\"unclosed quote at eof"                    // unclosed quote at EOF
    );

    let mut reader = CsvReader::new(Cursor::new(dirty_csv), CsvOptions::default()).unwrap();
    assert_eq!(reader.delimiter(), b',');

    let mut rows = Vec::new();
    while let Some(row) = reader.next_row().unwrap() {
        rows.push(row);
    }

    assert_eq!(rows.len(), 7);
    assert_eq!(
        rows[0].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec!["id", "desc", "amount", "note"]
    );
    assert_eq!(
        rows[1].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec![
            "1",
            "quoted, with \"comma\" and\nnewline",
            "NT$ 1,234",
            "ok"
        ]
    );
    assert!(rows[2].is_empty()); // blank line
    assert_eq!(
        rows[3].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec!["2", "12\" monitor", "500"]
    );
    assert_eq!(
        rows[4].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec!["3", "abcdef", "200", "extra", "overflow_col"]
    );
    assert_eq!(
        rows[5].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec!["4", "trail", "", ""]
    );
    assert_eq!(
        rows[6].cells.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        vec!["5", "unclosed quote at eof"]
    );
}

#[test]
fn csv_max_field_truncation_and_control_flags() {
    let data = b"a,\"0123456789ABCDEF\",c\n\x01ctrl,ok,3\n";
    let opts = CsvOptions::default().with_max_field_bytes(8);
    let mut reader = CsvReader::new(Cursor::new(data), opts).unwrap();

    let r0 = reader.next_row().unwrap().unwrap();
    assert_eq!(r0.cells[1].as_str(), "01234567");
    assert!(r0.cells[1].flags.contains(CellFlags::WAS_TRUNCATED));

    let r1 = reader.next_row().unwrap().unwrap();
    assert!(r1.cells[0].flags.contains(CellFlags::HAS_CONTROL_CHARS));
    assert!(!r1.cells[1].flags.contains(CellFlags::HAS_CONTROL_CHARS));
}

#[test]
fn csv_end_to_end_big5_streaming_and_buffer_reuse() {
    let big5_csv = "日期\t品項\t金額\n\
                    113/05/01\t伺服器\t\"NT$ 125,000\"\n\
                    113/05/02\t折讓\t\"(5,000)\"\n";
    let (bytes, _, _) = BIG5.encode(big5_csv);

    let mut reader =
        CsvReader::from_reader_auto_encoding(Cursor::new(bytes.into_owned()), CsvOptions::default())
            .unwrap();
    assert_eq!(reader.delimiter(), b'\t');

    let mut row = RawRow::default();
    assert!(reader.read_row_into(&mut row).unwrap());
    assert_eq!(row.cells[0].as_str(), "日期");

    assert!(reader.read_row_into(&mut row).unwrap());
    assert_eq!(
        parse_date(row.cells[0].as_str(), &DateParseOptions::commercial()),
        ParseOutcome::Parsed(SimpleDate::new(2024, 5, 1).unwrap())
    );
    assert_eq!(
        parse_decimal(row.cells[2].as_str(), &NumberParseOptions::commercial()),
        ParseOutcome::Parsed(Decimal::from_str("125000").unwrap())
    );

    assert!(reader.read_row_into(&mut row).unwrap());
    assert_eq!(
        parse_decimal(row.cells[2].as_str(), &NumberParseOptions::commercial()),
        ParseOutcome::Parsed(Decimal::from_str("-5000").unwrap())
    );

    assert!(!reader.read_row_into(&mut row).unwrap());
}

#[test]
fn csv_large_streaming_buffer_reuse() {
    // Stream 50,000 rows through a single reused RawRow to verify constant-memory behavior
    let mut payload = Vec::with_capacity(50_000 * 32);
    for i in 0..50_000u64 {
        payload.extend_from_slice(format!("{i},\"1,{:03}.50\",113/05/01\n", i % 1000).as_bytes());
    }

    let mut reader = CsvReader::new(Cursor::new(payload), CsvOptions::default()).unwrap();
    let mut row = RawRow::default();
    let mut count = 0u64;
    while reader.read_row_into(&mut row).unwrap() {
        assert_eq!(row.row_index, count);
        assert_eq!(row.len(), 3);
        count += 1;
    }
    assert_eq!(count, 50_000);
}
