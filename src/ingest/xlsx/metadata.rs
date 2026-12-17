use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Seek};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use zip::ZipArchive;

use crate::ir::TbpxError;

use super::serial_date::{parse_merge_ref, MergeRange};

/// Sheet metadata discovered from `xl/workbook.xml`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SheetInfo {
    pub name: String,
    pub path: String,
}

/// Pass 1: Stream through a worksheet XML and extract only `<mergeCells>` ranges.
pub(crate) fn scan_merge_cells<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    sheet_path: &str,
) -> Result<Vec<MergeRange>, TbpxError> {
    let file = archive.by_name(sheet_path).map_err(|e| {
        TbpxError::Structure(format!("failed to open sheet entry {sheet_path:?}: {e}"))
    })?;
    let mut xml = Reader::from_reader(BufReader::new(file));
    let mut buf = Vec::with_capacity(4096);
    let mut merges = Vec::new();

    loop {
        buf.clear();
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == b"mergeCell" => {
                for attr in e.attributes().flatten() {
                    if attr.key.local_name().as_ref() == b"ref"
                        && let Ok(val) = attr.unescape_value()
                        && let Some(range) = parse_merge_ref(&val)
                    {
                        merges.push(range);
                    }
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(TbpxError::Structure(format!(
                    "xlsx pass-1 merge scan error: {e}"
                )));
            }
        }
    }

    Ok(merges)
}

pub(crate) fn parse_workbook_rels<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<HashMap<String, String>, TbpxError> {
    let mut rels = HashMap::new();
    let Ok(file) = archive.by_name("xl/_rels/workbook.xml.rels") else {
        return Ok(rels);
    };
    let mut xml = Reader::from_reader(BufReader::new(file));
    let mut buf = Vec::with_capacity(2048);

    loop {
        buf.clear();
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e))
                if e.local_name().as_ref() == b"Relationship" =>
            {
                let mut id = None;
                let mut target = None;
                for attr in e.attributes().flatten() {
                    match attr.key.local_name().as_ref() {
                        b"Id" => id = attr.unescape_value().ok().map(|v| v.into_owned()),
                        b"Target" => target = attr.unescape_value().ok().map(|v| v.into_owned()),
                        _ => {}
                    }
                }
                if let (Some(id), Some(target)) = (id, target) {
                    rels.insert(id, normalize_xl_target(&target));
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(TbpxError::Structure(format!(
                    "xlsx workbook.xml.rels parse error: {e}"
                )));
            }
        }
    }

    Ok(rels)
}

fn normalize_xl_target(target: &str) -> String {
    let trimmed = target.trim_start_matches('/');
    if trimmed.starts_with("xl/") {
        trimmed.to_owned()
    } else {
        format!("xl/{trimmed}")
    }
}

pub(crate) fn parse_workbook_xml<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    rels: &HashMap<String, String>,
) -> Result<(Vec<SheetInfo>, bool), TbpxError> {
    let file = archive
        .by_name("xl/workbook.xml")
        .map_err(|e| TbpxError::Structure(format!("missing xl/workbook.xml: {e}")))?;
    let mut xml = Reader::from_reader(BufReader::new(file));
    let mut buf = Vec::with_capacity(2048);
    let mut sheets = Vec::new();
    let mut is_date1904 = false;

    loop {
        buf.clear();
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e) | Event::Empty(e)) => match e.local_name().as_ref() {
                b"workbookPr" => {
                    for attr in e.attributes().flatten() {
                        if attr.key.local_name().as_ref() == b"date1904"
                            && let Ok(v) = attr.unescape_value()
                        {
                            is_date1904 = v.trim() == "1" || v.eq_ignore_ascii_case("true");
                        }
                    }
                }
                b"sheet" => {
                    let mut name = None;
                    let mut rel_id = None;
                    for attr in e.attributes().flatten() {
                        match attr.key.local_name().as_ref() {
                            b"name" => name = attr.unescape_value().ok().map(|v| v.into_owned()),
                            b"id" => rel_id = attr.unescape_value().ok().map(|v| v.into_owned()),
                            _ => {}
                        }
                    }
                    if let Some(name) = name {
                        let path = rel_id
                            .and_then(|rid| rels.get(&rid).cloned())
                            .unwrap_or_else(|| {
                                format!("xl/worksheets/sheet{}.xml", sheets.len() + 1)
                            });
                        sheets.push(SheetInfo { name, path });
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(TbpxError::Structure(format!(
                    "xlsx workbook.xml parse error: {e}"
                )));
            }
        }
    }

    Ok((sheets, is_date1904))
}

