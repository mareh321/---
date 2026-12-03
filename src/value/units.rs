use super::{display_number_precision, Dimensions, NumberDisplay, Value};

const BASE: [&str; 7] = ["m", "kg", "s", "A", "K", "mol", "cd"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnitSystem {
    #[default]
    Legacy,
    Si,
    Mks,
    Cgs,
    Us,
    None,
}

impl UnitSystem {
    pub const ALL: [Self; 5] = [Self::Si, Self::Mks, Self::Cgs, Self::Us, Self::None];

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|system| system.key() == key)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Legacy | Self::Si => "si",
            Self::Mks => "mks",
            Self::Cgs => "cgs",
            Self::Us => "us",
            Self::None => "none",
        }
    }

    pub(crate) fn constant(self, name: &str) -> Option<Value> {
        if self == Self::None && !matches!(name, "π" | "e" | "i") {
            return None;
        }
        Value::constant(name)
    }
}

const BASE_QUANTITIES: [&str; 7] = [
    "length",
    "mass",
    "time",
    "current",
    "thermodynamic_temperature",
    "amount_of_substance",
    "luminous_intensity",
];
const DERIVED_QUANTITIES: [(&str, &str); 12] = [
    ("force", "N"),
    ("pressure", "Pa"),
    ("energy", "J"),
    ("power", "W"),
    ("frequency", "Hz"),
    ("electric_potential", "V"),
    ("resistance", "Ω"),
    ("charge", "C"),
    ("area", "m²"),
    ("volume", "m³"),
    ("velocity", "m/s"),
    ("acceleration", "m/s²"),
];

