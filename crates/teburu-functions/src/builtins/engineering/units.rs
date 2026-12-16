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
    metric_prefix: bool,
    binary_prefix: bool,
}

#[derive(Debug, Clone, Copy)]
enum ParsedUnit {
    Linear { category: UnitCategory, factor: f64 },
    Temperature(TempScale),
}

const UNITS: &[UnitDef] = &[
    // Mass (grams)
    UnitDef {
        symbol: "g",
        category: UnitCategory::Mass,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "sg",
        category: UnitCategory::Mass,
        factor: 14_593.902_937_206_365,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lbm",
        category: UnitCategory::Mass,
        factor: 453.592_37,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "u",
        category: UnitCategory::Mass,
        factor: 1.660_539_066_6e-24,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ozm",
        category: UnitCategory::Mass,
        factor: 28.349_523_125,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "grain",
        category: UnitCategory::Mass,
        factor: 0.064_798_91,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cwt",
        category: UnitCategory::Mass,
        factor: 45_359.237,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "shweight",
        category: UnitCategory::Mass,
        factor: 45_359.237,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_cwt",
        category: UnitCategory::Mass,
        factor: 50_802.345_44,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lcwt",
        category: UnitCategory::Mass,
        factor: 50_802.345_44,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "hweight",
        category: UnitCategory::Mass,
        factor: 50_802.345_44,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "stone",
        category: UnitCategory::Mass,
        factor: 6_350.293_18,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ton",
        category: UnitCategory::Mass,
        factor: 907_184.74,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_ton",
        category: UnitCategory::Mass,
        factor: 1_016_046.908_8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "LTON",
        category: UnitCategory::Mass,
        factor: 1_016_046.908_8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "brton",
        category: UnitCategory::Mass,
        factor: 1_016_046.908_8,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Distance (meters)
    UnitDef {
        symbol: "m",
        category: UnitCategory::Distance,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi",
        category: UnitCategory::Distance,
        factor: 1_609.344,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi",
        category: UnitCategory::Distance,
        factor: 1_852.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in",
        category: UnitCategory::Distance,
        factor: 0.0254,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft",
        category: UnitCategory::Distance,
        factor: 0.3048,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd",
        category: UnitCategory::Distance,
        factor: 0.9144,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang",
        category: UnitCategory::Distance,
        factor: 1e-10,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ell",
        category: UnitCategory::Distance,
        factor: 1.143,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly",
        category: UnitCategory::Distance,
        factor: 9.460_730_472_580_8e15,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "parsec",
        category: UnitCategory::Distance,
        factor: 3.085_677_581_491_367e16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "pc",
        category: UnitCategory::Distance,
        factor: 3.085_677_581_491_367e16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt",
        category: UnitCategory::Distance,
        factor: 0.0254 / 72.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica",
        category: UnitCategory::Distance,
        factor: 0.0254 / 72.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "pica",
        category: UnitCategory::Distance,
        factor: 0.0254 / 6.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "survey_mi",
        category: UnitCategory::Distance,
        factor: 1_609.347_218_694_437_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Time (seconds)
    UnitDef {
        symbol: "yr",
        category: UnitCategory::Time,
        factor: 31_557_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "day",
        category: UnitCategory::Time,
        factor: 86_400.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "d",
        category: UnitCategory::Time,
        factor: 86_400.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "hr",
        category: UnitCategory::Time,
        factor: 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mn",
        category: UnitCategory::Time,
        factor: 60.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "min",
        category: UnitCategory::Time,
        factor: 60.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "sec",
        category: UnitCategory::Time,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "s",
        category: UnitCategory::Time,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    // Pressure (pascals)
    UnitDef {
        symbol: "Pa",
        category: UnitCategory::Pressure,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "p",
        category: UnitCategory::Pressure,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "atm",
        category: UnitCategory::Pressure,
        factor: 101_325.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "at",
        category: UnitCategory::Pressure,
        factor: 101_325.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mmHg",
        category: UnitCategory::Pressure,
        factor: 133.322_387_415,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "psi",
        category: UnitCategory::Pressure,
        factor: 6_894.757_293_168_361,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Torr",
        category: UnitCategory::Pressure,
        factor: 101_325.0 / 760.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Force (newtons)
    UnitDef {
        symbol: "N",
        category: UnitCategory::Force,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "dyn",
        category: UnitCategory::Force,
        factor: 1e-5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "dy",
        category: UnitCategory::Force,
        factor: 1e-5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lbf",
        category: UnitCategory::Force,
        factor: 4.448_221_615_260_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Energy (joules)
    UnitDef {
        symbol: "J",
        category: UnitCategory::Energy,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "e",
        category: UnitCategory::Energy,
        factor: 1e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "c",
        category: UnitCategory::Energy,
        factor: 4.184,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cal",
        category: UnitCategory::Energy,
        factor: 4.1868,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "eV",
        category: UnitCategory::Energy,
        factor: 1.602_176_634e-19,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ev",
        category: UnitCategory::Energy,
        factor: 1.602_176_634e-19,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "HPh",
        category: UnitCategory::Energy,
        factor: 2_684_519.537_696_172_7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "hh",
        category: UnitCategory::Energy,
        factor: 2_684_519.537_696_172_7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Wh",
        category: UnitCategory::Energy,
        factor: 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "wh",
        category: UnitCategory::Energy,
        factor: 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "flb",
        category: UnitCategory::Energy,
        factor: 1.355_817_948_331_400_3,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "BTU",
        category: UnitCategory::Energy,
        factor: 1_055.055_852_62,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "btu",
        category: UnitCategory::Energy,
        factor: 1_055.055_852_62,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Power (watts)
    UnitDef {
        symbol: "HP",
        category: UnitCategory::Power,
        factor: 745.699_871_582_270_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "h",
        category: UnitCategory::Power,
        factor: 745.699_871_582_270_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "PS",
        category: UnitCategory::Power,
        factor: 735.498_75,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "W",
        category: UnitCategory::Power,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "w",
        category: UnitCategory::Power,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    // Magnetism (tesla)
    UnitDef {
        symbol: "T",
        category: UnitCategory::Magnetism,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ga",
        category: UnitCategory::Magnetism,
        factor: 1e-4,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Temperature (special conversion)
    UnitDef {
        symbol: "C",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cel",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "F",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "fah",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "K",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "kel",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Rank",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Reau",
        category: UnitCategory::Temperature,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Volume (liters)
    UnitDef {
        symbol: "tsp",
        category: UnitCategory::Volume,
        factor: 0.004_928_921_593_75,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "tspm",
        category: UnitCategory::Volume,
        factor: 0.005,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "tbs",
        category: UnitCategory::Volume,
        factor: 0.014_786_764_781_25,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "oz",
        category: UnitCategory::Volume,
        factor: 0.029_573_529_562_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "cup",
        category: UnitCategory::Volume,
        factor: 0.236_588_236_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "pt",
        category: UnitCategory::Volume,
        factor: 0.473_176_473,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "us_pt",
        category: UnitCategory::Volume,
        factor: 0.473_176_473,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_pt",
        category: UnitCategory::Volume,
        factor: 0.568_261_25,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "qt",
        category: UnitCategory::Volume,
        factor: 0.946_352_946,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_qt",
        category: UnitCategory::Volume,
        factor: 1.136_522_5,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "gal",
        category: UnitCategory::Volume,
        factor: 3.785_411_784,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "uk_gal",
        category: UnitCategory::Volume,
        factor: 4.546_09,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "l",
        category: UnitCategory::Volume,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "L",
        category: UnitCategory::Volume,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "lt",
        category: UnitCategory::Volume,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m3",
        category: UnitCategory::Volume,
        factor: 1_000.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m^3",
        category: UnitCategory::Volume,
        factor: 1_000.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang3",
        category: UnitCategory::Volume,
        factor: 1e-27,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang^3",
        category: UnitCategory::Volume,
        factor: 1e-27,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "barrel",
        category: UnitCategory::Volume,
        factor: 158.987_294_928,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "bushel",
        category: UnitCategory::Volume,
        factor: 35.239_070_166_88,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft3",
        category: UnitCategory::Volume,
        factor: 28.316_846_592,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft^3",
        category: UnitCategory::Volume,
        factor: 28.316_846_592,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in3",
        category: UnitCategory::Volume,
        factor: 0.016_387_064,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in^3",
        category: UnitCategory::Volume,
        factor: 0.016_387_064,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly3",
        category: UnitCategory::Volume,
        factor: 8.467_866_646_237_156e50,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly^3",
        category: UnitCategory::Volume,
        factor: 8.467_866_646_237_156e50,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi3",
        category: UnitCategory::Volume,
        factor: 4_168_181_825_440.579,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi^3",
        category: UnitCategory::Volume,
        factor: 4_168_181_825_440.579,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd3",
        category: UnitCategory::Volume,
        factor: 764.554_857_984,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd^3",
        category: UnitCategory::Volume,
        factor: 764.554_857_984,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi3",
        category: UnitCategory::Volume,
        factor: 6_352_182_208_000.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi^3",
        category: UnitCategory::Volume,
        factor: 6_352_182_208_000.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt^3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica^3",
        category: UnitCategory::Volume,
        factor: 4.394_168e-8,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "GRT",
        category: UnitCategory::Volume,
        factor: 2_831.684_659_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "regton",
        category: UnitCategory::Volume,
        factor: 2_831.684_659_2,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "MTON",
        category: UnitCategory::Volume,
        factor: 1_132.673_863_68,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Area (square meters)
    UnitDef {
        symbol: "uk_acre",
        category: UnitCategory::Area,
        factor: 4_046.856_422_4,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "us_acre",
        category: UnitCategory::Area,
        factor: 4_046.872_609_874_252,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang2",
        category: UnitCategory::Area,
        factor: 1e-20,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ang^2",
        category: UnitCategory::Area,
        factor: 1e-20,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ar",
        category: UnitCategory::Area,
        factor: 100.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft2",
        category: UnitCategory::Area,
        factor: 0.092_903_04,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ft^2",
        category: UnitCategory::Area,
        factor: 0.092_903_04,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ha",
        category: UnitCategory::Area,
        factor: 10_000.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in2",
        category: UnitCategory::Area,
        factor: 0.000_645_16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "in^2",
        category: UnitCategory::Area,
        factor: 0.000_645_16,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly2",
        category: UnitCategory::Area,
        factor: 8.950_542_107_481_89e31,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "ly^2",
        category: UnitCategory::Area,
        factor: 8.950_542_107_481_89e31,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m2",
        category: UnitCategory::Area,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m^2",
        category: UnitCategory::Area,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Morgen",
        category: UnitCategory::Area,
        factor: 2_500.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi2",
        category: UnitCategory::Area,
        factor: 2_589_988.110_336,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mi^2",
        category: UnitCategory::Area,
        factor: 2_589_988.110_336,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi2",
        category: UnitCategory::Area,
        factor: 3_429_904.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Nmi^2",
        category: UnitCategory::Area,
        factor: 3_429_904.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Picapt^2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "Pica^2",
        category: UnitCategory::Area,
        factor: 1.244_521_604_938_271_6e-7,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd2",
        category: UnitCategory::Area,
        factor: 0.836_127_36,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "yd^2",
        category: UnitCategory::Area,
        factor: 0.836_127_36,
        metric_prefix: false,
        binary_prefix: false,
    },
    // Information (bits)
    UnitDef {
        symbol: "bit",
        category: UnitCategory::Information,
        factor: 1.0,
        metric_prefix: true,
        binary_prefix: true,
    },
    UnitDef {
        symbol: "byte",
        category: UnitCategory::Information,
        factor: 8.0,
        metric_prefix: true,
        binary_prefix: true,
    },
    // Speed (meters/second)
    UnitDef {
        symbol: "admkn",
        category: UnitCategory::Speed,
        factor: 1_853.184 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "kn",
        category: UnitCategory::Speed,
        factor: 1_852.0 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/h",
        category: UnitCategory::Speed,
        factor: 1.0 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/hr",
        category: UnitCategory::Speed,
        factor: 1.0 / 3_600.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/s",
        category: UnitCategory::Speed,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "m/sec",
        category: UnitCategory::Speed,
        factor: 1.0,
        metric_prefix: false,
        binary_prefix: false,
    },
    UnitDef {
        symbol: "mph",
        category: UnitCategory::Speed,
        factor: 0.447_04,
        metric_prefix: false,
        binary_prefix: false,
    },
];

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
                .find(|def| def.symbol == rest && def.binary_prefix)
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
                .find(|def| def.symbol == rest && def.metric_prefix)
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
