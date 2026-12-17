use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Seek};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use zip::read::ZipFile;

use crate::ir::{CellFlags, RawCell, RawRow, RowStream, TbpxError};

use super::serial_date::{format_excel_serial_date, parse_cell_ref, MergeRange};

/// Options controlling [`XlsxSheetReader`] streaming behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct XlsxOptions {
    /// Perform Pass 1 to index `<mergeCells>` and expand merged values during Pass 2
    /// (marking expanded cells with [`CellFlags::FROM_MERGED_CELL`]).
    pub expand_merged_cells: bool,
    /// Convert Excel numeric serial dates (identified via `styles.xml`) into ISO strings
    /// (`YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SS`).
    pub format_serial_dates: bool,
    /// Emit empty rows when Excel skips row numbers in `<sheetData>` so `row_index`
    /// remains contiguous (`0, 1, 2, ...`).
    pub emit_empty_rows: bool,
}

impl Default for XlsxOptions {
    fn default() -> Self {
        Self {
            expand_merged_cells: true,
            format_serial_dates: true,
            emit_empty_rows: true,
        }
    }
}

#[derive(Debug, Clone)]
struct ActiveMerge {
    range: MergeRange,
    value: String,
}

/// Streaming [`RowStream`] for a single `.xlsx` worksheet (Pass 2).
///
/// Reads `<sheetData>` rows sequentially from the compressed zip entry and expands active
/// merged-cell regions on the fly, evicting merged values immediately once past `end_row`.
pub struct XlsxSheetReader<'a, R: Read + Seek> {
    xml: Reader<BufReader<ZipFile<'a, R>>>,
    xml_buf: Vec<u8>,
    shared_strings: &'a [String],
    date_style_indices: &'a HashSet<usize>,
    is_date1904: bool,
    opts: XlsxOptions,
    merges_by_start_row: HashMap<u64, Vec<MergeRange>>,
    active_merges: Vec<ActiveMerge>,
    next_expected_row: u64,
    pending_xml_row: Option<RawRow>,
    finished: bool,
}

impl<'a, R: Read + Seek> XlsxSheetReader<'a, R> {
    pub(crate) fn new(
        xml: Reader<BufReader<ZipFile<'a, R>>>,
        shared_strings: &'a [String],
        date_style_indices: &'a HashSet<usize>,
        is_date1904: bool,
        opts: XlsxOptions,
        merges_by_start_row: HashMap<u64, Vec<MergeRange>>,
    ) -> Self {
        Self {
            xml,
            xml_buf: Vec::with_capacity(4096),
            shared_strings,
            date_style_indices,
            is_date1904,
            opts,
            merges_by_start_row,
            active_merges: Vec::new(),
            next_expected_row: 0,
            pending_xml_row: None,
            finished: false,
        }
    }

    /// Read the next physical `<row>` element from `<sheetData>`.
    fn read_next_xml_row(&mut self) -> Result<Option<RawRow>, TbpxError> {
        loop {
            self.xml_buf.clear();
            match self.xml.read_event_into(&mut self.xml_buf) {
                Ok(Event::Start(e)) if e.local_name().as_ref() == b"row" => {
                    let row_index = extract_row_index(&e, self.next_expected_row);
                    return self.parse_row_cells(row_index).map(Some);
                }
                Ok(Event::Empty(e)) if e.local_name().as_ref() == b"row" => {
                    let row_index = extract_row_index(&e, self.next_expected_row);
                    return Ok(Some(RawRow::new(row_index, Vec::new())));
                }
                Ok(Event::End(e)) if e.local_name().as_ref() == b"sheetData" => {
                    self.finished = true;
                    return Ok(None);
                }
                Ok(Event::Eof) => {
                    self.finished = true;
                    return Ok(None);
                }
                Ok(_) => {}
                Err(e) => {
                    return Err(TbpxError::Structure(format!("xlsx xml parse error: {e}")));
                }
            }
        }
    }

