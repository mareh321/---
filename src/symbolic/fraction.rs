//! Exact base-ten XML literals and rational arithmetic within i128.
//! Keep binary floating point for approximate inputs from numeric regions.
use super::{Calc, SymExpr};

pub(super) const OVERFLOW: &str = "переполнение точной символьной арифметики (128 бит)";
const SAFE: i128 = (1_i128 << 53) - 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fraction {
    pub(super) n: i128,
    pub(super) d: i128,
}

pub(super) fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

impl Fraction {
    pub(super) fn neg(self) -> Self {
        Self { n: -self.n, ..self }
    }
    pub(super) fn sub(self, b: Self) -> Calc<Self> {
        self.add(b.neg())
    }
    pub(super) fn div(self, b: Self) -> Calc<Self> {
        self.mul(Self::new(b.d, b.n)?)
    }

    pub(super) fn new(n: i128, d: i128) -> Calc<Self> {
        if d == 0 {
            return Err("деление на ноль".into());
        }
        if n == i128::MIN || d == i128::MIN {
            return Err(OVERFLOW.into());
        }
        let g = gcd(n, d) * d.signum();
        Ok(Self { n: n / g, d: d / g })
    }

    pub(super) fn add(self, b: Self) -> Calc<Self> {
        let g = gcd(self.d, b.d);
        let x = self.n.checked_mul(b.d / g).ok_or(OVERFLOW)?;
        let y = b.n.checked_mul(self.d / g).ok_or(OVERFLOW)?;
        Self::new(
            x.checked_add(y).ok_or(OVERFLOW)?,
            (self.d / g).checked_mul(b.d).ok_or(OVERFLOW)?,
        )
    }

    pub(super) fn mul(self, b: Self) -> Calc<Self> {
        let g = gcd(self.n, b.d);
        let h = gcd(b.n, self.d);
        Self::new(
            (self.n / g).checked_mul(b.n / h).ok_or(OVERFLOW)?,
            (self.d / h).checked_mul(b.d / g).ok_or(OVERFLOW)?,
        )
    }

    pub(super) fn pow(self, exponent: i32) -> Calc<SymExpr> {
        let power = exponent.unsigned_abs();
        let n = self.n.checked_pow(power).ok_or(OVERFLOW)?;
        let d = self.d.checked_pow(power).ok_or(OVERFLOW)?;
        let v = if exponent < 0 {
            Self::new(d, n)?
        } else {
            Self::new(n, d)?
        };
        Ok(v.expr())
    }

    pub(super) fn expr(self) -> SymExpr {
        if self.d == 1 && self.n.abs() <= SAFE {
            SymExpr::Num(self.n as f64)
        } else {
            SymExpr::Exact(self)
        }
    }
}

impl SymExpr {
    pub(super) fn literal(text: &str) -> Calc<Self> {
        // A decimal XML literal is a written rational, unlike a floating
        // point value already computed by a numerical worksheet region.
        let invalid = || format!("неверное число {text}");
        let (mantissa, exponent) = match text.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i32>().map_err(|_| invalid())?),
            None => (text, 0),
        };
        let unsigned = mantissa.strip_prefix(['+', '-']).unwrap_or(mantissa);
        let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        if whole.is_empty() && frac.is_empty()
            || !whole
                .bytes()
                .chain(frac.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return Err(invalid());
        }
        let digits = format!("{whole}{frac}");
        let trimmed = digits.trim_end_matches('0');
        if trimmed.is_empty() {
            return Ok(Self::Num(0.));
        }
        let mut n = trimmed.parse::<i128>().map_err(|_| OVERFLOW)?;
        if mantissa.starts_with('-') {
            n = -n;
        }
        let scale = i64::from(exponent) + (digits.len() - trimmed.len()) as i64 - frac.len() as i64;
        if scale > 38 || scale < -127 {
            return Err(OVERFLOW.into());
        }
        let mut d = 1i128;
        if scale >= 0 {
            n = n.checked_mul(10i128.pow(scale as u32)).ok_or(OVERFLOW)?;
        } else {
            // Reduce at each step, so 5e-39 can fail cleanly and 125e-40
            // can still fit even though 10^40 itself overflows.
            for _ in scale..0 {
                let g = gcd(n, 10);
                n /= g;
                d = d.checked_mul(10 / g).ok_or(OVERFLOW)?;
            }
        }
        Ok(Fraction::new(n, d)?.expr())
    }

    pub(super) fn exact(&self) -> Option<Fraction> {
        match self {
            Self::Num(n) if n.fract() == 0. && n.abs() <= SAFE as f64 => Some(Fraction {
                n: *n as i128,
                d: 1,
            }),
            Self::Exact(v) => Some(*v),
            _ => None,
        }
    }

    pub(super) fn number(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Exact(v) => Some(v.n as f64 / v.d as f64),
            _ => None,
        }
    }

    pub(super) fn combine(&self, b: &Self, product: bool) -> Calc<Self> {
        if let (Some(a), Some(b)) = (self.exact(), b.exact()) {
            let result = if product { a.mul(b)? } else { a.add(b)? };
            return Ok(result.expr());
        }
        let a = self.number().ok_or("ожидается числовой коэффициент")?;
        let b = b.number().ok_or("ожидается числовой коэффициент")?;
        Self::num(if product { a * b } else { a + b })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_decimal_literals_do_not_round_via_binary_floats() {
        for (text, expected) in [
            ("9007199254740993.125", "72057594037927945/8"),
            ("+1.25e-2", "1/80"),
            ("-0.1250E+3", "-125"),
            ("1.", "1"),
            (".1", "1/10"),
            ("0e-500", "0"),
            ("125e-40", "1/80000000000000000000000000000000000000"),
        ] {
            assert_eq!(
                SymExpr::literal(text).unwrap().to_string(),
                expected,
                "{text}"
            );
        }
        for invalid in [
            ".",
            "-",
            "e4",
            "3e",
            "1e-500",
            "--2",
            "1.2.3",
            "1e39",
            "5e-39",
            "NaN",
            "1e-2147483648",
        ] {
            assert!(SymExpr::literal(invalid).is_err(), "{invalid}");
        }
    }
}