pub(crate) fn canonical_unit(name: &str) -> Option<&'static str> {
    Some(match name {
        "meter" => "m",
        "nanometer" => "nm",
        "micron" | "micrometer" => "µm",
        "millimeter" => "mm",
        "centimeter" => "cm",
        "decimeter" => "dm",
        "kilometer" => "km",
        "inch" => "in",
        "foot" => "ft",
        "yard" => "yd",
        "mile" => "mi",
        "milligram" => "mg",
        "gram" => "g",
        "kilogram" => "kg",
        "pound" => "lb",
        "tonne" => "tonne",
        "second" => "s",
        "millisecond" => "ms",
        "minute" => "min",
        "hour" => "hr",
        "day" => "day",
        "ampere" => "A",
        "kelvin" => "K",
        "mole" => "mol",
        "candela" => "cd",
        "coulomb" => "C",
        "statcoulomb" => "statC",
        "statvolt" => "statV",
        "barye" => "Ba",
        "newton" => "N",
        "kilonewton" => "kN",
        "dyne" => "dyn",
        "pound_force" => "lbf",
        "pascal" => "Pa",
        "kilopascal" => "kPa",
        "megapascal" => "MPa",
        "bar" => "bar",
        "psi" | "pound_per_square_inch" | "pounds_per_sq_inch" => "psi",
        "joule" => "J",
        "kilojoule" => "kJ",
        "erg" => "erg",
        "watt" => "W",
        "kilowatt" => "kW",
        "horsepower" => "hp",
        "hertz" => "Hz",
        "volt" => "V",
        "ohm" => "Ω",
        "square_meter" => "m²",
        "cubic_meter" => "m³",
        "liter" => "L",
        "meter_per_second" => "m/s",
        "meter_per_second_squared" => "m/s²",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct UnitDisplay {
    system: UnitSystem,
    base: [&'static str; 7],
    derived: [Option<&'static str>; DERIVED_QUANTITIES.len()],
}

impl Default for UnitDisplay {
    fn default() -> Self {
        Self::new(UnitSystem::Legacy)
    }
}

impl UnitDisplay {
    pub(crate) fn new(system: UnitSystem) -> Self {
        let mut base = BASE;
        let mut derived = [None; DERIVED_QUANTITIES.len()];
        let standard_si = [
            Some("N"),
            Some("Pa"),
            Some("J"),
            Some("W"),
            None,
            Some("V"),
            Some("Ω"),
            Some("C"),
        ];
        match system {
            UnitSystem::Si | UnitSystem::Mks => {
                derived[..standard_si.len()].copy_from_slice(&standard_si);
                if system == UnitSystem::Mks {
                    base[3] = "C";
                }
            }
            UnitSystem::Cgs => {
                base[0] = "cm";
                base[1] = "g";
                derived[..8].copy_from_slice(&[
                    Some("dyn"),
                    Some("Ba"),
                    Some("erg"),
                    Some("W"),
                    None,
                    Some("statV"),
                    None,
                    Some("statC"),
                ]);
            }
            UnitSystem::Us => {
                base[0] = "ft";
                base[1] = "lb";
                derived[..8].copy_from_slice(&[
                    Some("lbf"),
                    Some("psi"),
                    None,
                    Some("W"),
                    None,
                    Some("V"),
                    Some("Ω"),
                    Some("C"),
                ]);
            }
            UnitSystem::Legacy | UnitSystem::None => {}
        }
        Self {
            system,
            base,
            derived,
        }
    }

    pub(crate) fn customize(&mut self, quantity: &str, name: &str, derived: bool) {
        let Some(symbol) = canonical_unit(name) else {
            return;
        };
        let Some(unit) = Value::constant(symbol) else {
            return;
        };
        if derived {
            if let Some(axis) = DERIVED_QUANTITIES.iter().position(|&(q, _)| q == quantity) {
                if Value::constant(DERIVED_QUANTITIES[axis].1)
                    .is_some_and(|expected| unit.compatible(expected))
                {
                    self.derived[axis] = Some(symbol);
                }
            }
        } else {
            let axis = BASE_QUANTITIES
                .iter()
                .position(|&q| q == quantity)
                .or_else(|| (self.system == UnitSystem::Mks && quantity == "charge").then_some(3));
            if let Some(axis) = axis {
                if Value::constant(self.base[axis])
                    .is_some_and(|expected| unit.compatible(expected))
                {
                    self.base[axis] = symbol;
                }
            }
        }
    }

    pub(crate) fn result_units(self, value: &Value, display: NumberDisplay) -> (f64, String) {
        if value.dimensionless() {
            return (1., String::new());
        }
        if display.simplify_units {
            for symbol in self.derived.into_iter().flatten() {
                if let Some(unit) = Value::constant(symbol).filter(|unit| value.compatible(*unit)) {
                    return (unit.number, format!(" {symbol}"));
                }
            }
        }
        let mut dimensions = value.dimensions;
        let mut scale = 1.;
        let mut axes = self.base;
        let electric = dimensions.exponent(3);
        if electric.0 != 0 && self.system == UnitSystem::Mks {
            let shift = Dimensions::integer([0, 0, -1, 0, 0, 0, 0]).raise(electric.0, electric.1);
            dimensions = shift
                .and_then(|shift| dimensions.combine(shift, 1))
                .unwrap_or(dimensions);
        }
        if self.system == UnitSystem::Cgs {
            if let Some((converted, conversion)) = cgs_dimensions(dimensions) {
                dimensions = converted;
                scale = conversion;
            }
        }
        if self.system == UnitSystem::None {
            axes = BASE;
        }
        let mut numerators = Vec::new();
        let mut denominators = Vec::new();
        for (axis, symbol) in axes.into_iter().enumerate() {
            let (numerator, denominator) = dimensions.exponent(axis);
            if numerator == 0 {
                continue;
            }
            let exponent = numerator as f64 / denominator as f64;
            if let Some(unit) = Value::constant(symbol) {
                scale *= unit.number.powf(exponent);
            }
            let divide = display.format_units && numerator < 0;
            let numerator = if divide { -numerator } else { numerator };
            let mut factor = symbol.to_string();
            if numerator != denominator {
                let exponent = if denominator == 1 {
                    numerator.to_string()
                } else if display.fractional_unit_exponents {
                    format!("({numerator}/{denominator})")
                } else {
                    display_number_precision(numerator as f64 / denominator as f64, 8)
                };
                factor.push('^');
                factor.push_str(&exponent);
            }
            if divide {
                denominators.push(factor);
            } else {
                numerators.push(factor);
            }
        }
        let mut suffix = if numerators.is_empty() {
            String::from(" 1")
        } else {
            format!(" {}", numerators.join(" "))
        };
        if !denominators.is_empty() {
            suffix.push('/');
            let denominator = denominators.join(" ");
            if denominators.len() == 1 {
                suffix.push_str(&denominator);
            } else {
                suffix.push_str(&format!("({denominator})"));
            }
        }
        if !scale.is_finite()
            || scale <= 0.
            || !((value.number / scale).is_finite() && (value.imaginary / scale).is_finite())
        {
            return UnitDisplay::default().result_units(
                value,
                NumberDisplay {
                    simplify_units: false,
                    ..display
                },
            );
        }
        (scale, suffix)
    }
}

fn cgs_dimensions(dimensions: Dimensions) -> Option<(Dimensions, f64)> {
    let electric = dimensions.exponent(3);
    if electric.0 == 0 {
        return Some((dimensions, 1.));
    }
    let shift = Dimensions::integer([3, 1, -4, -2, 0, 0, 0])
        .raise(electric.0, electric.1 * 2)
        .ok()?;
    let converted = dimensions.combine(shift, 1).ok()?;
    let statampere = Value::constant("statA")?;
    let mechanical_factor = 0.01_f64.powf(1.5) * 0.001_f64.sqrt();
    let conversion =
        (statampere.number / mechanical_factor).powf(electric.0 as f64 / electric.1 as f64);
    Some((converted, conversion))
}

pub(crate) fn to_cgs_dimensions(value: Value) -> Option<Value> {
    let (dimensions, conversion) = cgs_dimensions(value.dimensions)?;
    Value::from_complex(value.z() / conversion, dimensions).ok()
}
