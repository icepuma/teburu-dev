//! Shape selection and paint metadata. The host owns the shape records.
use super::{
    CallArg, HostObject, ObjectError, ObjectModelState, ObjectRef, Value, check_size,
    collection_positive_index, get_shape_record, host_error_vba, method_unsupported, value_to_f64,
    value_to_i64, value_truthy, vba_error,
};
use std::collections::BTreeMap;

/// Office arrowhead settings. An arrowhead is hidden when its style is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrowhead {
    /// MsoArrowheadStyle.
    pub style: i32,
    /// MsoArrowheadLength.
    pub length: i32,
    /// MsoArrowheadWidth.
    pub width: i32,
}

impl Default for Arrowhead {
    fn default() -> Self {
        Self {
            style: 1,
            length: 2,
            width: 2,
        }
    }
}

impl Arrowhead {
    pub(super) fn valid(self) -> bool {
        (1..=6).contains(&self.style)
            && (1..=3).contains(&self.length)
            && (1..=3).contains(&self.width)
    }
}

/// Paint shared by line and fill metadata. RGB values use VBA byte order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapePaint {
    /// Office pattern code. None selects solid paint.
    pub pattern: Option<i32>,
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
            pattern: None,
            visible: true,
            foreground: 0,
            background: 0xffffff,
            transparency: 0.0,
        }
    }
}

impl ShapePaint {
    pub(super) fn valid(self) -> bool {
        self.pattern.is_none_or(|p| (1..=54).contains(&p))
            && (0..=0xffffff).contains(&self.foreground)
            && (0..=0xffffff).contains(&self.background)
            && (0.0..=1.0).contains(&self.transparency)
    }
}

/// A live handle to a shape's line, fill or one of its colors.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintHandle {
    pub(super) sheet: String,
    name: String,
    line: bool,
    foreground: Option<bool>,
}

fn allocate(state: &mut ObjectModelState, object: HostObject) -> Value {
    Value::Object(Some(ObjectRef::HostObject(state.alloc(object))))
}

fn line_setting<'a>(
    shape: &'a mut super::ShapeInfo,
    member: &str,
) -> Result<&'a mut i32, ObjectError> {
    Ok(match member {
        "style" => &mut shape.line_style,
        "dashstyle" => &mut shape.dash_style,
        "beginarrowheadstyle" => &mut shape.begin_arrowhead.style,
        "beginarrowheadlength" => &mut shape.begin_arrowhead.length,
        "beginarrowheadwidth" => &mut shape.begin_arrowhead.width,
        "endarrowheadstyle" => &mut shape.end_arrowhead.style,
        "endarrowheadlength" => &mut shape.end_arrowhead.length,
        "endarrowheadwidth" => &mut shape.end_arrowhead.width,
        _ => return Err(method_unsupported("Shape format", member)),
    })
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
        let mut shape = get_shape_record(state, &self.sheet, &self.name)?;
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
            (None, "parent") => Ok(super::shapes::shape(state, &self.sheet, shape.name)),
            (None, "application") => Ok(allocate(state, HostObject::Application)),
            (None, "creator") => Ok(Value::Long(i32::from_be_bytes(*b"XCEL"))),
            (None, "pattern") => Ok(Value::Long(paint.pattern.unwrap_or(-2))),
            (None, "type") if !self.line => Ok(Value::Long(shape.fill_source.as_ref().map_or(
                if paint.pattern.is_some() { 2 } else { 1 },
                super::FillSource::code,
            ))),
            (None, _) if !self.line && shape.fill_source.is_some() => {
                super::fills::property(shape.fill_source.as_ref(), member)
            }
            (None, "insetpen") if self.line => {
                Ok(Value::Long(if shape.inset_pen { -1 } else { 0 }))
            }
            (None, _) if self.line => Ok(Value::Long(*line_setting(&mut shape, member)?)),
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
            (None, "pattern") if self.line => paint.pattern = Some(value_to_i64(value)? as i32),
            (None, "insetpen") if self.line => shape.inset_pen = value_truthy(value)?,
            (None, _) if self.line => {
                *line_setting(&mut shape, member)? = value_to_i64(value)? as i32;
            }
            _ => return Err(method_unsupported("Shape format", member)),
        }
        self.save(state, &shape)
    }

    fn save(
        &self,
        state: &mut ObjectModelState,
        shape: &super::ShapeInfo,
    ) -> Result<(), ObjectError> {
        super::validate_shape(shape).map_err(|detail| vba_error(5, detail))?;
        state
            .host
            .update_shape(&self.sheet, shape)
            .map_err(host_error_vba)
    }

    pub(super) fn call(
        &self,
        state: &mut ObjectModelState,
        name: &str,
        args: &[CallArg],
    ) -> Result<Value, ObjectError> {
        if self.line || self.foreground.is_some() {
            return Err(method_unsupported("Shape format", name));
        }
        let mut source = None;
        let pattern = match name.to_ascii_lowercase().as_str() {
            "solid" => {
                super::bind_args(name, &[], 0, args)?;
                None
            }
            "patterned" => {
                let bound = super::bind_args(name, &["Pattern"], 1, args)?;
                let code = bound[0]
                    .as_ref()
                    .ok_or_else(|| vba_error(449, "Pattern is required"))?;
                Some(value_to_i64(code)? as i32)
            }
            method => {
                source = Some(super::fills::parse(method, args)?);
                None
            }
        };
        let mut shape = get_shape_record(state, &self.sheet, &self.name)?;
        shape.fill.pattern = pattern;
        shape.fill_source = source;
        self.save(state, &shape)?;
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
