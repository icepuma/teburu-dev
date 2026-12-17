//! Native worksheet notes, tables, views and workbook property parts.
mod drawing;
use super::{
    BTreeMap, CellAddr, Limits, Link, MAIN, OoxmlResult, Package, PartName, REL, SheetEdits, attr,
    err, insert, text, worksheet_child_order,
};
pub use drawing::Drawing;
use teburu_core::RangeRef;

/// Legacy worksheet note.
#[derive(Clone, Debug)]
pub struct Note {
    /// Cell.
    pub addr: CellAddr,
    /// Author.
    pub author: String,
    /// Plain text.
    pub body: String,
    /// Initial visibility.
    pub visible: bool,
}
/// Simple table with a header row.
#[derive(Clone, Debug)]
pub struct Table {
    /// Unique table name.
    pub name: String,
    /// Cell range including headers.
    pub range: RangeRef,
    /// Column names in worksheet order.
    pub headers: Vec<String>,
}
/// Single sheet view.
#[derive(Clone, Debug)]
pub struct View {
    /// Freeze the split.
    pub frozen: bool,
    /// Horizontal and vertical split.
    pub split: (u32, u32),
    /// Scroll origin.
    pub top_left: CellAddr,
    /// Selected cell.
    pub active: CellAddr,
    /// Zoom percentage.
    pub zoom: i32,
    /// Right to left display.
    pub rtl: bool,
}

fn view_xml(view: &View) -> OoxmlResult<String> {
    if !(10..=400).contains(&view.zoom) {
        return Err(err("invalid zoom"));
    }
    let mut xml = format!(
        "<sheetViews><sheetView workbookViewId=\"0\" zoomScale=\"{}\" rightToLeft=\"{}\" topLeftCell=\"{}\">",
        view.zoom,
        u8::from(view.rtl),
        view.top_left.to_a1()
    );
    let (x, y) = view.split;
    let pane = match (x > 0, y > 0) {
        (true, true) => "bottomRight",
        (false, true) => "bottomLeft",
        (true, false) => "topRight",
        _ => "topLeft",
    };
    if x != 0 || y != 0 {
        let origin = CellAddr::new(y.saturating_add(1), x.saturating_add(1))
            .map_err(|_| err("invalid split"))?;
        let state = if view.frozen { "frozen" } else { "split" };
        xml.push_str(&format!("<pane xSplit=\"{x}\" ySplit=\"{y}\" activePane=\"{pane}\" state=\"{state}\" topLeftCell=\"{}\"/>",origin.to_a1()));
    }
    let a = view.active.to_a1();
    xml.push_str(&format!(
        "<selection pane=\"{pane}\" activeCell=\"{a}\" sqref=\"{a}\"/></sheetView></sheetViews>"
    ));
    Ok(xml)
}

impl SheetEdits {
    pub(super) fn write_objects(
        &self,
        p: &mut Package,
        k: &PartName,
        l: &Limits,
        index: usize,
        table_id: &mut usize,
    ) -> OoxmlResult<()> {
        if let Some(view) = &self.view {
            insert(
                p,
                k,
                l,
                "sheetViews",
                &view_xml(view)?,
                worksheet_child_order,
            )?;
        }
        if let Some(rgb) = self.tab {
            insert(
                p,
                k,
                l,
                "sheetPr",
                &format!("<sheetPr><tabColor rgb=\"FF{rgb:06X}\"/></sheetPr>"),
                worksheet_child_order,
            )?;
        }
        if !self.notes.is_empty() {
            notes(p, k, l, index, &self.notes)?;
        }
        if !self.drawings.is_empty() {
            drawing::write(p, k, l, index, &self.drawings)?;
        }
        if !self.tables.is_empty() {
            let mut list = format!(
                "<tableParts xmlns:r=\"{REL}\" count=\"{}\">",
                self.tables.len()
            );
            for table in &self.tables {
                *table_id += 1;
                let id = *table_id;
                let label = attr(&table.name)?;
                let area = format!(
                    "{}:{}",
                    table.range.top_left().to_a1(),
                    table.range.bottom_right().to_a1()
                );
                if table.headers.len() != table.range.col_count() as usize {
                    return Err(err("table column mismatch"));
                }
                let mut xml = format!(
                    "<table xmlns=\"{MAIN}\" id=\"{id}\" name=\"{label}\" displayName=\"{label}\" ref=\"{area}\" totalsRowShown=\"0\"><autoFilter ref=\"{area}\"/><tableColumns count=\"{}\">",
                    table.headers.len()
                );
                for (n, h) in table.headers.iter().enumerate() {
                    xml.push_str(&format!(
                        "<tableColumn id=\"{}\" name=\"{}\"/>",
                        n + 1,
                        attr(h)?
                    ));
                }
                xml.push_str("</tableColumns></table>");
                let rid = format!("rTeburuTable{id}");
                list.push_str(&format!("<tablePart r:id=\"{rid}\"/>"));
                Link {
                    source: Some(k),
                    path: format!("xl/tables/table{id}.xml"),
                    id: rid,
                    kind: "table",
                    mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml",
                }
                .add(p, l, xml)?;
            }
            list.push_str("</tableParts>");
            insert(p, k, l, "tableParts", &list, worksheet_child_order)?;
        }
        Ok(())
    }
}

