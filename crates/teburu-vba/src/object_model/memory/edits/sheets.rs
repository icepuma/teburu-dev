//! Keep worksheet-owned metadata and formula qualifiers together during local edits.
use super::{MemoryWorkbook, ObjectError, SheetName, vba_error};

impl MemoryWorkbook {
    pub(super) fn activate_local(&mut self, name: &str) {
        self.active_sheet = name.to_string();
        if let Some(window) = self.windows.first_mut() {
            window.active_sheet = name.to_string();
        }
    }

    fn sheet_metadata(&mut self, old: &str, new: Option<&str>, copy: bool) {
        macro_rules! keyed {
            ($map:ident $(,$field:tt)?) => {{
                let mut entries=Vec::new();
                self.$map.retain(|key,value|{
                    let mut target=key.clone();
                    let sheet:&mut String=&mut target$(.$field)?;
                    if !sheet.eq_ignore_ascii_case(old){return true}
                    if let Some(name)=new{
                        *sheet=name.into();
                        entries.push((target,value.clone()));
                    }
                    copy
                });
                self.$map.extend(entries);
            }}
        }
        keyed!(interiors, 0);
        keyed!(fonts, 0);
        keyed!(borders, 0);
        keyed!(number_formats, 0);
        keyed!(validations, 0);
        keyed!(format_conditions, 0);
        keyed!(sheet_protections);
        keyed!(auto_filters);
        keyed!(charts);
        if !copy {
            for w in &mut self.windows {
                if w.active_sheet.eq_ignore_ascii_case(old) {
                    w.active_sheet = new.unwrap_or(&self.active_sheet).into();
                }
            }
        }
        for (sheet, charts) in &mut self.charts {
            if copy && Some(sheet.as_str()) != new {
                continue;
            }
            for chart in charts {
                if let Some((source, _)) = &mut chart.source
                    && source.eq_ignore_ascii_case(old)
                {
                    if let Some(name) = new {
                        *source = name.into();
                    } else {
                        chart.source = None;
                        chart.series_count = 0;
                    }
                }
            }
        }
    }

    pub(super) fn rewrite_sheet(&mut self, old: &str, new: &SheetName) -> Result<(), ObjectError> {
        self.rewrite_formulas(old, Some(new))?;
        let name = new.as_str();
        for table in &mut self.tables {
            if table.sheet.eq_ignore_ascii_case(old) {
                table.sheet = name.into();
            }
        }
        for n in &mut self.names {
            if let Some(scope) = &mut n.scope_sheet
                && scope.eq_ignore_ascii_case(old)
            {
                *scope = name.into();
            }
        }
        if self.active_sheet.eq_ignore_ascii_case(old) {
            self.active_sheet = name.into();
        }
        self.sheet_metadata(old, Some(name), false);
        Ok(())
    }

    pub(super) fn duplicate_sheet(&mut self, index: usize, pos: usize) -> Result<(), ObjectError> {
        let mut sheet = self.sheets[index].clone();
        let old = sheet.name.clone();
        if self.sheets.len() >= 1024 {
            return Err(vba_error(7, "Local worksheet limit exceeded"));
        }
        if self
            .tables
            .iter()
            .any(|t| t.sheet.eq_ignore_ascii_case(&old))
        {
            return Err(vba_error(1004, "Copy would duplicate table identities"));
        }
        let mut n = 2;
        loop {
            let suffix = format!(" ({n})");
            let prefix: String = old.chars().take(31 - suffix.len()).collect();
            sheet.name = format!("{prefix}{suffix}");
            if self.sheet_index(&sheet.name).is_none() {
                break;
            }
            n += 1;
        }
        let name = sheet.name.clone();
        let valid = SheetName::new(&name).map_err(|e| vba_error(1004, e.to_string()))?;
        for cell in sheet.cells.values_mut() {
            if let Some(formula) = &mut cell.formula {
                rewrite(formula, &old, Some(&valid))?;
            }
        }
        let mut names = Vec::new();
        for item in &self.names {
            if item
                .scope_sheet
                .as_ref()
                .is_some_and(|s| s.eq_ignore_ascii_case(&old))
            {
                let mut item = item.clone();
                item.scope_sheet = Some(name.clone());
                rewrite(&mut item.refers_to, &old, Some(&valid))?;
                names.push(item);
            }
        }
        self.names.extend(names);
        self.sheet_metadata(&old, Some(&name), true);
        self.rewrite_rules(&old, Some(&valid), Some(&name))?;
        if sheet.visibility == "visible" {
            self.activate_local(&name);
        }
        self.sheets.insert(pos, sheet);
        Ok(())
    }

    pub(super) fn remove_sheet(&mut self, index: usize) -> Result<(), ObjectError> {
        let old = self.sheets.remove(index).name;
        let visible = self
            .sheets
            .iter()
            .find(|s| s.visibility == "visible")
            .ok_or_else(|| vba_error(1004, "Keep one visible sheet"))?;
        if self.active_sheet.eq_ignore_ascii_case(&old) {
            self.active_sheet = visible.name.clone();
        }
        if self
            .tables
            .iter()
            .any(|t| t.sheet.eq_ignore_ascii_case(&old))
        {
            return Err(vba_error(1004, "Remove the sheet's tables first"));
        }
        self.names.retain(|item| {
            item.scope_sheet
                .as_ref()
                .is_none_or(|s| !s.eq_ignore_ascii_case(&old))
        });
        self.sheet_metadata(&old, None, false);
        self.rewrite_formulas(&old, None)
    }

    fn rewrite_formulas(&mut self, old: &str, new: Option<&SheetName>) -> Result<(), ObjectError> {
        for cell in self.sheets.iter_mut().flat_map(|s| s.cells.values_mut()) {
            if let Some(formula) = &mut cell.formula {
                rewrite(formula, old, new)?;
            }
        }
        for n in &mut self.names {
            rewrite(&mut n.refers_to, old, new)?;
        }
        for col in self.tables.iter_mut().flat_map(|t| &mut t.columns) {
            if let Some(f) = &mut col.calculated_formula {
                rewrite(f, old, new)?;
            }
        }
        self.rewrite_rules(old, new, None)
    }

    fn rewrite_rules(
        &mut self,
        old: &str,
        new: Option<&SheetName>,
        only: Option<&str>,
    ) -> Result<(), ObjectError> {
        for ((sheet, _), rule) in &mut self.validations {
            if only.is_some_and(|s| s != sheet) {
                continue;
            }
            rewrite(&mut rule.formula1, old, new)?;
            if let Some(f) = &mut rule.formula2 {
                rewrite(f, old, new)?;
            }
        }
        for ((sheet, _), rules) in &mut self.format_conditions {
            if only.is_some_and(|s| s != sheet) {
                continue;
            }
            for rule in rules {
                for f in rule.formula1.iter_mut().chain(&mut rule.formula2) {
                    rewrite(f, old, new)?;
                }
            }
        }
        Ok(())
    }
}

fn rewrite(text: &mut String, old: &str, new: Option<&SheetName>) -> Result<(), ObjectError> {
    teburu_calc::translate::rewrite_sheet_qualifier(text, old, new)
        .map_err(|e| vba_error(1004, e.to_string()))
}