pub(crate) fn parse_shared_strings<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<Vec<String>, TbpxError> {
    let Ok(file) = archive.by_name("xl/sharedStrings.xml") else {
        return Ok(Vec::new());
    };
    let mut xml = Reader::from_reader(BufReader::new(file));
    xml.config_mut().trim_text(false);
    let mut buf = Vec::with_capacity(4096);

    let mut strings = Vec::new();
    let mut current = String::new();
    let mut in_si = false;
    let mut in_t = false;

    loop {
        buf.clear();
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                b"si" => {
                    in_si = true;
                    current.clear();
                }
                b"t" if in_si => in_t = true,
                _ => {}
            },
            Ok(Event::Empty(e)) if e.local_name().as_ref() == b"si" => {
                strings.push(String::new());
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                b"t" => in_t = false,
                b"si" => {
                    in_si = false;
                    strings.push(std::mem::take(&mut current));
                }
                _ => {}
            },
            Ok(Event::Text(e)) if in_si && in_t => {
                if let Ok(t) = e.unescape() {
                    current.push_str(&t);
                }
            }
            Ok(Event::CData(e)) if in_si && in_t => {
                current.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(TbpxError::Structure(format!(
                    "xlsx sharedStrings.xml parse error: {e}"
                )));
            }
        }
    }

    Ok(strings)
}

pub(crate) fn parse_date_styles<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> Result<HashSet<usize>, TbpxError> {
    let mut date_styles = HashSet::new();
    let Ok(file) = archive.by_name("xl/styles.xml") else {
        return Ok(date_styles);
    };
    let mut xml = Reader::from_reader(BufReader::new(file));
    let mut buf = Vec::with_capacity(4096);

    let mut custom_date_numfmts: HashSet<u32> = HashSet::new();
    let mut in_cell_xfs = false;
    let mut xf_index: usize = 0;

    loop {
        buf.clear();
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                b"cellXfs" => {
                    in_cell_xfs = true;
                    xf_index = 0;
                }
                b"numFmt" => record_custom_numfmt(&e, &mut custom_date_numfmts),
                b"xf" if in_cell_xfs => {
                    if is_date_xf(&e, &custom_date_numfmts) {
                        date_styles.insert(xf_index);
                    }
                    xf_index += 1;
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                b"numFmt" => record_custom_numfmt(&e, &mut custom_date_numfmts),
                b"xf" if in_cell_xfs => {
                    if is_date_xf(&e, &custom_date_numfmts) {
                        date_styles.insert(xf_index);
                    }
                    xf_index += 1;
                }
                _ => {}
            },
            Ok(Event::End(e)) if e.local_name().as_ref() == b"cellXfs" => {
                in_cell_xfs = false;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => {
                return Err(TbpxError::Structure(format!(
                    "xlsx styles.xml parse error: {e}"
                )));
            }
        }
    }

    Ok(date_styles)
}

fn record_custom_numfmt(e: &BytesStart<'_>, custom_date_numfmts: &mut HashSet<u32>) {
    let mut id: Option<u32> = None;
    let mut code: Option<String> = None;
    for attr in e.attributes().flatten() {
        match attr.key.local_name().as_ref() {
            b"numFmtId" => id = attr.unescape_value().ok().and_then(|v| v.parse().ok()),
            b"formatCode" => code = attr.unescape_value().ok().map(|v| v.into_owned()),
            _ => {}
        }
    }
    if let (Some(id), Some(code)) = (id, code)
        && is_date_format_code(&code)
    {
        custom_date_numfmts.insert(id);
    }
}

fn is_date_xf(e: &BytesStart<'_>, custom_date_numfmts: &HashSet<u32>) -> bool {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref() == b"numFmtId"
            && let Ok(v) = attr.unescape_value()
            && let Ok(id) = v.trim().parse::<u32>()
        {
            return is_builtin_date_numfmt(id) || custom_date_numfmts.contains(&id);
        }
    }
    false
}

#[inline]
const fn is_builtin_date_numfmt(id: u32) -> bool {
    matches!(id, 14..=22 | 27..=36 | 45..=47 | 50..=58)
}

fn is_date_format_code(code: &str) -> bool {
    let mut in_quotes = false;
    let mut in_brackets = false;
    let mut escaped = false;

    for ch in code.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '[' if !in_quotes => in_brackets = true,
            ']' if !in_quotes => in_brackets = false,
            'y' | 'Y' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' if !in_quotes && !in_brackets => {
                return true;
            }
            _ => {}
        }
    }
    false
}