fn notes(
    p: &mut Package,
    k: &PartName,
    l: &Limits,
    index: usize,
    notes: &[Note],
) -> OoxmlResult<()> {
    let mut comments = format!("<comments xmlns=\"{MAIN}\"><authors>");
    for n in notes {
        comments.push_str(&format!("<author>{}</author>", text(&n.author)?));
    }
    comments.push_str("</authors><commentList>");
    let mut vml = String::from(
        r##"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><v:shapetype id="_x0000_t202" coordsize="21600,21600" o:spt="202" path="m,l,21600r21600,l21600,xe"><v:stroke joinstyle="miter"/><v:path gradientshapeok="t" o:connecttype="rect"/></v:shapetype>"##,
    );
    for (i, n) in notes.iter().enumerate() {
        comments.push_str(&format!("<comment ref=\"{}\" authorId=\"{i}\"><text><t xml:space=\"preserve\">{}</t></text></comment>",n.addr.to_a1(),text(&n.body)?));
        let visibility = if n.visible { "visible" } else { "hidden" };
        vml.push_str(&format!(r##"<v:shape id="_x0000_s{}" type="#_x0000_t202" style="position:absolute;width:108pt;height:60pt;visibility:{visibility}" fillcolor="#ffffe1"><v:textbox><div/></v:textbox><x:ClientData ObjectType="Note"><x:MoveWithCells/><x:SizeWithCells/><x:Row>{}</x:Row><x:Column>{}</x:Column>{}</x:ClientData></v:shape>"##,1025+i,n.addr.row()-1,n.addr.col()-1,if n.visible{"<x:Visible/>"}else{""}));
    }
    comments.push_str("</commentList></comments>");
    vml.push_str("</xml>");
    Link {
        source: Some(k),
        path: format!("xl/comments{index}.xml"),
        id: "rTeburuNotes".into(),
        kind: "comments",
        mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml",
    }
    .add(p, l, comments)?;
    Link {
        source: Some(k),
        path: format!("xl/drawings/vmlDrawing{index}.vml"),
        id: "rTeburuVml".into(),
        kind: "vmlDrawing",
        mime: "application/vnd.openxmlformats-officedocument.vmlDrawing",
    }
    .add(p, l, vml)?;
    insert(
        p,
        k,
        l,
        "legacyDrawing",
        &format!("<legacyDrawing xmlns:r=\"{REL}\" r:id=\"rTeburuVml\"/>"),
        worksheet_child_order,
    )
}

pub(super) fn properties(
    p: &mut Package,
    l: &Limits,
    props: &BTreeMap<String, String>,
) -> OoxmlResult<()> {
    let mut core = String::new();
    let mut app = String::new();
    for (name, value) in props {
        let key = match name.as_str() {
            "Title" => "dc:title",
            "Subject" => "dc:subject",
            "Author" => "dc:creator",
            "Keywords" => "cp:keywords",
            "Comments" => "dc:description",
            "Category" => "cp:category",
            "LastAuthor" => "cp:lastModifiedBy",
            "RevisionNumber" => "cp:revision",
            "Company" => "Company",
            "Manager" => "Manager",
            _ => return Err(err("unsupported document property")),
        };
        let target = if key.contains(':') {
            &mut core
        } else {
            &mut app
        };
        target.push_str(&format!("<{key}>{}</{key}>", text(value)?));
    }
    if !core.is_empty() {
        Link{source:None,path:"docProps/core.xml".into(),id:"rTeburuCore".into(),kind:"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",mime:"application/vnd.openxmlformats-package.core-properties+xml"}.add(p,l,format!("<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">{core}</cp:coreProperties>"))?;
    }
    if !app.is_empty() {
        Link{source:None,path:"docProps/app.xml".into(),id:"rTeburuApp".into(),kind:"extended-properties",mime:"application/vnd.openxmlformats-officedocument.extended-properties+xml"}.add(p,l,format!("<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\">{app}</Properties>"))?;
    }
    Ok(())
}
