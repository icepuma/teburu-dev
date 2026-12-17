//! Fill metadata. Picture and texture names are opaque identifiers only.
use super::{
    CallArg, ObjectError, Value, bind_args, method_unsupported, value_to_f64, value_to_i64,
    value_to_string, vba_error,
};

/// Optional source for gradient, picture and texture paint.
#[derive(Clone, Debug, PartialEq)]
pub enum FillSource {
    /// Gradient style, variant and optional single-color degree or preset.
    Gradient(i32, i32, Option<f64>, Option<i32>),
    /// Host picture identifier.
    Picture(String),
    /// Host texture identifier.
    Texture(String),
    /// Office preset texture number.
    PresetTexture(i32),
}
impl FillSource {
    pub(super) fn code(&self) -> i32 {
        match self {
            Self::Gradient(..) => 3,
            Self::Picture(_) => 6,
            Self::Texture(_) | Self::PresetTexture(_) => 4,
        }
    }
}
pub(super) fn property(source: Option<&FillSource>, member: &str) -> Result<Value, ObjectError> {
    match (source, member) {
        (Some(FillSource::Gradient(style, ..)), "gradientstyle") => Ok(Value::Long(*style)),
        (Some(FillSource::Gradient(_, variant, ..)), "gradientvariant") => {
            Ok(Value::Long(*variant))
        }
        (Some(FillSource::Gradient(_, _, Some(d), _)), "gradientdegree") => Ok(Value::Double(*d)),
        (Some(FillSource::Gradient(_, _, d, p)), "gradientcolortype") => {
            Ok(Value::Long(if d.is_some() {
                1
            } else if p.is_some() {
                3
            } else {
                2
            }))
        }
        (Some(FillSource::Gradient(_, _, _, Some(p))), "presetgradienttype")
        | (Some(FillSource::PresetTexture(p)), "presettexture") => Ok(Value::Long(*p)),
        (Some(FillSource::Texture(text)), "texturename") => Ok(Value::String(text.clone())),
        (Some(FillSource::Texture(_)), "texturetype") => Ok(Value::Long(2)),
        (Some(FillSource::PresetTexture(_)), "texturetype") => Ok(Value::Long(1)),
        _ => Err(method_unsupported("Fill", member)),
    }
}

pub(super) fn parse(method: &str, args: &[CallArg]) -> Result<FillSource, ObjectError> {
    let names: &[&str] = match method {
        "onecolorgradient" => &["Style", "Variant", "Degree"],
        "twocolorgradient" => &["Style", "Variant"],
        "presetgradient" => &["Style", "Variant", "PresetGradientType"],
        "presettextured" => &["PresetTexture"],
        "userpicture" => &["PictureFile"],
        "usertextured" => &["TextureFile"],
        _ => return Err(method_unsupported("Fill", method)),
    };
    let bound = bind_args(method, names, names.len(), args)?;
    let arg = |i: usize| {
        bound[i]
            .as_ref()
            .ok_or_else(|| vba_error(449, "Missing fill argument"))
    };
    let code = |i, max| {
        let v = value_to_i64(arg(i)?)?;
        if (1..=max).contains(&v) {
            Ok(v as i32)
        } else {
            Err(vba_error(5, "Invalid fill code"))
        }
    };
    match method {
        "userpicture" | "usertextured" => {
            let file = value_to_string(arg(0)?)?;
            if file.trim().is_empty() || file.contains('\0') || file.len() > 4096 {
                return Err(vba_error(5, "Invalid media identifier"));
            }
            Ok(if method == "userpicture" {
                FillSource::Picture(file)
            } else {
                FillSource::Texture(file)
            })
        }
        "presettextured" => Ok(FillSource::PresetTexture(code(0, 24)?)),
        _ => {
            let style = code(0, 7)?;
            let variant = code(1, if matches!(style, 6 | 7) { 2 } else { 4 })?;
            let degree = if method == "onecolorgradient" {
                let d = value_to_f64(arg(2)?)?;
                if !(0.0..=1.0).contains(&d) {
                    return Err(vba_error(5, "Invalid gradient degree"));
                }
                Some(d)
            } else {
                None
            };
            let preset = if method == "presetgradient" {
                Some(code(2, 24)?)
            } else {
                None
            };
            Ok(FillSource::Gradient(style, variant, degree, preset))
        }
    }
}
