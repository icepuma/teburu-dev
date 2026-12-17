//! Native rules and filter descriptors.
use super::{
    Limits, OoxmlResult, Package, PartName, SheetEdits, attr, err, formula, insert,
    worksheet_child_order,
};
use teburu_core::RangeRef;

/// Validation on one contiguous range.
#[derive(Clone, Debug)]
pub struct Validation {
    /// Target.
    pub range: RangeRef,
    /// Excel validation type and comparison.
    pub kind: i32,
    /// Comparison constant.
    pub operator: i32,
    /// Lower and upper bounds.
    pub formulas: [Option<String>; 2],
    /// Allow empty values.
    pub blank: bool,
    /// Show list dropdown.
    pub dropdown: bool,
    /// Prompt, title, error, error title.
    pub messages: [Option<String>; 4],
    /// Input and error display flags.
    pub show: [bool; 2],
    /// Stop, warning or information.
    pub error_style: i32,
}
/// Native conditional format.
#[derive(Clone, Debug)]
pub struct Condition {
    /// Conditional font, number format and fill.
    pub differential: super::DirectStyle,
    /// Target.
    pub range: RangeRef,
    /// Rule constant.
    pub kind: i32,
    /// Comparison constant.
    pub operator: Option<i32>,
    /// Formulas in order.
    pub formulas: Vec<String>,
    /// Stop evaluating on success.
    pub stop: bool,
    /// Priority.
    pub priority: i32,
    /// Number of colors in a gradient.
    pub points: Option<u8>,
}
type FilterField = (i32, Option<String>, Option<String>, bool, bool);