    fn parse_row_cells(&mut self, row_index: u64) -> Result<RawRow, TbpxError> {
        let mut cells: Vec<RawCell> = Vec::new();
        let mut next_col_idx: usize = 0;

        loop {
            self.xml_buf.clear();
            match self.xml.read_event_into(&mut self.xml_buf) {
                Ok(Event::Start(e)) if e.local_name().as_ref() == b"c" => {
                    let (col_opt, cell_type, style_idx) = extract_cell_attrs(&e);
                    let col_idx = col_opt.unwrap_or(next_col_idx);
                    next_col_idx = col_idx + 1;

                    let text = self.parse_cell_body(&cell_type, style_idx)?;
                    if cells.len() <= col_idx {
                        cells.resize_with(col_idx + 1, RawCell::empty);
                    }
                    cells[col_idx] = RawCell::new(text);
                }
                Ok(Event::Empty(e)) if e.local_name().as_ref() == b"c" => {
                    let (col_opt, _, _) = extract_cell_attrs(&e);
                    let col_idx = col_opt.unwrap_or(next_col_idx);
                    next_col_idx = col_idx + 1;
                    if cells.len() <= col_idx {
                        cells.resize_with(col_idx + 1, RawCell::empty);
                    }
                }
                Ok(Event::End(e)) if e.local_name().as_ref() == b"row" => {
                    return Ok(RawRow::new(row_index, cells));
                }
                Ok(Event::Eof) => {
                    self.finished = true;
                    return Ok(RawRow::new(row_index, cells));
                }
                Ok(_) => {}
                Err(e) => {
                    return Err(TbpxError::Structure(format!("xlsx cell xml error: {e}")));
                }
            }
        }
    }

    fn parse_cell_body(
        &mut self,
        cell_type: &str,
        style_idx: Option<usize>,
    ) -> Result<String, TbpxError> {
        let mut raw_val = String::new();
        let mut in_v = false;
        let mut in_t = false;

        loop {
            self.xml_buf.clear();
            match self.xml.read_event_into(&mut self.xml_buf) {
                Ok(Event::Start(e)) => match e.local_name().as_ref() {
                    b"v" => in_v = true,
                    b"t" => in_t = true,
                    _ => {}
                },
                Ok(Event::End(e)) => match e.local_name().as_ref() {
                    b"v" => in_v = false,
                    b"t" => in_t = false,
                    b"c" => break,
                    _ => {}
                },
                Ok(Event::Text(e)) if in_v || in_t => {
                    if let Ok(t) = e.unescape() {
                        raw_val.push_str(&t);
                    }
                }
                Ok(Event::CData(e)) if in_v || in_t => {
                    raw_val.push_str(&String::from_utf8_lossy(e.as_ref()));
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(e) => {
                    return Err(TbpxError::Structure(format!(
                        "xlsx cell value xml error: {e}"
                    )));
                }
            }
        }

        Ok(self.resolve_cell_value(cell_type, style_idx, raw_val))
    }

    fn resolve_cell_value(
        &self,
        cell_type: &str,
        style_idx: Option<usize>,
        raw_val: String,
    ) -> String {
        match cell_type {
            "s" => raw_val
                .trim()
                .parse::<usize>()
                .ok()
                .and_then(|idx| self.shared_strings.get(idx))
                .cloned()
                .unwrap_or_default(),
            "b" => match raw_val.trim() {
                "1" => "TRUE".to_owned(),
                "0" => "FALSE".to_owned(),
                other => other.to_owned(),
            },
            "inlineStr" | "str" | "e" => raw_val,
            _ => {
                if self.opts.format_serial_dates
                    && let Some(s_idx) = style_idx
                    && self.date_style_indices.contains(&s_idx)
                    && let Ok(serial) = raw_val.trim().parse::<f64>()
                    && let Some(formatted) = format_excel_serial_date(serial, self.is_date1904)
                {
                    return formatted;
                }
                raw_val
            }
        }
    }

    /// Register new merges starting on `row.row_index`, expand all active merges into `row`,
    /// and evict expired merges.
    fn apply_merges(&mut self, row: &mut RawRow) {
        if !self.opts.expand_merged_cells {
            return;
        }
        let r = row.row_index;

        self.active_merges.retain(|m| m.range.end_row >= r);

        if let Some(starting) = self.merges_by_start_row.remove(&r) {
            for range in starting {
                let val = row
                    .get(range.start_col)
                    .map(|c| c.text.clone())
                    .unwrap_or_default();
                self.active_merges.push(ActiveMerge { range, value: val });
            }
        }

        for active in &self.active_merges {
            if r < active.range.start_row || r > active.range.end_row {
                continue;
            }
            if row.cells.len() <= active.range.end_col {
                row.cells
                    .resize_with(active.range.end_col + 1, RawCell::empty);
            }
            for (offset, cell) in row.cells[active.range.start_col..=active.range.end_col]
                .iter_mut()
                .enumerate()
            {
                let col = active.range.start_col + offset;
                if r == active.range.start_row && col == active.range.start_col {
                    continue;
                }
                if cell.text.is_empty() {
                    cell.text.push_str(&active.value);
                    cell.flags.insert(CellFlags::FROM_MERGED_CELL);
                }
            }
        }
    }
}

impl<R: Read + Seek> RowStream for XlsxSheetReader<'_, R> {
    type Error = TbpxError;

    fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error> {
        if self.pending_xml_row.is_none() && !self.finished {
            self.pending_xml_row = self.read_next_xml_row()?;
        }

        let max_active_end = self.active_merges.iter().map(|m| m.range.end_row).max();

        let mut row = match self.pending_xml_row.take() {
            Some(xml_row) => {
                if self.opts.emit_empty_rows && xml_row.row_index > self.next_expected_row {
                    let gap_index = self.next_expected_row;
                    self.pending_xml_row = Some(xml_row);
                    RawRow::new(gap_index, Vec::new())
                } else {
                    xml_row
                }
            }
            None => {
                if let Some(end_r) = max_active_end
                    && self.next_expected_row <= end_r
                {
                    RawRow::new(self.next_expected_row, Vec::new())
                } else {
                    return Ok(None);
                }
            }
        };

        self.next_expected_row = row.row_index + 1;
        self.apply_merges(&mut row);
        Ok(Some(row))
    }

    fn read_row_into(&mut self, buf: &mut RawRow) -> Result<bool, Self::Error> {
        match self.next_row()? {
            Some(row) => {
                buf.row_index = row.row_index;
                let new_len = row.cells.len();
                for (i, src) in row.cells.into_iter().enumerate() {
                    if i < buf.cells.len() {
                        buf.cells[i].text.clear();
                        buf.cells[i].text.push_str(&src.text);
                        buf.cells[i].flags = src.flags;
                    } else {
                        buf.cells.push(src);
                    }
                }
                buf.cells.truncate(new_len);
                Ok(true)
            }
            None => {
                buf.clear();
                Ok(false)
            }
        }
    }
}

fn extract_row_index(e: &BytesStart<'_>, fallback: u64) -> u64 {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == b"r"
            && let Ok(val) = attr.unescape_value()
            && let Ok(row_1based) = val.trim().parse::<u64>()
        {
            return row_1based.saturating_sub(1);
        }
    }
    fallback
}

fn extract_cell_attrs(e: &BytesStart<'_>) -> (Option<usize>, String, Option<usize>) {
    let mut col_idx = None;
    let mut cell_type = String::new();
    let mut style_idx = None;

    for attr in e.attributes().flatten() {
        match attr.key.local_name().as_ref() {
            b"r" => {
                if let Ok(v) = attr.unescape_value() {
                    col_idx = parse_cell_ref(&v).map(|(_, c)| c);
                }
            }
            b"t" => {
                if let Ok(v) = attr.unescape_value() {
                    cell_type = v.into_owned();
                }
            }
            b"s" => {
                if let Ok(v) = attr.unescape_value() {
                    style_idx = v.trim().parse::<usize>().ok();
                }
            }
            _ => {}
        }
    }

    (col_idx, cell_type, style_idx)
}
