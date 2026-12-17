//! Freeform control points are worksheet-relative coordinates in points.
use super::{
    CallArg, HostObject, ObjectError, ObjectModelState, ObjectRef, ShapeInfo, Value,
    array_to_cells, bind_args, cells_to_array, get_shape_record, host_error_vba,
    method_unsupported, shapes, value_to_f64, value_to_i64, vba_error,
};

/// One freeform vertex with optional incoming Bézier controls.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeNode {
    /// Vertex in worksheet points.
    pub point: (f64, f64),
    /// Editing constraint, from 0 to 3.
    pub editing: i32,
    /// Incoming segment, 0 for line or 1 for curve.
    pub segment: i32,
    /// Explicit controls for a cubic segment.
    pub controls: Option<[(f64, f64); 2]>,
}

fn coordinate(v: &Value) -> Result<f64, ObjectError> {
    let n = value_to_f64(v)?;
    if !n.is_finite() {
        return Err(vba_error(5, "Invalid coordinate"));
    }
    Ok(n)
}

fn bounds(shape: &mut ShapeInfo) {
    let mut left = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    let mut top = f64::INFINITY;
    let mut bottom = f64::NEG_INFINITY;
    for node in &shape.nodes {
        for &(x, y) in std::iter::once(&node.point).chain(node.controls.iter().flatten()) {
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    shape.left = left;
    shape.top = top;
    shape.width = right - left;
    shape.height = bottom - top;
}

pub(super) fn add(
    state: &mut ObjectModelState,
    sheet: &str,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let params = bind_args("AddPolyline", &["SafeArrayOfPoints"], 1, args)?;
    let points = array_to_cells(
        params[0]
            .as_ref()
            .ok_or_else(|| vba_error(449, "Missing points"))?,
    )?;
    if !(2..=4096).contains(&points.len()) {
        return Err(vba_error(5, "Expected 2 to 4096 vertices"));
    }
    let mut shape = ShapeInfo::new(String::new(), 5);
    for row in points {
        let [x, y] = row.as_slice() else {
            return Err(vba_error(5, "Expected coordinate pairs"));
        };
        shape.nodes.push(ShapeNode {
            point: (coordinate(x)?, coordinate(y)?),
            editing: 1,
            segment: 0,
            controls: None,
        });
    }
    bounds(&mut shape);
    let mut n = state.host.shapes(sheet).map_err(host_error_vba)?.len() + 1;
    loop {
        shape.name = format!("Freeform {n}");
        if state
            .host
            .shape(sheet, &shape.name)
            .map_err(host_error_vba)?
            .is_none()
        {
            break;
        }
        n += 1;
    }
    state
        .host
        .add_shape(sheet, &shape)
        .map_err(host_error_vba)?;
    Ok(shapes::shape(state, sheet, shape.name))
}

pub(super) fn handle(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    index: Option<usize>,
) -> Value {
    Value::Object(Some(ObjectRef::HostObject(state.alloc(
        HostObject::Nodes {
            sheet: sheet.into(),
            name: name.into(),
            index,
        },
    ))))
}

pub(super) fn get(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    index: Option<usize>,
    member: &str,
) -> Result<Value, ObjectError> {
    let shape = get_shape_record(state, sheet, name)?;
    if member == "parent" {
        return Ok(shapes::shape(state, sheet, shape.name));
    }
    if index.is_none() && member == "count" {
        return Ok(Value::Long(shape.nodes.len() as i32));
    }
    let node = index
        .and_then(|i| shape.nodes.get(i))
        .ok_or_else(|| vba_error(9, "Invalid vertex"))?;
    match member {
        "segmenttype" => Ok(Value::Long(node.segment)),
        "editingtype" => Ok(Value::Long(node.editing)),
        "points" => cells_to_array(&[vec![
            Value::Double(node.point.0),
            Value::Double(node.point.1),
        ]]),
        _ => Err(method_unsupported("ShapeNode", member)),
    }
}

pub(super) fn call(
    state: &mut ObjectModelState,
    sheet: &str,
    name: &str,
    method: Option<&str>,
    args: &[CallArg],
) -> Result<Value, ObjectError> {
    let mut shape = get_shape_record(state, sheet, name)?;
    if shape.nodes.is_empty() {
        return Err(method_unsupported("Shape", "Nodes"));
    }
    let op = method.unwrap_or("item").to_ascii_lowercase();
    let (params, required): (&[&str], usize) = match op.as_str() {
        "item" | "delete" => (&["Index"], 1),
        "setposition" => (&["Index", "X1", "Y1"], 3),
        "seteditingtype" => (&["Index", "EditingType"], 2),
        "setsegmenttype" => (&["Index", "SegmentType"], 2),
        "insert" => (
            &[
                "Index",
                "SegmentType",
                "EditingType",
                "X1",
                "Y1",
                "X2",
                "Y2",
                "X3",
                "Y3",
            ],
            5,
        ),
        _ => return Err(method_unsupported("ShapeNodes", &op)),
    };
    let bound = bind_args(&op, params, required, args)?;
    let arg = |i: usize| {
        bound[i]
            .as_ref()
            .ok_or_else(|| vba_error(449, "Missing node argument"))
    };
    let point = |i| Ok::<_, ObjectError>((coordinate(arg(i)?)?, coordinate(arg(i + 1)?)?));
    let code = |i, max| {
        let n = value_to_i64(arg(i)?)?;
        if (0..=max).contains(&n) {
            Ok(n as i32)
        } else {
            Err(vba_error(5, "Invalid node type"))
        }
    };
    let i = value_to_i64(arg(0)?)?;
    if i < 1 || i as usize > shape.nodes.len() {
        return Err(vba_error(9, "Invalid vertex index"));
    }
    let idx = i as usize - 1;
    match op.as_str() {
        "item" => return Ok(handle(state, sheet, name, Some(idx))),
        "delete" => {
            if shape.nodes.len() <= 2 {
                return Err(vba_error(5, "Keep two vertices"));
            }
            shape.nodes.remove(idx);
        }
        "setposition" => shape.nodes[idx].point = point(1)?,
        "seteditingtype" => shape.nodes[idx].editing = code(1, 3)?,
        "setsegmenttype" => {
            shape.nodes[idx].segment = code(1, 1)?;
            if shape.nodes[idx].segment == 0 {
                shape.nodes[idx].controls = None;
            }
        }
        _ => {
            if shape.nodes.len() >= 4096 {
                return Err(vba_error(7, "Too many vertices"));
            }
            let segment = code(1, 1)?;
            let editing = code(2, 3)?;
            let (vertex, controls) = if segment == 1 && editing != 0 {
                (point(7)?, Some([point(3)?, point(5)?]))
            } else {
                if bound[5..].iter().any(Option::is_some) {
                    return Err(vba_error(5, "Unexpected curve controls"));
                }
                (point(3)?, None)
            };
            shape.nodes.insert(
                idx + 1,
                ShapeNode {
                    point: vertex,
                    segment,
                    editing,
                    controls,
                },
            );
        }
    }
    bounds(&mut shape);
    state
        .host
        .update_shape(sheet, &shape)
        .map_err(host_error_vba)?;
    Ok(Value::Empty)
}
