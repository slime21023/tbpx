mod metadata;
mod serial_date;
mod sheet;

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Seek};

use quick_xml::Reader;
use zip::ZipArchive;

use crate::ir::TbpxError;

pub use metadata::SheetInfo;
pub use serial_date::{format_excel_serial_date, parse_cell_ref, MergeRange};
pub use sheet::{XlsxOptions, XlsxSheetReader};

/// Two-pass streaming `.xlsx` workbook handle.
///
/// Loads lightweight workbook metadata (`workbook.xml`, `sharedStrings.xml`, `styles.xml`)
/// once on open, then streams individual worksheets via [`open_sheet_by_name`](Self::open_sheet_by_name)
/// or [`open_sheet_by_index`](Self::open_sheet_by_index) in constant row memory.
pub struct XlsxWorkbook<R: Read + Seek> {
    archive: ZipArchive<R>,
    sheets: Vec<SheetInfo>,
    shared_strings: Vec<String>,
    date_style_indices: HashSet<usize>,
    is_date1904: bool,
}

impl<R: Read + Seek> XlsxWorkbook<R> {
    /// Open an `.xlsx` archive and parse workbook-level metadata.
    pub fn open(reader: R) -> Result<Self, TbpxError> {
        let mut archive = ZipArchive::new(reader)
            .map_err(|e| TbpxError::Structure(format!("invalid xlsx zip archive: {e}")))?;

        let rels = metadata::parse_workbook_rels(&mut archive)?;
        let (sheets, is_date1904) = metadata::parse_workbook_xml(&mut archive, &rels)?;
        let shared_strings = metadata::parse_shared_strings(&mut archive)?;
        let date_style_indices = metadata::parse_date_styles(&mut archive)?;

        Ok(Self {
            archive,
            sheets,
            shared_strings,
            date_style_indices,
            is_date1904,
        })
    }

    /// List all worksheet metadata entries in workbook order.
    #[inline]
    pub fn sheets(&self) -> &[SheetInfo] {
        &self.sheets
    }

    /// List all worksheet names in workbook order.
    pub fn sheet_names(&self) -> Vec<&str> {
        self.sheets.iter().map(|s| s.name.as_str()).collect()
    }

    /// Open a worksheet by 0-based index using the two-pass streaming strategy.
    pub fn open_sheet_by_index(
        &mut self,
        index: usize,
        opts: XlsxOptions,
    ) -> Result<XlsxSheetReader<'_, R>, TbpxError> {
        let sheet_path = self
            .sheets
            .get(index)
            .ok_or_else(|| {
                TbpxError::Structure(format!(
                    "sheet index {index} out of range (workbook has {} sheets)",
                    self.sheets.len()
                ))
            })?
            .path
            .clone();

        self.open_sheet_path(&sheet_path, opts)
    }

    /// Open a worksheet by exact name using the two-pass streaming strategy.
    pub fn open_sheet_by_name(
        &mut self,
        name: &str,
        opts: XlsxOptions,
    ) -> Result<XlsxSheetReader<'_, R>, TbpxError> {
        let sheet_path = self
            .sheets
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| TbpxError::Structure(format!("sheet {name:?} not found")))?
            .path
            .clone();

        self.open_sheet_path(&sheet_path, opts)
    }

    fn open_sheet_path(
        &mut self,
        sheet_path: &str,
        opts: XlsxOptions,
    ) -> Result<XlsxSheetReader<'_, R>, TbpxError> {
        // Pass 1: Scan `<mergeCells>` metadata without loading `<sheetData>` into memory
        let merges = if opts.expand_merged_cells {
            metadata::scan_merge_cells(&mut self.archive, sheet_path)?
        } else {
            Vec::new()
        };

        let mut merges_by_start_row: HashMap<u64, Vec<MergeRange>> = HashMap::new();
        for m in merges {
            merges_by_start_row.entry(m.start_row).or_default().push(m);
        }

        // Pass 2: Open streaming XML reader over the worksheet entry
        let file = self.archive.by_name(sheet_path).map_err(|e| {
            TbpxError::Structure(format!("failed to open sheet entry {sheet_path:?}: {e}"))
        })?;
        let mut xml = Reader::from_reader(BufReader::new(file));
        xml.config_mut().trim_text(false);

        Ok(XlsxSheetReader::new(
            xml,
            &self.shared_strings,
            &self.date_style_indices,
            self.is_date1904,
            opts,
            merges_by_start_row,
        ))
    }
}