/// Filter column values. Field indices are one-based.
#[derive(Clone, Debug)]
pub struct Filter {
    /// Header and data.
    pub range: RangeRef,
    /// Field, first and second criterion, AND flag and display flag.
    pub fields: Vec<FilterField>,
}
fn operator(code: i32) -> OoxmlResult<&'static str> {
    [
        "",
        "between",
        "notBetween",
        "equal",
        "notEqual",
        "greaterThan",
        "lessThan",
        "greaterThanOrEqual",
        "lessThanOrEqual",
    ]
    .get(code as usize)
    .copied()
    .filter(|s| !s.is_empty())
    .ok_or_else(|| err("invalid comparison"))
}
fn area(r: RangeRef) -> String {
    format!("{}:{}", r.top_left().to_a1(), r.bottom_right().to_a1())
}
impl Validation {
    fn xml(&self) -> OoxmlResult<String> {
        let kind = [
            "none",
            "whole",
            "decimal",
            "list",
            "date",
            "time",
            "textLength",
            "custom",
        ]
        .get(self.kind as usize)
        .ok_or_else(|| err("invalid validation type"))?;
        let style = ["stop", "warning", "information"]
            .get(self.error_style as usize)
            .ok_or_else(|| err("invalid alert style"))?;
        let mut xml = format!(
            "<dataValidation type=\"{kind}\" sqref=\"{}\" allowBlank=\"{}\" showDropDown=\"{}\" showInputMessage=\"{}\" showErrorMessage=\"{}\" errorStyle=\"{style}\"",
            area(self.range),
            u8::from(self.blank),
            u8::from(!self.dropdown),
            u8::from(self.show[0]),
            u8::from(self.show[1])
        );
        if !matches!(self.kind, 0 | 3 | 7) {
            xml.push_str(&format!(" operator=\"{}\"", operator(self.operator)?));
        }
        for (key, v) in ["prompt", "promptTitle", "error", "errorTitle"]
            .iter()
            .zip(&self.messages)
        {
            if let Some(s) = v {
                xml.push_str(&format!(" {key}=\"{}\"", attr(s)?));
            }
        }
        xml.push('>');
        for (index, f) in self.formulas.iter().enumerate() {
            if let Some(s) = f
                && !s.is_empty()
            {
                let n = index + 1;
                let v = if self.kind == 3 && !s.starts_with(['=', '"']) {
                    format!("&quot;{}&quot;", formula(&s.replace('"', "\"\""))?)
                } else {
                    formula(s)?
                };
                xml.push_str(&format!("<formula{n}>{v}</formula{n}>"));
            }
        }
        xml.push_str("</dataValidation>");
        Ok(xml)
    }
}
impl Condition {
    fn xml(&self, styles: &mut super::styles::Catalog) -> OoxmlResult<String> {
        let kind = match self.kind {
            1 => "cellIs",
            2 => "expression",
            3 => "colorScale",
            4 => "dataBar",
            6 => "iconSet",
            _ => return Err(err("unsupported rule")),
        };
        let mut xml = format!(
            "<conditionalFormatting sqref=\"{}\"><cfRule type=\"{kind}\" priority=\"{}\" stopIfTrue=\"{}\"",
            area(self.range),
            self.priority,
            u8::from(self.stop)
        );
        if let Some(id) = styles.differential(&self.differential)? {
            xml.push_str(&format!(r#" dxfId="{id}""#));
        }
        if self.kind == 1 {
            xml.push_str(&format!(
                " operator=\"{}\"",
                operator(self.operator.ok_or_else(|| err("missing operator"))?)?
            ));
        }
        xml.push('>');
        match self.kind{
            3=>{
                let three=self.points==Some(3);
                xml.push_str("<colorScale><cfvo type=\"min\"/>");
                if three{xml.push_str("<cfvo type=\"percentile\" val=\"50\"/>");}
                xml.push_str("<cfvo type=\"max\"/><color rgb=\"FFF8696B\"/>");
                if three{xml.push_str("<color rgb=\"FFFFEB84\"/>");}
                xml.push_str("<color rgb=\"FF63BE7B\"/></colorScale>");
            }
            4=>xml.push_str("<dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FF638EC6\"/></dataBar>"),
            6=>xml.push_str("<iconSet iconSet=\"3TrafficLights1\"><cfvo type=\"percent\" val=\"0\"/><cfvo type=\"percent\" val=\"33\"/><cfvo type=\"percent\" val=\"67\"/></iconSet>"),
            _=>for f in &self.formulas{xml.push_str(&format!("<formula>{}</formula>",formula(f)?));}
        }
        xml.push_str("</cfRule></conditionalFormatting>");
        Ok(xml)
    }
}
impl Filter {
    fn xml(&self) -> OoxmlResult<String> {
        let mut xml = format!("<autoFilter ref=\"{}\">", area(self.range));
        for (field, first, second, and, show) in &self.fields {
            if *field < 1 || *field as u32 > self.range.col_count() {
                return Err(err("invalid filter column"));
            }
            xml.push_str(&format!(
                "<filterColumn colId=\"{}\" showButton=\"{}\">",
                field - 1,
                u8::from(*show)
            ));
            if first.is_some() {
                xml.push_str(&format!("<customFilters and=\"{}\">", u8::from(*and)));
                for value in [first, second].into_iter().flatten() {
                    let (op, raw) = [
                        ("<>", 4),
                        (">=", 7),
                        ("<=", 8),
                        (">", 5),
                        ("<", 6),
                        ("=", 3),
                    ]
                    .into_iter()
                    .find_map(|(prefix, code)| value.strip_prefix(prefix).map(|s| (code, s)))
                    .unwrap_or((3, value));
                    xml.push_str(&format!(
                        "<customFilter operator=\"{}\" val=\"{}\"/>",
                        operator(op)?,
                        attr(raw)?
                    ));
                }
                xml.push_str("</customFilters>");
            }
            xml.push_str("</filterColumn>");
        }
        xml.push_str("</autoFilter>");
        Ok(xml)
    }
}
impl SheetEdits {
    pub(super) fn write_rules(
        &self,
        p: &mut Package,
        k: &PartName,
        l: &Limits,
        styles: &mut super::styles::Catalog,
    ) -> OoxmlResult<()> {
        let mut add = |name, body: &str| insert(p, k, l, name, body, worksheet_child_order);
        if !self.validations.is_empty() {
            let mut s = format!("<dataValidations count=\"{}\">", self.validations.len());
            for rule in &self.validations {
                s.push_str(&rule.xml()?);
            }
            s.push_str("</dataValidations>");
            add("dataValidations", &s)?;
        }
        if !self.conditions.is_empty() {
            let mut s = String::new();
            for rule in &self.conditions {
                s.push_str(&rule.xml(styles)?);
            }
            add("conditionalFormatting", &s)?;
        }
        if let Some(filter) = &self.filter {
            add("autoFilter", &filter.xml()?)?;
        }
        if !self.protection.is_empty() {
            let mut s = String::from("<sheetProtection");
            for (key, val) in &self.protection {
                if !matches!(
                    *key,
                    "sheet"
                        | "scenarios"
                        | "objects"
                        | "formatCells"
                        | "formatRows"
                        | "formatColumns"
                        | "insertRows"
                        | "insertColumns"
                        | "sort"
                        | "autoFilter"
                        | "pivotTables"
                ) {
                    return Err(err("unknown protection attribute"));
                }
                s.push_str(&format!(" {key}=\"{}\"", u8::from(*val)));
            }
            s.push_str("/>");
            add("sheetProtection", &s)?;
        }
        Ok(())
    }
}
