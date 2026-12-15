//! Shape selection and solid paint metadata. The host owns the shape records.
use super::{
    CallArg, HostObject, ObjectError, ObjectModelState, ObjectRef, Value, check_size,
    collection_positive_index, get_shape_record, host_error_vba, method_unsupported, value_to_f64,
    value_to_i64, value_truthy, vba_error,
};
use std::collections::BTreeMap;

/// Solid paint shared by line and fill metadata. RGB values use VBA byte order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapePaint {
    /// Whether this paint is visible.
    pub visible: bool,
    /// Foreground color.
    pub foreground: i32,
    /// Background color.
    pub background: i32,
    /// Fraction from zero (opaque) to one (transparent).
    pub transparency: f64,
}

impl Default for ShapePaint {
    fn default() -> Self {
        Self {
            visible: true,
            foreground: 0,
            background: 0xffffff,
            transparency: 0.0,
        }
    }
}

impl ShapePaint {
    pub(super) fn valid(self) -> bool {
        (0..=0xffffff).contains(&self.foreground)
            && (0..=0xffffff).contains(&self.background)
            && (0.0..=1.0).contains(&self.transparency)
    }
}

/// A live handle to a shape's line, fill or one of its colors.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintHandle {
    sheet: String,
    name: String,
    line: bool,
    foreground: Option<bool>,
}

fn allocate(state: &mut ObjectModelState, object: HostObject) -> Value {
    Value::Object(Some(ObjectRef::HostObject(state.alloc(object))))
}

impl PaintHandle {
    pub(super) fn object(sheet: &str, name: String, line: bool) -> HostObject {
        HostObject::ShapePaint(Self {
            sheet: sheet.into(),
            name,
            line,
            foreground: None,
        })
    }

    pub(super) fn get(
        &self,
        state: &mut ObjectModelState,
        member: &str,
    ) -> Result<Value, ObjectError> {
        let shape = get_shape_record(state, &self.sheet, &self.name)?;
        let paint = if self.line { shape.line } else { shape.fill };
        match (self.foreground, member) {
            (Some(fg), "rgb") => Ok(Value::Long(if fg {
                paint.foreground
            } else {
                paint.background
            })),
            (None, "forecolor" | "backcolor") => Ok(allocate(
                state,
                HostObject::ShapePaint(Self {
                    foreground: Some(member == "forecolor"),
                    ..self.clone()
                }),
            )),
            (None, "visible") => Ok(Value::Long(if paint.visible { -1 } else { 0 })),
            (None, "transparency") => Ok(Value::Double(paint.transparency)),
            (None, "weight") if self.line => Ok(Value::Double(shape.line_weight)),
            (None, "type") if !self.line => Ok(Value::Long(1)),
            _ => Err(method_unsupported("Shape format", member)),
        }
    }

    pub(super) fn set(
        &self,
        state: &mut ObjectModelState,
        member: &str,
        value: &Value,
    ) -> Result<(), ObjectError> {
        let mut shape = get_shape_record(state, &self.sheet, &self.name)?;
        let paint = if self.line {
            &mut shape.line
        } else {
            &mut shape.fill
        };
        match (self.foreground, member) {
            (Some(fg), "rgb") => {
                let rgb = value_to_i64(value)? as i32;
                if fg {
                    paint.foreground = rgb;
                } else {
                    paint.background = rgb;
                }
            }
            (None, "visible") => paint.visible = value_truthy(value)?,
            (None, "transparency") => paint.transparency = value_to_f64(value)?,
            (None, "weight") if self.line => shape.line_weight = value_to_f64(value)?,
            _ => return Err(method_unsupported("Shape format", member)),
        }
        super::validate_shape(&shape).map_err(|detail| vba_error(5, detail))?;
        state
            .host
            .update_shape(&self.sheet, &shape)
            .map_err(host_error_vba)
    }

    pub(super) fn solid(&self, state: &mut ObjectModelState) -> Result<Value, ObjectError> {
        if self.line || self.foreground.is_some() {
            return Err(method_unsupported("Shape format", "Solid"));
        }
        // Solid is the only represented fill type. Check that the shape still exists.
        get_shape_record(state, &self.sheet, &self.name)?;
        Ok(Value::Empty)
    }
}

pub(super) fn names(state: &ObjectModelState, sheet: &str) -> Result<Vec<String>, ObjectError> {
    Ok(state
        .host
        .shapes(sheet)
        .map_err(host_error_vba)?
        .into_iter()
        .map(|shape| shape.name)
        .collect())
}

pub(super) fn shape(state: &mut ObjectModelState, sheet: &str, name: String) -> Value {
    allocate(
        state,
        HostObject::Shape {
            sheet: sheet.into(),
            name,
        },
    )
}

pub(super) fn select(
    state: &mut ObjectModelState,
    sheet: &str,
    names: &[String],
    args: &[CallArg],
    range: bool,
) -> Result<Value, ObjectError> {
    let [arg] = args else {
        return Err(vba_error(450, "Expected one shape selector"));
    };
    let selector = arg
        .value
        .as_ref()
        .ok_or_else(|| vba_error(449, "Missing shape selector"))?;
    let mut by_name = None;
    let mut resolve = |value: &Value| -> Result<String, ObjectError> {
        if let Value::String(name) = value {
            let map = by_name.get_or_insert_with(|| {
                names
                    .iter()
                    .map(|s| (s.to_ascii_lowercase(), s))
                    .collect::<BTreeMap<_, _>>()
            });
            return map
                .get(&name.to_ascii_lowercase())
                .map(|s| (*s).clone())
                .ok_or_else(|| vba_error(9, "Unknown shape name"));
        }
        let pos = collection_positive_index(value_to_i64(value)?, names.len())?;
        Ok(names[pos - 1].clone())
    };
    if !range {
        return Ok(shape(state, sheet, resolve(selector)?));
    }
    let selected = if let Value::Array(array) = selector {
        let array = array.borrow();
        if array.dims.len() != 1 || array.elements.is_empty() {
            return Err(vba_error(5, "Expected a nonempty vector of shapes"));
        }
        check_size(array.elements.len() as u64).map_err(host_error_vba)?;
        array
            .elements
            .iter()
            .map(resolve)
            .collect::<Result<Vec<_>, _>>()?
    } else {
        vec![resolve(selector)?]
    };
    Ok(allocate(
        state,
        HostObject::ShapeRange {
            sheet: sheet.into(),
            names: selected,
        },
    ))
}
