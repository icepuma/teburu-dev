use super::{
    BTreeMap, CalcSettingsFixture, CellAddr, CellContentFixture, CellFixture, CellValue,
    CommentFixture, ConditionalFormattingFixture, DataValidationFixture, FormulaFixture,
    FormulaFixtureKind, HyperlinkFixture, OoxmlResult, RichTextRun, SheetFixtureBuilder, SheetKind,
    SheetVisibility, TableFixture, parse_addr, xml_escape_attr,
};

impl CalcSettingsFixture {
    /// Creates default calculation settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl CellFixture {
    pub(super) fn value(value: CellValue) -> Self {
        Self {
            content: CellContentFixture::Value(value),
            style_index: None,
            metadata_cm: None,
            metadata_vm: None,
        }
    }

    pub(super) fn is_renderable(&self) -> bool {
        !matches!(&self.content, CellContentFixture::Value(CellValue::Empty))
            || self.style_index.is_some()
            || self.metadata_cm.is_some()
            || self.metadata_vm.is_some()
    }
}

impl SheetFixtureBuilder {
    pub(super) fn new(
        name: impl Into<String>,
        kind: SheetKind,
        visibility: SheetVisibility,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            visibility,
            cells: BTreeMap::new(),
            comments: Vec::new(),
            drawing_chart: false,
            tables: Vec::new(),
            data_validations: Vec::new(),
            conditional_formattings: Vec::new(),
            hyperlinks: Vec::new(),
            merged_cells: Vec::new(),
            auto_filter: None,
            pivot_tables: Vec::new(),
            query_tables: Vec::new(),
            ext_lst: None,
        }
    }

    /// Returns the sheet name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the sheet kind.
    #[must_use]
    pub const fn kind(&self) -> SheetKind {
        self.kind
    }

    /// Returns the sheet visibility.
    #[must_use]
    pub const fn visibility(&self) -> SheetVisibility {
        self.visibility
    }

    fn cell_mut_or_create(&mut self, addr: CellAddr) -> &mut CellFixture {
        self.cells
            .entry(addr)
            .or_insert_with(|| CellFixture::value(CellValue::Empty))
    }

    /// Sets a scalar cell value (`CellValue::Empty` clears the stored cell).
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_value(&mut self, addr: &str, value: CellValue) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        if value.is_empty() {
            self.cells.remove(&addr);
        } else {
            self.cells.insert(addr, CellFixture::value(value));
        }
        Ok(())
    }

    /// Sets the style index (`s` attribute) on a cell, creating a styled blank
    /// cell if necessary.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_style_index(&mut self, addr: &str, style_index: Option<u32>) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cell_mut_or_create(addr).style_index = style_index;
        Ok(())
    }

    /// Sets cell metadata attributes `cm` and `vm`.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_cell_metadata(
        &mut self,
        addr: &str,
        cm: Option<u32>,
        vm: Option<u32>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        let cell = self.cell_mut_or_create(addr);
        cell.metadata_cm = cm;
        cell.metadata_vm = vm;
        Ok(())
    }

    /// Sets a normal formula cell without a cached value.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_formula(&mut self, addr: &str, formula: impl Into<String>) -> OoxmlResult<()> {
        self.set_formula_cached(addr, formula, None)
    }

    /// Sets a normal formula cell with an optional cached result.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_formula_cached(
        &mut self,
        addr: &str,
        formula: impl Into<String>,
        cached: Option<CellValue>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Normal,
                    cached,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a shared-string cell referencing `shared_index` in the workbook
    /// shared-strings table.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_shared_string(&mut self, addr: &str, shared_index: usize) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::SharedString(shared_index),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a rich inline string cell.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_inline_rich_string(&mut self, addr: &str, runs: &[RichTextRun]) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::InlineRich(runs.to_vec()),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a shared-formula master cell (`t="shared"` with `ref`, `si`, and
    /// formula text).
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_shared_formula_master(
        &mut self,
        addr: &str,
        shared_index: u32,
        ref_range: &str,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Shared {
                        index: shared_index,
                        ref_range: Some(ref_range.to_owned()),
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a shared-formula member cell (`t="shared"` with `si` and optional
    /// cached value).
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_shared_formula_member(
        &mut self,
        addr: &str,
        shared_index: u32,
        cached: Option<CellValue>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: String::new(),
                    kind: FormulaFixtureKind::Shared {
                        index: shared_index,
                        ref_range: None,
                    },
                    cached,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a legacy array formula cell (`t="array"` with `ref`).
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_array_formula(
        &mut self,
        addr: &str,
        ref_range: &str,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Array {
                        ref_range: Some(ref_range.to_owned()),
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a data-table formula cell (`t="dataTable"`).
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_data_table_formula(
        &mut self,
        addr: &str,
        ref_range: &str,
        two_dimensional: bool,
        row_input: bool,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::DataTable {
                        ref_range: Some(ref_range.to_owned()),
                        two_dimensional,
                        row_input,
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Sets a dynamic-array formula cell (`t="dynamic"` with `ref`).
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn set_dynamic_array_formula(
        &mut self,
        addr: &str,
        ref_range: &str,
        formula: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?;
        self.cells.insert(
            addr,
            CellFixture {
                content: CellContentFixture::Formula(FormulaFixture {
                    raw_text: formula.into(),
                    kind: FormulaFixtureKind::Dynamic {
                        ref_range: Some(ref_range.to_owned()),
                    },
                    cached: None,
                }),
                style_index: None,
                metadata_cm: None,
                metadata_vm: None,
            },
        );
        Ok(())
    }

    /// Adds a legacy cell comment; the build generates a comments part and VML
    /// legacy-drawing skeleton.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn add_comment(
        &mut self,
        addr: &str,
        author: impl Into<String>,
        text: impl Into<String>,
    ) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?.to_string();
        self.comments.push(CommentFixture {
            addr,
            author: author.into(),
            text: text.into(),
        });
        Ok(())
    }

    /// Enables a drawing + chart skeleton for this sheet.
    pub fn enable_drawing_chart(&mut self) {
        self.drawing_chart = true;
    }

    /// Appends a table fixture.
    pub fn add_table(&mut self, table: TableFixture) {
        self.tables.push(table);
    }

    /// Appends a data-validation fixture.
    pub fn add_data_validation(&mut self, validation: DataValidationFixture) {
        self.data_validations.push(validation);
    }

    /// Appends a list data-validation fixture.
    pub fn add_list_data_validation(&mut self, sqref: &str, formula1: &str) {
        self.data_validations
            .push(DataValidationFixture::list(sqref, formula1));
    }

    /// Appends a conditional-formatting fixture.
    pub fn add_conditional_formatting(&mut self, formatting: ConditionalFormattingFixture) {
        self.conditional_formattings.push(formatting);
    }

    /// Adds an external hyperlink at `addr` targeting `target`.
    ///
    /// # Errors
    ///
    /// Returns [`crate::OoxmlError::InvalidWorksheet`] for an invalid A1 address.
    pub fn add_hyperlink(&mut self, addr: &str, target: &str) -> OoxmlResult<()> {
        let addr = parse_addr(addr)?.to_string();
        self.hyperlinks.push(HyperlinkFixture {
            addr,
            target: target.to_owned(),
        });
        Ok(())
    }

    /// Sets merged cell ranges (for example `["A1:B1", "C2:D3"]`).
    pub fn set_merged_cells(&mut self, ranges: &[&str]) {
        self.merged_cells = ranges.iter().map(|range| (*range).to_owned()).collect();
    }

    /// Appends one merged cell range.
    pub fn add_merged_cell(&mut self, range: &str) {
        self.merged_cells.push(range.to_owned());
    }

    /// Sets the worksheet auto-filter reference range.
    pub fn set_auto_filter(&mut self, range: &str) {
        self.auto_filter = Some(range.to_owned());
    }

    /// Adds a pivot-table skeleton (and its pivot-cache parts) for this sheet.
    pub fn add_pivot_table(&mut self, name: &str) {
        self.pivot_tables.push(name.to_owned());
    }

    /// Adds a query-table skeleton linked to the workbook connections part.
    pub fn add_query_table(&mut self, name: &str) {
        self.query_tables.push(name.to_owned());
    }

    /// Sets the raw inner XML of the worksheet `<extLst>` element. The caller
    /// supplies one or more `<ext>` child elements.
    pub fn set_ext_lst(&mut self, inner_xml: &str) {
        self.ext_lst = Some(inner_xml.to_owned());
    }

    /// Convenience wrapper appending an unknown `<ext uri="...">body</ext>`
    /// child to the worksheet `extLst`.
    pub fn add_extension(&mut self, uri: &str, body_xml: &str) {
        let entry = format!(r#"<ext uri="{}">{}</ext>"#, xml_escape_attr(uri), body_xml);
        match &mut self.ext_lst {
            Some(existing) => existing.push_str(&entry),
            None => self.ext_lst = Some(entry),
        }
    }
}
