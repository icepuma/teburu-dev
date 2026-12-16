//! Unit conversions and prefix rules for CONVERT.

use super::{
    CallArg, ExcelError, FunctionContext, FunctionResult, Value, arg_text, excel_from,
    finite_value, number_arg,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitCategory {
    Mass,
    Distance,
    Time,
    Pressure,
    Force,
    Energy,
    Power,
    Magnetism,
    Temperature,
    Volume,
    Area,
    Information,
    Speed,
}

#[derive(Debug, Clone, Copy)]
enum TempScale {
    Celsius,
    Fahrenheit,
    Kelvin,
    Rankine,
    Reaumur,
}

#[derive(Debug, Clone, Copy)]
struct UnitDef {
    symbol: &'static str,
    category: UnitCategory,
    factor: f64,
    prefixes: Prefixes,
}

#[derive(Debug, Clone, Copy)]
enum ParsedUnit {
    Linear { category: UnitCategory, factor: f64 },
    Temperature(TempScale),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prefixes {
    None,
    Metric,
    MetricAndBinary,
}

const fn unit(
    symbol: &'static str,
    category: UnitCategory,
    factor: f64,
    prefixes: Prefixes,
) -> UnitDef {
    UnitDef {
        symbol,
        category,
        factor,
        prefixes,
    }
}

const UNITS: &[UnitDef] = {
    use UnitCategory::{
        Area, Distance, Energy, Force, Information, Magnetism, Mass, Power, Pressure, Speed,
        Temperature, Time, Volume,
    };
    &[
        // Mass (grams)
        unit("g", Mass, 1.0, Prefixes::Metric),
        unit("sg", Mass, 14_593.902_937_206_365, Prefixes::None),
        unit("lbm", Mass, 453.592_37, Prefixes::None),
        unit("u", Mass, 1.660_539_066_6e-24, Prefixes::None),
        unit("ozm", Mass, 28.349_523_125, Prefixes::None),
        unit("grain", Mass, 0.064_798_91, Prefixes::None),
        unit("cwt", Mass, 45_359.237, Prefixes::None),
        unit("shweight", Mass, 45_359.237, Prefixes::None),
        unit("uk_cwt", Mass, 50_802.345_44, Prefixes::None),
        unit("lcwt", Mass, 50_802.345_44, Prefixes::None),
        unit("hweight", Mass, 50_802.345_44, Prefixes::None),
        unit("stone", Mass, 6_350.293_18, Prefixes::None),
        unit("ton", Mass, 907_184.74, Prefixes::None),
        unit("uk_ton", Mass, 1_016_046.908_8, Prefixes::None),
        unit("LTON", Mass, 1_016_046.908_8, Prefixes::None),
        unit("brton", Mass, 1_016_046.908_8, Prefixes::None),
        // Distance (meters)
        unit("m", Distance, 1.0, Prefixes::Metric),
        unit("mi", Distance, 1_609.344, Prefixes::None),
        unit("Nmi", Distance, 1_852.0, Prefixes::None),
        unit("in", Distance, 0.0254, Prefixes::None),
        unit("ft", Distance, 0.3048, Prefixes::None),
        unit("yd", Distance, 0.9144, Prefixes::None),
        unit("ang", Distance, 1e-10, Prefixes::None),
        unit("ell", Distance, 1.143, Prefixes::None),
        unit("ly", Distance, 9.460_730_472_580_8e15, Prefixes::None),
        unit("parsec", Distance, 3.085_677_581_491_367e16, Prefixes::None),
        unit("pc", Distance, 3.085_677_581_491_367e16, Prefixes::None),
        unit("Picapt", Distance, 0.0254 / 72.0, Prefixes::None),
        unit("Pica", Distance, 0.0254 / 72.0, Prefixes::None),
        unit("pica", Distance, 0.0254 / 6.0, Prefixes::None),
        unit(
            "survey_mi",
            Distance,
            1_609.347_218_694_437_5,
            Prefixes::None,
        ),
        // Time (seconds)
        unit("yr", Time, 31_557_600.0, Prefixes::None),
        unit("day", Time, 86_400.0, Prefixes::None),
        unit("d", Time, 86_400.0, Prefixes::None),
        unit("hr", Time, 3_600.0, Prefixes::None),
        unit("mn", Time, 60.0, Prefixes::None),
        unit("min", Time, 60.0, Prefixes::None),
        unit("sec", Time, 1.0, Prefixes::Metric),
        unit("s", Time, 1.0, Prefixes::Metric),
        // Pressure (pascals)
        unit("Pa", Pressure, 1.0, Prefixes::Metric),
        unit("p", Pressure, 1.0, Prefixes::Metric),
        unit("atm", Pressure, 101_325.0, Prefixes::None),
        unit("at", Pressure, 101_325.0, Prefixes::None),
        unit("mmHg", Pressure, 133.322_387_415, Prefixes::None),
        unit("psi", Pressure, 6_894.757_293_168_361, Prefixes::None),
        unit("Torr", Pressure, 101_325.0 / 760.0, Prefixes::None),
        // Force (newtons)
        unit("N", Force, 1.0, Prefixes::Metric),
        unit("dyn", Force, 1e-5, Prefixes::None),
        unit("dy", Force, 1e-5, Prefixes::None),
        unit("lbf", Force, 4.448_221_615_260_5, Prefixes::None),
        // Energy (joules)
        unit("J", Energy, 1.0, Prefixes::Metric),
        unit("e", Energy, 1e-7, Prefixes::None),
        unit("c", Energy, 4.184, Prefixes::None),
        unit("cal", Energy, 4.1868, Prefixes::None),
        unit("eV", Energy, 1.602_176_634e-19, Prefixes::Metric),
        unit("ev", Energy, 1.602_176_634e-19, Prefixes::Metric),
        unit("HPh", Energy, 2_684_519.537_696_172_7, Prefixes::None),
        unit("hh", Energy, 2_684_519.537_696_172_7, Prefixes::None),
        unit("Wh", Energy, 3_600.0, Prefixes::None),
        unit("wh", Energy, 3_600.0, Prefixes::None),
        unit("flb", Energy, 1.355_817_948_331_400_3, Prefixes::None),
        unit("BTU", Energy, 1_055.055_852_62, Prefixes::None),
        unit("btu", Energy, 1_055.055_852_62, Prefixes::None),
        // Power (watts)
        unit("HP", Power, 745.699_871_582_270_2, Prefixes::None),
        unit("h", Power, 745.699_871_582_270_2, Prefixes::None),
        unit("PS", Power, 735.498_75, Prefixes::None),
        unit("W", Power, 1.0, Prefixes::Metric),
        unit("w", Power, 1.0, Prefixes::Metric),
        // Magnetism (tesla)
        unit("T", Magnetism, 1.0, Prefixes::Metric),
        unit("ga", Magnetism, 1e-4, Prefixes::None),
        // Temperature (special conversion)
        unit("C", Temperature, 1.0, Prefixes::None),
        unit("cel", Temperature, 1.0, Prefixes::None),
        unit("F", Temperature, 1.0, Prefixes::None),
        unit("fah", Temperature, 1.0, Prefixes::None),
        unit("K", Temperature, 1.0, Prefixes::None),
        unit("kel", Temperature, 1.0, Prefixes::None),
        unit("Rank", Temperature, 1.0, Prefixes::None),
        unit("Reau", Temperature, 1.0, Prefixes::None),
        // Volume (liters)
        unit("tsp", Volume, 0.004_928_921_593_75, Prefixes::None),
        unit("tspm", Volume, 0.005, Prefixes::None),
        unit("tbs", Volume, 0.014_786_764_781_25, Prefixes::None),
        unit("oz", Volume, 0.029_573_529_562_5, Prefixes::None),
        unit("cup", Volume, 0.236_588_236_5, Prefixes::None),
        unit("pt", Volume, 0.473_176_473, Prefixes::None),
        unit("us_pt", Volume, 0.473_176_473, Prefixes::None),
        unit("uk_pt", Volume, 0.568_261_25, Prefixes::None),
        unit("qt", Volume, 0.946_352_946, Prefixes::None),
        unit("uk_qt", Volume, 1.136_522_5, Prefixes::None),
        unit("gal", Volume, 3.785_411_784, Prefixes::None),
        unit("uk_gal", Volume, 4.546_09, Prefixes::None),
        unit("l", Volume, 1.0, Prefixes::Metric),
        unit("L", Volume, 1.0, Prefixes::Metric),
        unit("lt", Volume, 1.0, Prefixes::Metric),
        unit("m3", Volume, 1_000.0, Prefixes::Metric),
        unit("m^3", Volume, 1_000.0, Prefixes::Metric),
        unit("ang3", Volume, 1e-27, Prefixes::None),
        unit("ang^3", Volume, 1e-27, Prefixes::None),
        unit("barrel", Volume, 158.987_294_928, Prefixes::None),
        unit("bushel", Volume, 35.239_070_166_88, Prefixes::None),
        unit("ft3", Volume, 28.316_846_592, Prefixes::None),
        unit("ft^3", Volume, 28.316_846_592, Prefixes::None),
        unit("in3", Volume, 0.016_387_064, Prefixes::None),
        unit("in^3", Volume, 0.016_387_064, Prefixes::None),
        unit("ly3", Volume, 8.467_866_646_237_156e50, Prefixes::None),
        unit("ly^3", Volume, 8.467_866_646_237_156e50, Prefixes::None),
        unit("mi3", Volume, 4_168_181_825_440.579, Prefixes::None),
        unit("mi^3", Volume, 4_168_181_825_440.579, Prefixes::None),
        unit("yd3", Volume, 764.554_857_984, Prefixes::None),
        unit("yd^3", Volume, 764.554_857_984, Prefixes::None),
        unit("Nmi3", Volume, 6_352_182_208_000.0, Prefixes::None),
        unit("Nmi^3", Volume, 6_352_182_208_000.0, Prefixes::None),
        unit("Picapt3", Volume, 4.394_168e-8, Prefixes::None),
        unit("Picapt^3", Volume, 4.394_168e-8, Prefixes::None),
        unit("Pica3", Volume, 4.394_168e-8, Prefixes::None),
        unit("Pica^3", Volume, 4.394_168e-8, Prefixes::None),
        unit("GRT", Volume, 2_831.684_659_2, Prefixes::None),
        unit("regton", Volume, 2_831.684_659_2, Prefixes::None),
        unit("MTON", Volume, 1_132.673_863_68, Prefixes::None),
        // Area (square meters)
        unit("uk_acre", Area, 4_046.856_422_4, Prefixes::None),
        unit("us_acre", Area, 4_046.872_609_874_252, Prefixes::None),
        unit("ang2", Area, 1e-20, Prefixes::None),
        unit("ang^2", Area, 1e-20, Prefixes::None),
        unit("ar", Area, 100.0, Prefixes::None),
        unit("ft2", Area, 0.092_903_04, Prefixes::None),
        unit("ft^2", Area, 0.092_903_04, Prefixes::None),
        unit("ha", Area, 10_000.0, Prefixes::None),
        unit("in2", Area, 0.000_645_16, Prefixes::None),
        unit("in^2", Area, 0.000_645_16, Prefixes::None),
        unit("ly2", Area, 8.950_542_107_481_89e31, Prefixes::None),
        unit("ly^2", Area, 8.950_542_107_481_89e31, Prefixes::None),
        unit("m2", Area, 1.0, Prefixes::Metric),
        unit("m^2", Area, 1.0, Prefixes::Metric),
        unit("Morgen", Area, 2_500.0, Prefixes::None),
        unit("mi2", Area, 2_589_988.110_336, Prefixes::None),
        unit("mi^2", Area, 2_589_988.110_336, Prefixes::None),
        unit("Nmi2", Area, 3_429_904.0, Prefixes::None),
        unit("Nmi^2", Area, 3_429_904.0, Prefixes::None),
        unit("Picapt2", Area, 1.244_521_604_938_271_6e-7, Prefixes::None),
        unit("Picapt^2", Area, 1.244_521_604_938_271_6e-7, Prefixes::None),
        unit("Pica2", Area, 1.244_521_604_938_271_6e-7, Prefixes::None),
        unit("Pica^2", Area, 1.244_521_604_938_271_6e-7, Prefixes::None),
        unit("yd2", Area, 0.836_127_36, Prefixes::None),
        unit("yd^2", Area, 0.836_127_36, Prefixes::None),
        // Information (bits)
        unit("bit", Information, 1.0, Prefixes::MetricAndBinary),
        unit("byte", Information, 8.0, Prefixes::MetricAndBinary),
        // Speed (meters/second)
        unit("admkn", Speed, 1_853.184 / 3_600.0, Prefixes::None),
        unit("kn", Speed, 1_852.0 / 3_600.0, Prefixes::None),
        unit("m/h", Speed, 1.0 / 3_600.0, Prefixes::None),
        unit("m/hr", Speed, 1.0 / 3_600.0, Prefixes::None),
        unit("m/s", Speed, 1.0, Prefixes::None),
        unit("m/sec", Speed, 1.0, Prefixes::None),
        unit("mph", Speed, 0.447_04, Prefixes::None),
    ]
};

const DECIMAL_PREFIXES: &[(&str, f64)] = &[
    ("Y", 1e24),
    ("Z", 1e21),
    ("E", 1e18),
    ("P", 1e15),
    ("T", 1e12),
    ("G", 1e9),
    ("M", 1e6),
    ("k", 1e3),
    ("h", 1e2),
    ("da", 10.0),
    ("e", 10.0),
    ("d", 1e-1),
    ("c", 1e-2),
    ("m", 1e-3),
    ("u", 1e-6),
    ("n", 1e-9),
    ("p", 1e-12),
    ("f", 1e-15),
    ("a", 1e-18),
    ("z", 1e-21),
    ("y", 1e-24),
];

const BINARY_PREFIXES: &[(&str, f64)] = &[
    ("Yi", 1.208_925_819_614_629_2e24),
    ("Zi", 1.180_591_620_717_411_3e21),
    ("Ei", 1.152_921_504_606_847e18),
    ("Pi", 1.125_899_906_842_624e15),
    ("Ti", 1_099_511_627_776.0),
    ("Gi", 1_073_741_824.0),
    ("Mi", 1_048_576.0),
    ("ki", 1_024.0),
];

fn temp_scale(unit: &str) -> Option<TempScale> {
    match unit {
        "C" | "cel" => Some(TempScale::Celsius),
        "F" | "fah" => Some(TempScale::Fahrenheit),
        "K" | "kel" => Some(TempScale::Kelvin),
        "Rank" => Some(TempScale::Rankine),
        "Reau" => Some(TempScale::Reaumur),
        _ => None,
    }
}

fn to_celsius(scale: TempScale, value: f64) -> f64 {
    match scale {
        TempScale::Celsius => value,
        TempScale::Fahrenheit => (value - 32.0) * 5.0 / 9.0,
        TempScale::Kelvin => value - 273.15,
        TempScale::Rankine => (value - 491.67) * 5.0 / 9.0,
        TempScale::Reaumur => value * 1.25,
    }
}

fn from_celsius(scale: TempScale, value: f64) -> f64 {
    match scale {
        TempScale::Celsius => value,
        TempScale::Fahrenheit => value * 9.0 / 5.0 + 32.0,
        TempScale::Kelvin => value + 273.15,
        TempScale::Rankine => (value + 273.15) * 9.0 / 5.0,
        TempScale::Reaumur => value / 1.25,
    }
}

fn parse_unit(unit: &str) -> Option<ParsedUnit> {
    if let Some(scale) = temp_scale(unit) {
        return Some(ParsedUnit::Temperature(scale));
    }
    if let Some(def) = UNITS.iter().find(|def| def.symbol == unit) {
        return Some(ParsedUnit::Linear {
            category: def.category,
            factor: def.factor,
        });
    }
    for (prefix, multiplier) in BINARY_PREFIXES {
        if let Some(rest) = unit.strip_prefix(prefix)
            && let Some(def) = UNITS
                .iter()
                .find(|def| def.symbol == rest && def.prefixes == Prefixes::MetricAndBinary)
        {
            return Some(ParsedUnit::Linear {
                category: def.category,
                factor: def.factor * multiplier,
            });
        }
    }
    for (prefix, multiplier) in DECIMAL_PREFIXES {
        if let Some(rest) = unit.strip_prefix(prefix)
            && let Some(def) = UNITS
                .iter()
                .find(|def| def.symbol == rest && def.prefixes != Prefixes::None)
        {
            let exponent = match rest {
                "m2" | "m^2" => 2i32,
                "m3" | "m^3" => 3i32,
                _ => 1i32,
            };
            return Some(ParsedUnit::Linear {
                category: def.category,
                factor: def.factor * multiplier.powi(exponent),
            });
        }
    }
    None
}

fn convert_units(number: f64, from: &str, to: &str) -> Result<f64, ExcelError> {
    let from_unit = parse_unit(from).ok_or(ExcelError::Na)?;
    let to_unit = parse_unit(to).ok_or(ExcelError::Na)?;
    match (from_unit, to_unit) {
        (ParsedUnit::Temperature(a), ParsedUnit::Temperature(b)) => {
            finite_result(from_celsius(b, to_celsius(a, number)))
        }
        (
            ParsedUnit::Linear {
                category: from_category,
                factor: from_factor,
            },
            ParsedUnit::Linear {
                category: to_category,
                factor: to_factor,
            },
        ) => {
            if from_category != to_category {
                return Err(ExcelError::Na);
            }
            finite_result(number * from_factor / to_factor)
        }
        _ => Err(ExcelError::Na),
    }
}

fn finite_result(value: f64) -> Result<f64, ExcelError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ExcelError::Num)
    }
}

pub(super) fn fn_convert(
    ctx: &mut dyn FunctionContext,
    args: &[CallArg<'_>],
) -> FunctionResult<Value> {
    let result = (|| -> Result<Value, ExcelError> {
        let number = number_arg(ctx, args, 0)?;
        let from = arg_text(ctx, args, 1).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let to = arg_text(ctx, args, 2).map_err(|error| match error {
            teburu_calc::error::FunctionError::Excel(error) => error,
            teburu_calc::error::FunctionError::Eval(_) => ExcelError::Num,
        })?;
        let value = convert_units(number, &from, &to)?;
        finite_value(value)
    })();
    excel_from(result)
}
