use num_complex::Complex64;
use std::fmt;

pub type Calc<T> = Result<T, String>;
pub(crate) const DIVISION_BY_ZERO: &str = "деление на ноль";
pub(crate) const NONFINITE_RESULT: &str = "результат не является конечным числом";
const ZERO: Dimensions = Dimensions::integer([0; 7]);
mod units;
pub use units::UnitSystem;
pub(crate) use units::{canonical_unit, to_cgs_dimensions, UnitDisplay};

pub fn display_number(number: f64) -> String {
    display_number_precision(number, 12)
}

pub fn display_number_precision(number: f64, digits: usize) -> String {
    general_number(number, digits, false, None)
}

fn general_number(number: f64, digits: usize, keep_zeros: bool, threshold: Option<u8>) -> String {
    if !number.is_finite() {
        return number.to_string();
    }
    let digits = digits.clamp(1, 15);
    let frac = digits - 1;
    let number = if number == 0. { 0. } else { number };
    let scientific = format!("{number:.frac$e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("формат e содержит показатель степени");
    let exponent: i32 = exponent.parse().expect("показатель степени — целое число");
    if number == 0. || decimal_exponents(digits, threshold).contains(&exponent) {
        if exponent > frac as i32 {
            // The rounded mantissa already contains all significant digits.
            let mut decimal = mantissa.replace('.', "");
            decimal.extend(std::iter::repeat_n('0', (exponent - frac as i32) as usize));
            return decimal;
        }
        let precision = (frac as i32 - exponent) as usize;
        let decimal = format!("{number:.precision$}");
        if precision > 0 && !keep_zeros {
            return decimal.trim_end_matches('0').trim_end_matches('.').into();
        }
        return decimal;
    }
    format!(
        "{}e{exponent}",
        if keep_zeros {
            mantissa
        } else {
            trim_decimal_zeros(mantissa)
        }
    )
}

fn decimal_exponents(digits: usize, threshold: Option<u8>) -> std::ops::Range<i32> {
    threshold.map_or(-4..(digits as i32).max(4), |limit| {
        let limit = i32::from(limit);
        (1 - limit)..limit
    })
}

fn native_general_number(number: f64, places: usize, keep_zeros: bool, threshold: u8) -> String {
    let limit = i32::from(threshold);
    let decimal_magnitudes = (1. / 10_f64.powi(limit - 1))..10_f64.powi(limit);
    if number == 0. || decimal_magnitudes.contains(&number.abs()) {
        let fixed = fixed_number(number, places);
        return if keep_zeros {
            fixed
        } else {
            trim_decimal_zeros(&fixed).to_owned()
        };
    }
    let scientific = format!("{number:.places$e}");
    if keep_zeros {
        scientific
    } else {
        let (mantissa, exponent) = scientific.split_once('e').unwrap();
        format!("{}e{exponent}", trim_decimal_zeros(mantissa))
    }
}

fn fixed_number(number: f64, digits: usize) -> String {
    let result = format!("{number:.digits$}");
    match result.strip_prefix('-') {
        Some(unsigned) if unsigned.bytes().all(|c| matches!(c, b'0' | b'.')) => unsigned.to_owned(),
        _ => result,
    }
}

fn trim_decimal_zeros(mantissa: &str) -> &str {
    if mantissa.contains('.') {
        mantissa.trim_end_matches('0').trim_end_matches('.')
    } else {
        mantissa
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResultFormat {
    #[default]
    General,
    Fixed,
    Scientific,
    Engineering,
    Fraction,
}

impl ResultFormat {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::Fixed,
        Self::Scientific,
        Self::Engineering,
        Self::Fraction,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Fixed => "fixed",
            Self::Scientific => "scientific",
            Self::Engineering => "engineering",
            Self::Fraction => "fraction",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResultRadix {
    #[default]
    Decimal,
    Binary,
    Octal,
    Hexadecimal,
}

impl ResultRadix {
    pub const ALL: [Self; 4] = [Self::Decimal, Self::Binary, Self::Octal, Self::Hexadecimal];

    pub fn key(self) -> &'static str {
        match self {
            Self::Decimal => "dec",
            Self::Binary => "bin",
            Self::Octal => "oct",
            Self::Hexadecimal => "hex",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.key() == key)
    }

    fn base(self) -> Option<(u32, char)> {
        match self {
            Self::Decimal => None,
            Self::Binary => Some((2, 'b')),
            Self::Octal => Some((8, 'o')),
            Self::Hexadecimal => Some((16, 'h')),
        }
    }

    fn digits(self, number: u64) -> String {
        match self {
            Self::Binary => format!("{number:b}"),
            Self::Octal => format!("{number:o}"),
            Self::Hexadecimal => format!("{number:x}"),
            Self::Decimal => number.to_string(),
        }
    }

    fn fixed(self, number: f64, places: usize, keep_zeros: bool) -> Option<String> {
        let (base, suffix) = self.base()?;
        let magnitude = number.abs();
        if magnitude > (1_u64 << 53) as f64 {
            return None;
        }
        let scale = u64::from(base).pow(places as u32);
        let mut whole = magnitude.trunc() as u64;
        let mut fraction = (magnitude.fract() * scale as f64).round() as u64;
        if fraction == scale {
            whole += 1;
            fraction = 0;
        }
        let sign = if number < 0. && (whole != 0 || fraction != 0) {
            "-"
        } else {
            ""
        };
        let whole = self.digits(whole);
        let prefix = if whole.as_bytes()[0].is_ascii_alphabetic() {
            "0"
        } else {
            ""
        };
        let padded = if places == 0 {
            String::new()
        } else {
            let digits = self.digits(fraction);
            format!("{digits:0>places$}")
        };
        let padded = if keep_zeros {
            &padded
        } else {
            padded.trim_end_matches('0')
        };
        let point = if padded.is_empty() { "" } else { "." };
        Some(format!("{sign}{prefix}{whole}{point}{padded}{suffix}"))
    }

    fn format(self, number: f64, display: NumberDisplay) -> Option<String> {
        let (base, _) = self.base()?;
        let places = display
            .native_decimal_places
            .unwrap_or(display.digits)
            .min(15);
        let zeros = display.trailing_zeros == Some(true);
        if display.mode == ResultFormat::General && number != 0. {
            let radix = f64::from(base);
            let exponent = (number.abs().log2() / radix.log2()).floor() as i32;
            let bounds = if display.native_decimal_places.is_some() {
                let edge = i32::from(display.exponent_threshold.unwrap_or(3));
                -edge..edge
            } else {
                decimal_exponents(display.digits, display.exponent_threshold)
            };
            if !bounds.contains(&exponent) {
                let scale = (radix.log2() as i32) * exponent;
                let normalized = if scale >= -1022 {
                    number / 2_f64.powi(scale)
                } else {
                    number * 2_f64.powi(1022) / 2_f64.powi(scale + 1022)
                };
                let mantissa = self.fixed(normalized, places, zeros)?;
                let base = self.fixed(radix, 0, false)?;
                let exponent = self.fixed(f64::from(exponent), 0, false)?;
                return Some(format!("{mantissa} × {base}^{exponent}"));
            }
        }
        self.fixed(number, places, zeros)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultThreshold {
    Off,
    Exponent(u16),
}

impl ResultThreshold {
    pub const MAX_EXPONENT: u16 = 307;

    fn cutoff(self) -> Option<f64> {
        match self {
            Self::Off => None,
            Self::Exponent(digits) => Some(1. / 10_f64.powi(i32::from(digits))),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) enum ResultNotation {
    #[default]
    Plain,
    PowerOfTen,
    PaddedExponent,
    MixedFraction,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct NumberDisplay {
    pub mode: ResultFormat,
    pub digits: usize,
    pub radix: ResultRadix,
    pub native_decimal_places: Option<usize>,
    pub notation: ResultNotation,
    pub trailing_zeros: Option<bool>,
    pub exponent_threshold: Option<u8>,
    pub imaginary_unit: Option<char>,
    pub zero_threshold: Option<ResultThreshold>,
    pub complex_threshold: Option<ResultThreshold>,
    pub fractional_unit_exponents: bool,
    pub expand_nested_arrays: bool,
    pub format_units: bool,
    pub simplify_units: bool,
    pub unit_display: UnitDisplay,
}

impl NumberDisplay {
    fn zero_small_number(self, number: f64) -> f64 {
        match self.zero_threshold.and_then(ResultThreshold::cutoff) {
            Some(cutoff) if number.abs() < cutoff => 0.,
            _ => number,
        }
    }

    pub(crate) fn number(self, number: f64) -> String {
        self.format_number(self.zero_small_number(number))
    }

    fn format_number(self, number: f64) -> String {
        if !number.is_finite() {
            return number.to_string();
        }
        let digits = self.digits.clamp(1, 15);
        let number = if number == 0. { 0. } else { number };
        if matches!(self.mode, ResultFormat::General | ResultFormat::Fixed) {
            if let Some(radix) = self.radix.format(number, self) {
                return radix;
            }
        }
        let formatted = match self.mode {
            ResultFormat::General => {
                let keep_zeros = self.trailing_zeros == Some(true);
                let decimal = match self.native_decimal_places {
                    Some(places) => native_general_number(
                        number,
                        places,
                        keep_zeros,
                        self.exponent_threshold.unwrap_or(3),
                    ),
                    None => general_number(number, digits, keep_zeros, self.exponent_threshold),
                };
                return decimal;
            }
            ResultFormat::Fixed => {
                fixed_number(number, self.native_decimal_places.unwrap_or(digits))
            }
            ResultFormat::Scientific => {
                let places = self.native_decimal_places.unwrap_or(digits);
                format!("{number:.places$e}")
            }
            ResultFormat::Engineering => {
                let places = self.native_decimal_places.unwrap_or(digits);
                // Redistribute the leading digits before rounding, without powers
                // of ten that could underflow for subnormal numbers.
                let scientific = format!("{number:.16e}");
                let (mantissa, exponent) = scientific.split_once('e').unwrap();
                let exponent: i32 = exponent.parse().unwrap();
                let mut engineering = exponent.div_euclid(3) * 3;
                let scaled = mantissa.parse::<f64>().unwrap() * 10_f64.powi(exponent - engineering);
                let mut rounded = format!("{scaled:.places$}");
                let unsigned = rounded.trim_start_matches('-');
                if unsigned == "1000" || unsigned.starts_with("1000.") {
                    engineering += 3;
                    rounded = format!("{:.places$}", scaled.signum());
                }
                format!("{rounded}e{engineering}")
            }
            ResultFormat::Fraction => {
                let accuracy = self.native_decimal_places.unwrap_or(digits);
                return fraction(
                    number,
                    accuracy,
                    matches!(self.notation, ResultNotation::MixedFraction),
                )
                .unwrap_or_else(|| {
                    general_number(number, digits, self.trailing_zeros == Some(true), None)
                });
            }
        };
        if let Some((mantissa, exponent)) = formatted.split_once('e') {
            let mantissa = if self.trailing_zeros == Some(false) {
                trim_decimal_zeros(mantissa)
            } else {
                mantissa
            };
            match self.notation {
                ResultNotation::PowerOfTen => {
                    let superscript: String = exponent
                        .chars()
                        .map(|symbol| match symbol {
                            '-' => '⁻',
                            digit => ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹']
                                [digit.to_digit(10).unwrap() as usize],
                        })
                        .collect();
                    format!("{mantissa} × 10{superscript}")
                }
                ResultNotation::PaddedExponent => {
                    let exponent: i32 = exponent.parse().unwrap();
                    format!("{mantissa}E{exponent:+04}")
                }
                _ => format!("{mantissa}e{exponent}"),
            }
        } else if self.trailing_zeros == Some(false) {
            trim_decimal_zeros(&formatted).to_owned()
        } else {
            formatted
        }
    }
}

fn fraction(number: f64, digits: usize, mixed: bool) -> Option<String> {
    let magnitude = number.abs();
    if magnitude == 0. || magnitude >= 1e9 {
        return None;
    }
    let tolerance = 0.5 * 10_f64.powi(-(digits as i32));
    let mut remainder = magnitude;
    let (mut h0, mut h1, mut k0, mut k1) = (0_i64, 1_i64, 1_i64, 0_i64);
    for _ in 0..24 {
        let part = remainder.floor();
        if part > 1e9 {
            break;
        }
        let part = part as i64;
        let k = part * k1 + k0;
        if k > 10_000 {
            break;
        }
        let h = part * h1 + h0;
        if h != 0 && (magnitude - h as f64 / k as f64).abs() <= tolerance {
            let h = if number.is_sign_negative() { -h } else { h };
            return Some(if k == 1 {
                h.to_string()
            } else if mixed && h.abs() > k {
                format!("{} {}/{k}", h / k, (h % k).abs())
            } else {
                format!("{h}/{k}")
            });
        }
        (h0, h1, k0, k1) = (h1, h, k1, k);
        let rest = remainder.fract();
        if rest == 0. {
            break;
        }
        remainder = rest.recip();
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dimensions {
    powers: [i16; 7],
    denominator: u16,
}

impl Dimensions {
    const fn integer(powers: [i16; 7]) -> Self {
        Self {
            powers,
            denominator: 1,
        }
    }

    fn reduced(powers: [i64; 7], denominator: i64) -> Calc<Self> {
        let factor = powers
            .iter()
            .fold(denominator, |divisor, &power| gcd(divisor, power.abs()));
        let mut result = [0; 7];
        for (out, power) in result.iter_mut().zip(powers) {
            *out = i16::try_from(power / factor).map_err(|_| "слишком большая степень единицы")?;
        }
        let denominator = u16::try_from(denominator / factor)
            .map_err(|_| "слишком большой знаменатель степени единицы")?;
        Ok(Self {
            powers: result,
            denominator,
        })
    }

    fn combine(self, rhs: Self, sign: i64) -> Calc<Self> {
        if rhs == ZERO {
            return Ok(self);
        }
        if self == ZERO && sign == 1 {
            return Ok(rhs);
        }
        if self.denominator == 1 && rhs.denominator == 1 {
            let mut powers = [0; 7];
            for (out, (left, right)) in powers
                .iter_mut()
                .zip(self.powers.into_iter().zip(rhs.powers))
            {
                let summed = if sign == 1 {
                    left.checked_add(right)
                } else {
                    left.checked_sub(right)
                };
                *out = summed.ok_or("слишком большая степень единицы")?;
            }
            return Ok(Self::integer(powers));
        }
        let left = i64::from(self.denominator);
        let right = i64::from(rhs.denominator);
        let powers = std::array::from_fn(|i| {
            i64::from(self.powers[i]) * right + sign * i64::from(rhs.powers[i]) * left
        });
        Self::reduced(powers, left * right)
    }

    fn raise(self, numerator: i64, denominator: i64) -> Calc<Self> {
        Self::reduced(
            self.powers.map(|power| i64::from(power) * numerator),
            i64::from(self.denominator) * denominator,
        )
    }

    fn exponent(self, axis: usize) -> (i64, i64) {
        let numerator = i64::from(self.powers[axis]);
        let denominator = i64::from(self.denominator);
        let factor = gcd(numerator.abs(), denominator);
        (numerator / factor, denominator / factor)
    }
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn unit_exponent(number: f64) -> Calc<(i64, i64)> {
    let magnitude = number.abs();
    let mut remainder = magnitude;
    let (mut h0, mut h1, mut k0, mut k1) = (0_i64, 1_i64, 1_i64, 0_i64);
    for _ in 0..24 {
        let part = remainder.floor();
        if part > 1e9 {
            break;
        }
        let part = part as i64;
        let numerator = part * h1 + h0;
        let denominator = part * k1 + k0;
        if denominator > 4096 {
            break;
        }
        if numerator != 0 || magnitude == 0. {
            let approximation = numerator as f64 / denominator as f64;
            if (magnitude - approximation).abs() <= 8. * f64::EPSILON * magnitude {
                let sign = if number.is_sign_negative() { -1 } else { 1 };
                return Ok((sign * numerator, denominator));
            }
        }
        (h0, h1, k0, k1) = (h1, numerator, k1, denominator);
        let rest = remainder.fract();
        if rest == 0. {
            break;
        }
        remainder = rest.recip();
    }
    Err("требуется рациональная степень размерной величины".into())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub number: f64,
    pub imaginary: f64,
    dimensions: Dimensions,
}

impl Value {
    pub fn scalar(number: f64) -> Calc<Self> {
        Self::new(number, ZERO)
    }

    fn new(number: f64, dimensions: Dimensions) -> Calc<Self> {
        Self::from_complex(Complex64::new(number, 0.), dimensions)
    }

    pub fn complex(real: f64, imaginary: f64) -> Calc<Self> {
        Self::from_complex(Complex64::new(real, imaginary), ZERO)
    }

    fn from_complex(z: Complex64, dimensions: Dimensions) -> Calc<Self> {
        if !z.re.is_finite() || !z.im.is_finite() {
            return Err(NONFINITE_RESULT.into());
        }
        Ok(Self {
            number: z.re,
            imaginary: z.im,
            dimensions,
        })
    }

    fn z(self) -> Complex64 {
        Complex64::new(self.number, self.imaginary)
    }

    pub fn real_scalar(self) -> Calc<f64> {
        if self.dimensions == ZERO && self.imaginary == 0. {
            return Ok(self.number);
        }
        Err("требуется действительное безразмерное число".into())
    }

    pub fn dimensionless(self) -> bool {
        self.dimensions == ZERO
    }

    pub fn magnitude(self) -> f64 {
        self.number.hypot(self.imaginary)
    }

    pub fn constant(name: &str) -> Option<Self> {
        if name == "i" {
            return Self::complex(0., 1.).ok();
        }
        let (number, dimensions) = match name {
            "m" => (1., [1, 0, 0, 0, 0, 0, 0]),
            "nm" => (1e-9, [1, 0, 0, 0, 0, 0, 0]),
            "um" | "µm" => (1e-6, [1, 0, 0, 0, 0, 0, 0]),
            "mm" => (0.001, [1, 0, 0, 0, 0, 0, 0]),
            "cm" => (0.01, [1, 0, 0, 0, 0, 0, 0]),
            "dm" => (0.1, [1, 0, 0, 0, 0, 0, 0]),
            "km" => (1000., [1, 0, 0, 0, 0, 0, 0]),
            "in" => (0.0254, [1, 0, 0, 0, 0, 0, 0]),
            "ft" => (0.3048, [1, 0, 0, 0, 0, 0, 0]),
            "yd" => (0.9144, [1, 0, 0, 0, 0, 0, 0]),
            "mi" => (1609.344, [1, 0, 0, 0, 0, 0, 0]),
            "mg" => (1e-6, [0, 1, 0, 0, 0, 0, 0]),
            "g" => (0.001, [0, 1, 0, 0, 0, 0, 0]),
            "kg" => (1., [0, 1, 0, 0, 0, 0, 0]),
            "tonne" => (1000., [0, 1, 0, 0, 0, 0, 0]),
            "lb" | "lbs" => (0.45359237, [0, 1, 0, 0, 0, 0, 0]),
            "ns" => (1e-9, [0, 0, 1, 0, 0, 0, 0]),
            "us" | "µs" => (1e-6, [0, 0, 1, 0, 0, 0, 0]),
            "ms" => (0.001, [0, 0, 1, 0, 0, 0, 0]),
            "s" => (1., [0, 0, 1, 0, 0, 0, 0]),
            "min" => (60., [0, 0, 1, 0, 0, 0, 0]),
            "hr" => (3600., [0, 0, 1, 0, 0, 0, 0]),
            "day" => (86400., [0, 0, 1, 0, 0, 0, 0]),
            "mA" => (0.001, [0, 0, 0, 1, 0, 0, 0]),
            "A" => (1., [0, 0, 0, 1, 0, 0, 0]),
            "kA" => (1000., [0, 0, 0, 1, 0, 0, 0]),
            "K" | "degC" | "°C" | "Δ°C" | "ddegC" => (1., [0, 0, 0, 0, 1, 0, 0]),
            "degF" | "°F" | "Δ°F" | "ddegF" | "°R" => (5. / 9., [0, 0, 0, 0, 1, 0, 0]),
            "mol" => (1., [0, 0, 0, 0, 0, 1, 0]),
            "cd" => (1., [0, 0, 0, 0, 0, 0, 1]),
            "C" => (1., [0, 0, 1, 1, 0, 0, 0]),
            "statA" => (1. / 2_997_924_580., [0, 0, 0, 1, 0, 0, 0]),
            "statC" => (1. / 2_997_924_580., [0, 0, 1, 1, 0, 0, 0]),
            "statV" => (299.792_458, [2, 1, -3, -1, 0, 0, 0]),
            "Ba" => (0.1, [-1, 1, -2, 0, 0, 0, 0]),
            "dyn" => (1e-5, [1, 1, -2, 0, 0, 0, 0]),
            "lbf" => (4.448_221_615_260_5, [1, 1, -2, 0, 0, 0, 0]),
            "erg" => (1e-7, [2, 1, -2, 0, 0, 0, 0]),
            "m²" => (1., [2, 0, 0, 0, 0, 0, 0]),
            "m³" => (1., [3, 0, 0, 0, 0, 0, 0]),
            "m/s" => (1., [1, 0, -1, 0, 0, 0, 0]),
            "m/s²" => (1., [1, 0, -2, 0, 0, 0, 0]),
            "mN" => (0.001, [1, 1, -2, 0, 0, 0, 0]),
            "N" => (1., [1, 1, -2, 0, 0, 0, 0]),
            "kN" => (1000., [1, 1, -2, 0, 0, 0, 0]),
            "MN" => (1e6, [1, 1, -2, 0, 0, 0, 0]),
            "Pa" => (1., [-1, 1, -2, 0, 0, 0, 0]),
            "kPa" => (1000., [-1, 1, -2, 0, 0, 0, 0]),
            "MPa" => (1e6, [-1, 1, -2, 0, 0, 0, 0]),
            "GPa" => (1e9, [-1, 1, -2, 0, 0, 0, 0]),
            "bar" => (1e5, [-1, 1, -2, 0, 0, 0, 0]),
            "atm" => (101_325., [-1, 1, -2, 0, 0, 0, 0]),
            "psi" => (6894.757293168, [-1, 1, -2, 0, 0, 0, 0]),
            "mmHg" => (133.322387415, [-1, 1, -2, 0, 0, 0, 0]),
            "mJ" => (0.001, [2, 1, -2, 0, 0, 0, 0]),
            "J" => (1., [2, 1, -2, 0, 0, 0, 0]),
            "kJ" => (1000., [2, 1, -2, 0, 0, 0, 0]),
            "MJ" => (1e6, [2, 1, -2, 0, 0, 0, 0]),
            "Wh" => (3600., [2, 1, -2, 0, 0, 0, 0]),
            "kWh" => (3.6e6, [2, 1, -2, 0, 0, 0, 0]),
            "cal" => (4.184, [2, 1, -2, 0, 0, 0, 0]),
            "kcal" => (4184., [2, 1, -2, 0, 0, 0, 0]),
            "mW" => (0.001, [2, 1, -3, 0, 0, 0, 0]),
            "W" => (1., [2, 1, -3, 0, 0, 0, 0]),
            "kW" => (1000., [2, 1, -3, 0, 0, 0, 0]),
            "MW" => (1e6, [2, 1, -3, 0, 0, 0, 0]),
            "hp" => (745.6998715822702, [2, 1, -3, 0, 0, 0, 0]),
            "Hz" => (1., [0, 0, -1, 0, 0, 0, 0]),
            "kHz" => (1000., [0, 0, -1, 0, 0, 0, 0]),
            "MHz" => (1e6, [0, 0, -1, 0, 0, 0, 0]),
            "GHz" => (1e9, [0, 0, -1, 0, 0, 0, 0]),
            "rpm" => (std::f64::consts::TAU / 60., [0, 0, -1, 0, 0, 0, 0]),
            "mV" => (0.001, [2, 1, -3, -1, 0, 0, 0]),
            "V" => (1., [2, 1, -3, -1, 0, 0, 0]),
            "kV" => (1000., [2, 1, -3, -1, 0, 0, 0]),
            "Ω" | "ohm" => (1., [2, 1, -3, -2, 0, 0, 0]),
            "kΩ" => (1000., [2, 1, -3, -2, 0, 0, 0]),
            "MΩ" => (1e6, [2, 1, -3, -2, 0, 0, 0]),
            "mL" => (1e-6, [3, 0, 0, 0, 0, 0, 0]),
            "L" => (0.001, [3, 0, 0, 0, 0, 0, 0]),
            "rad" => (1., [0; 7]),
            "deg" => (std::f64::consts::PI / 180., [0; 7]),
            "π" => (std::f64::consts::PI, [0; 7]),
            "e" => (std::f64::consts::E, [0; 7]),
            _ => return None,
        };
        Self::new(number, Dimensions::integer(dimensions)).ok()
    }

    pub fn compatible(self, other: Self) -> bool {
        self.dimensions == other.dimensions
    }

    pub fn multiply_number(self, number: f64) -> Calc<Self> {
        Self::from_complex(self.z() * number, self.dimensions)
    }

    pub fn with_number(self, number: f64) -> Calc<Self> {
        Self::new(number, self.dimensions)
    }

    pub fn in_units(self, unit: Self) -> Calc<Self> {
        if !self.compatible(unit) || unit.number == 0. || unit.imaginary != 0. {
            return Err("несовместимая или нулевая единица результата".into());
        }
        Self::from_complex(self.z() / unit.number, ZERO)
    }

    pub(crate) fn power_ratio(self, numerator: i16, denominator: u16) -> Calc<Self> {
        if denominator == 0 {
            return Err("знаменатель степени единицы равен нулю".into());
        }
        let dimensions = self
            .dimensions
            .raise(i64::from(numerator), i64::from(denominator))?;
        let number = self
            .number
            .powf(f64::from(numerator) / f64::from(denominator));
        Self::new(number, dimensions)
    }

    pub fn logarithm(self, base: Self) -> Calc<Self> {
        if !self.dimensionless() {
            return Err("log требует безразмерный аргумент".into());
        }
        if self.number == 0. && self.imaginary == 0. {
            return Err("логарифм нуля не определён".into());
        }
        let base = base.real_scalar()?;
        if base <= 0. || base == 1. {
            return Err("log: основание должно быть положительным и отличным от единицы".into());
        }
        Self::from_complex(self.z().ln() / base.ln(), ZERO)
    }

    pub fn round_decimal(self, places: Self) -> Calc<Self> {
        if !self.dimensionless() {
            return Err("round требует безразмерный аргумент".into());
        }
        let requested_places = places.real_scalar()?;
        let places = requested_places.round();
        // Mathcad accepts near-integer precision values from numerical expressions.
        if (requested_places - places).abs() > 1e-11 * places.abs().max(1.) {
            return Err("round: число десятичных знаков должно быть целым".into());
        }
        if places <= -308. {
            return Self::scalar(0.);
        }
        let scale = 10_f64.powf(places.abs());
        let round_part = |number: f64| {
            if places >= 0. {
                let scaled = number * scale;
                if scaled.abs() >= (1_u64 << 52) as f64 || !scale.is_finite() {
                    return number;
                }
                scaled.round() / scale
            } else {
                (number / scale).round() * scale
            }
        };
        Self::complex(round_part(self.number), round_part(self.imaginary))
    }

    pub fn binary(self, op: &str, other: Self) -> Calc<Self> {
        match op {
            "plus" | "minus" => {
                if !self.compatible(other) {
                    return Err("несовместимые размерности при сложении или вычитании".into());
                }
                let z = if op == "plus" {
                    self.z() + other.z()
                } else {
                    self.z() - other.z()
                };
                Self::from_complex(z, self.dimensions)
            }
            "mult" | "scale" | "div" => {
                let divide = op == "div";
                if divide && other.number == 0. && other.imaginary == 0. {
                    return Err(DIVISION_BY_ZERO.into());
                }
                let dimensions = self
                    .dimensions
                    .combine(other.dimensions, if divide { -1 } else { 1 })?;
                let number = if divide && other.imaginary == 0. {
                    self.z() / other.number
                } else if divide {
                    let scale = other.number.abs().max(other.imaginary.abs());
                    let divisor = other.z() / scale;
                    (self.z() / scale) / divisor
                } else {
                    self.z() * other.z()
                };
                Self::from_complex(number, dimensions)
            }
            "pow" => {
                if other.dimensions != ZERO || (self.dimensions != ZERO && other.imaginary != 0.) {
                    return Err("показатель степени должен быть безразмерным".into());
                }
                let dimensions = if self.dimensionless() {
                    ZERO
                } else {
                    let (numerator, denominator) = unit_exponent(other.number)?;
                    self.dimensions.raise(numerator, denominator)?
                };
                let z = if self.imaginary == 0.
                    && other.imaginary == 0.
                    && (self.number >= 0. || other.number.fract() == 0.)
                {
                    Complex64::new(self.number.powf(other.number), 0.)
                } else if other.imaginary == 0.
                    && other.number.fract() == 0.
                    && other.number.abs() <= f64::from(i32::MAX)
                {
                    self.z().powi(other.number as i32)
                } else {
                    self.z().powc(other.z())
                };
                Self::from_complex(z, dimensions)
            }
            "equal" | "notEqual" => {
                if !self.compatible(other) {
                    return Err("несовместимые размерности при сравнении".into());
                }
                Self::scalar(f64::from((self.z() == other.z()) == (op == "equal")))
            }
            "lessThan" | "lessOrEqual" | "greaterThan" | "greaterOrEqual" => {
                if !self.compatible(other) || self.imaginary != 0. || other.imaginary != 0. {
                    return Err("сравнение требует действительных величин одной размерности".into());
                }
                let matched = match op {
                    "lessThan" => self.number < other.number,
                    "lessOrEqual" => self.number <= other.number,
                    "greaterThan" => self.number > other.number,
                    _ => self.number >= other.number,
                };
                Self::scalar(f64::from(matched))
            }
            "and" | "or" | "xor" => {
                let left = self.real_scalar()? != 0.;
                let right = other.real_scalar()? != 0.;
                let matched = match op {
                    "and" => left && right,
                    "or" => left || right,
                    _ => left ^ right,
                };
                Self::scalar(f64::from(matched))
            }
            "mod" => {
                let (value, divisor) = (self.real_scalar()?, other.real_scalar()?);
                if divisor == 0. {
                    return Err("деление на ноль".into());
                }
                Self::scalar(value % divisor)
            }
            _ => Err(format!("неподдерживаемая операция {op}")),
        }
    }

    pub fn unary(self, op: &str) -> Calc<Self> {
        match op {
            "neg" | "minus" => return self.multiply_number(-1.),
            "abs" => return Self::new(self.z().norm(), self.dimensions),
            "Re" => return Self::new(self.number, self.dimensions),
            "Im" => return Self::new(self.imaginary, self.dimensions),
            "conj" => return Self::from_complex(self.z().conj(), self.dimensions),
            "arg" => {
                if self.number == 0. && self.imaginary == 0. {
                    return Err("аргумент нуля не определён".into());
                }
                return Self::scalar(self.imaginary.atan2(self.number));
            }
            "sqrt" => return self.binary("pow", Self::scalar(0.5)?),
            _ if self.dimensions != ZERO => {
                return Err(format!("{op} требует безразмерный аргумент"))
            }
            _ => {}
        }
        let z = self.z();
        let number = match op {
            "sin" => z.sin(),
            "cos" => z.cos(),
            "tan" => z.tan(),
            "asin" => z.asin(),
            "acos" => z.acos(),
            "atan" => z.atan(),
            "acot" => std::f64::consts::FRAC_PI_2 - z.atan(),
            "sinh" => z.sinh(),
            "cosh" => z.cosh(),
            "tanh" => z.tanh(),
            "exp" => z.exp(),
            "ln" => z.ln(),
            "log" => return self.logarithm(Self::scalar(10.)?),
            "floor" => return Self::scalar(self.real_scalar()?.floor()),
            "ceil" => return Self::scalar(self.real_scalar()?.ceil()),
            "round" => return self.round_decimal(Self::scalar(0.)?),
            "not" => return Self::scalar(f64::from(self.real_scalar()? == 0.)),
            "factorial" => {
                let n = self.real_scalar()?;
                if !(0. ..=170.).contains(&n) || n.fract() != 0. {
                    return Err("факториал требует целое число от 0 до 170".into());
                }
                return Self::scalar((1..=n as u32).map(f64::from).product());
            }
            _ => return Err(format!("неподдерживаемая функция {op}")),
        };
        Self::from_complex(number, ZERO)
    }
}

impl Value {
    pub fn format_precision(&self, digits: usize) -> String {
        self.format_result(NumberDisplay {
            mode: ResultFormat::General,
            digits,
            ..NumberDisplay::default()
        })
    }

    pub(crate) fn format_result(&self, display: NumberDisplay) -> String {
        let (scale, suffix) = display.unit_display.result_units(self, display);
        let mut real = display.zero_small_number(self.number / scale);
        let mut imaginary = display.zero_small_number(self.imaginary / scale);
        if real != 0. && imaginary != 0. {
            if let Some(cutoff) = display.complex_threshold.and_then(ResultThreshold::cutoff) {
                let real_abs = real.abs();
                let imaginary_abs = imaginary.abs();
                if real_abs / imaginary_abs < cutoff {
                    real = 0.;
                } else if imaginary_abs / real_abs < cutoff {
                    imaginary = 0.;
                }
            }
        }
        let number = |value| display.format_number(value);
        let imaginary_unit = display.imaginary_unit.unwrap_or('i');
        let mut out = if imaginary == 0. {
            number(real)
        } else if real == 0. {
            format!("{}{imaginary_unit}", number(imaginary))
        } else {
            let sign = if imaginary.is_sign_negative() {
                '-'
            } else {
                '+'
            };
            format!(
                "{} {sign} {}{imaginary_unit}",
                number(real),
                number(imaginary.abs())
            )
        };
        out.push_str(&suffix);
        out
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format_precision(12))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_modes_handle_rounding_and_small_exponents() {
        let out = |mode, number, digits| {
            NumberDisplay {
                mode,
                digits,
                ..NumberDisplay::default()
            }
            .number(number)
        };
        assert_eq!(out(ResultFormat::Engineering, 999_999.5, 2), "1.00e6");
        assert_eq!(out(ResultFormat::Engineering, 0.000012, 2), "12.00e-6");
        assert_eq!(
            out(ResultFormat::Engineering, f64::from_bits(1), 2),
            "4.94e-324"
        );
        assert_eq!(out(ResultFormat::Fixed, -0.0001, 2), "0.00");
        assert_eq!(out(ResultFormat::Scientific, 12., 3), "1.200e1");
        assert_eq!(out(ResultFormat::Fraction, -0.125, 3), "-1/8");
        assert_eq!(out(ResultFormat::Fraction, 1e-10, 3), "1e-10");
        let zeros = |mode, number, digits, keep| {
            NumberDisplay {
                mode,
                digits,
                trailing_zeros: Some(keep),
                ..NumberDisplay::default()
            }
            .number(number)
        };
        assert_eq!(zeros(ResultFormat::General, 12., 4, true), "12.00");
        assert_eq!(zeros(ResultFormat::General, 1e9, 3, true), "1.00e9");
        assert_eq!(zeros(ResultFormat::Fixed, 1200., 4, false), "1200");
        assert_eq!(zeros(ResultFormat::Scientific, 12., 3, false), "1.2e1");
        assert_eq!(
            zeros(ResultFormat::Engineering, 0.000012, 2, false),
            "12e-6"
        );
    }

    #[test]
    fn result_small_values_obey_strict_absolute_and_relative_boundaries() {
        let display = NumberDisplay {
            digits: 8,
            zero_threshold: Some(ResultThreshold::Exponent(3)),
            complex_threshold: Some(ResultThreshold::Exponent(2)),
            ..NumberDisplay::default()
        };
        let result = |re, im| {
            Value::from_complex(Complex64::new(re, im), ZERO)
                .unwrap()
                .format_result(display)
        };
        assert_eq!(result(-0.0009, 0.), "0");
        assert_eq!(result(0.001, 0.), "0.001");
        assert_eq!(result(0.0009, -0.001), "-0.001i");
        assert_eq!(result(1., -0.01), "1 - 0.01i");
        assert_eq!(result(1., -0.009), "1");
        assert_eq!(result(-0.009, -1.), "-1i");
        assert_eq!(result(0.001, -0.001), "0.001 - 0.001i");
        assert_eq!(display.number(0.0009), "0");
    }

    #[test]
    fn result_radix_formats_fractions_and_respects_output_mode() {
        let mut display = NumberDisplay {
            mode: ResultFormat::Fixed,
            digits: 2,
            radix: ResultRadix::Hexadecimal,
            ..NumberDisplay::default()
        };
        assert_eq!(display.number(10.), "0ah");
        assert_eq!(display.number(-31.), "-1fh");
        assert_eq!(display.number(0.), "0h");
        assert_eq!(display.number(10.5), "0a.8h");
        assert_eq!(
            display.number(9_007_199_254_740_994.),
            "9007199254740994.00"
        );
        display.mode = ResultFormat::Scientific;
        assert_eq!(display.number(31.), "3.10e1");
    }

    #[test]
    fn imported_result_thresholds_handle_extreme_exponents() {
        let mut display = NumberDisplay {
            digits: 8,
            zero_threshold: Some(ResultThreshold::Exponent(307)),
            complex_threshold: Some(ResultThreshold::Exponent(250)),
            ..NumberDisplay::default()
        };
        assert_eq!(display.number(9e-308), "0");
        assert_eq!(display.number(1.1e-307), "1.1e-307");
        let complex = Value::from_complex(Complex64::new(1., -1e-255), ZERO).unwrap();
        assert_eq!(complex.format_result(display), "1");
        display.complex_threshold = Some(ResultThreshold::Exponent(307));
        assert_eq!(complex.format_result(display), "1 - 1e-255i");
    }

    #[test]
    fn native_result_precision_counts_decimal_places_and_allows_zero() {
        let mut display = NumberDisplay {
            native_decimal_places: Some(3),
            trailing_zeros: Some(true),
            ..NumberDisplay::default()
        };
        assert_eq!(display.number(27.5), "27.500");
        assert_eq!(display.number(999.99), "999.990");
        assert_eq!(display.number(1000.), "1.000e3");
        assert_eq!(display.number(-0.001), "-1.000e-3");
        display.exponent_threshold = Some(0);
        display.trailing_zeros = Some(false);
        assert_eq!(display.number(2.5), "2.5e0");
        assert_eq!(display.number(0.), "0");
        display.mode = ResultFormat::Fixed;
        display.native_decimal_places = Some(0);
        assert_eq!(display.number(27.6), "28");
        assert_eq!(display.number(-0.3), "0");
    }

    #[test]
    fn result_exponent_threshold_applies_after_rounding() {
        let general = NumberDisplay {
            mode: ResultFormat::General,
            digits: 3,
            exponent_threshold: Some(3),
            ..NumberDisplay::default()
        };
        assert_eq!(general.number(0.), "0");
        assert_eq!(general.number(999.), "999");
        assert_eq!(general.number(999.9), "1e3");
        assert_eq!(general.number(0.01), "0.01");
        assert_eq!(general.number(0.001), "1e-3");
    }

    #[test]
    fn result_general_format_keeps_significant_digits_in_decimal_notation() {
        let general = NumberDisplay {
            digits: 3,
            exponent_threshold: Some(6),
            ..NumberDisplay::default()
        };
        assert_eq!(general.number(12345.), "12300");
        assert_eq!(general.number(-123456.), "-123000");
        assert_eq!(general.number(999.9), "1000");
        assert_eq!(general.number(999999.), "1e6");
        assert_eq!(general.number(12.345), "12.3");
    }
}
