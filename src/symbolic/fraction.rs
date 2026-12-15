//! Exact coefficients for integer XML literals and their rational combinations.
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
        let digits = text.trim_start_matches(['+', '-']);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(Fraction::new(text.parse().map_err(|_| OVERFLOW)?, 1)?.expr());
        }
        Self::num(text.parse().map_err(|_| format!("неверное число {text}"))?)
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
