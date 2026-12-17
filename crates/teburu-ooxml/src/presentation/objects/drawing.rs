//! Absolute, point-based anchors for simple drawing objects.
use super::{
    Limits, Link, OoxmlResult, Package, PartName, REL, attr, err, insert, text,
    worksheet_child_order,
};
use teburu_core::RangeRef;

type ChartSpec = (i32, Option<(String, RangeRef, bool)>);

/// Shape or chart in worksheet coordinates.
#[derive(Clone, Debug)]
pub struct Drawing {
    /// Object name.
    pub name: String,
    /// Left, top, width, height in points.
    pub bounds: [f64; 4],
    /// Visibility.
    pub visible: bool,
    /// Shape text or chart title.
    pub label: String,
    /// Description.
    pub description: String,
    /// Solid RGB fill.
    pub fill: Option<u32>,
    /// Chart type and optional series source.
    pub chart: Option<ChartSpec>,
}
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";

fn chart_xml(
    kind: i32,
    title: &str,
    source: Option<&(String, RangeRef, bool)>,
) -> OoxmlResult<String> {
    let (tag, options) = match kind {
        51 => (
            "barChart",
            "<c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>",
        ),
        4 => ("lineChart", "<c:grouping val=\"standard\"/>"),
        5 => ("pieChart", ""),
        -4100 => (
            "bar3DChart",
            "<c:barDir val=\"col\"/><c:grouping val=\"standard\"/>",
        ),
        _ => return Err(err("unsupported chart type")),
    };
    let mut xml = format!("<c:chartSpace xmlns:c=\"{C}\" xmlns:a=\"{A}\"><c:chart>");
    if !title.is_empty() {
        xml.push_str(&format!("<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx></c:title>",text(title)?));
    }
    xml.push_str(&format!("<c:plotArea><c:layout/><c:{tag}>{options}"));
    if let Some((sheet, r, rows)) = source {
        let count = if *rows { r.row_count() } else { r.col_count() };
        if count > 255 || (kind == 5 && count > 1) {
            return Err(err("too many chart series"));
        }
        let sheet = text(&sheet.replace('\'', "''"))?;
        for i in 0..count {
            let a = r.top_left();
            let b = r.bottom_right();
            let (start, end) = if *rows {
                ((a.row() + i, a.col()), (a.row() + i, b.col()))
            } else {
                ((a.row(), a.col() + i), (b.row(), a.col() + i))
            };
            let address = |(row, col)| {
                teburu_core::CellAddr::new(row, col)
                    .map(|a| teburu_core::CellRef::with_absolute(a, true, true).to_a1())
                    .map_err(|_| err("invalid series"))
            };
            xml.push_str(&format!("<c:ser><c:idx val=\"{i}\"/><c:order val=\"{i}\"/><c:val><c:numRef><c:f>'{sheet}'!{}:{}</c:f></c:numRef></c:val></c:ser>",address(start)?,address(end)?));
        }
    }
    if kind != 5 {
        xml.push_str("<c:axId val=\"1\"/><c:axId val=\"2\"/>");
    }
    xml.push_str(&format!("</c:{tag}>"));
    if kind != 5 {
        for (axis, id, pos, cross) in [("catAx", 1, "b", 2), ("valAx", 2, "l", 1)] {
            xml.push_str(&format!("<c:{axis}><c:axId val=\"{id}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:axPos val=\"{pos}\"/><c:crossAx val=\"{cross}\"/></c:{axis}>"));
        }
    }
    xml.push_str("</c:plotArea></c:chart></c:chartSpace>");
    Ok(xml)
}

pub(super) fn write(
    p: &mut Package,
    k: &PartName,
    l: &Limits,
    index: usize,
    objects: &[Drawing],
) -> OoxmlResult<()> {
    let path = format!("xl/drawings/drawing{index}.xml");
    let source = super::super::patch::part(&path)?;
    let mut xml = format!(
        "<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"{A}\" xmlns:c=\"{C}\" xmlns:r=\"{REL}\">"
    );
    for (i, d) in objects.iter().enumerate() {
        let id = i + 1;
        if d.bounds.iter().any(|v| !v.is_finite() || v.abs() > 1e8)
            || d.bounds[2] < 0.
            || d.bounds[3] < 0.
        {
            return Err(err("invalid drawing dimensions"));
        }
        let [x, y, w, h] = d.bounds.map(|v| (v * 12700.).round() as i64);
        xml.push_str(&format!(
            "<xdr:absoluteAnchor><xdr:pos x=\"{x}\" y=\"{y}\"/><xdr:ext cx=\"{w}\" cy=\"{h}\"/>"
        ));
        let nv = format!(
            "<xdr:cNvPr id=\"{id}\" name=\"{}\" descr=\"{}\" hidden=\"{}\"/>",
            attr(&d.name)?,
            attr(&d.description)?,
            u8::from(!d.visible)
        );
        if let Some((kind, range)) = &d.chart {
            let body = chart_xml(*kind, &d.label, range.as_ref())?;
            Link {
                source: Some(&source),
                path: format!("xl/charts/chart{index}_{id}.xml"),
                id: format!("rChart{id}"),
                kind: "chart",
                mime: "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
            }
            .add(p, l, body)?;
            xml.push_str(&format!("<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr>{nv}<xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"{C}\"><c:chart r:id=\"rChart{id}\"/></a:graphicData></a:graphic></xdr:graphicFrame>"));
        } else {
            let fill = d.fill.map_or_else(
                || "<a:noFill/>".into(),
                |rgb| format!("<a:solidFill><a:srgbClr val=\"{rgb:06X}\"/></a:solidFill>"),
            );
            xml.push_str(&format!("<xdr:sp><xdr:nvSpPr>{nv}<xdr:cNvSpPr/></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{fill}</xdr:spPr><xdr:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></xdr:txBody></xdr:sp>",text(&d.label)?));
        }
        xml.push_str("<xdr:clientData/></xdr:absoluteAnchor>");
    }
    xml.push_str("</xdr:wsDr>");
    Link {
        source: Some(k),
        path,
        id: "rTeburuDrawing".into(),
        kind: "drawing",
        mime: "application/vnd.openxmlformats-officedocument.drawing+xml",
    }
    .add(p, l, xml)?;
    insert(
        p,
        k,
        l,
        "drawing",
        &format!("<drawing xmlns:r=\"{REL}\" r:id=\"rTeburuDrawing\"/>"),
        worksheet_child_order,
    )
}
