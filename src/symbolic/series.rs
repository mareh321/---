//! Exact Taylor coefficients in ascending powers of (x - center).
//! Entries are normalized by factorial, so products use ordinary convolution.
use super::{fraction::Fraction as Q, Calc, SymExpr as E, SymResult};

const ZERO: Q = Q { n: 0, d: 1 };
const ONE: Q = Q { n: 1, d: 1 };
const UNSUPPORTED: &str =
    "для ряда нужны аналитические функции с точными рациональными коэффициентами в заданной точке";
fn int(n: usize) -> Q {
    Q { n: n as i128, d: 1 }
}

fn product(a: &[Q], b: &[Q]) -> Calc<Vec<Q>> {
    let mut c = vec![ZERO; a.len()];
    for (i, &v) in a.iter().enumerate() {
        if v == ZERO {
            continue;
        }
        for (z, &w) in c[i..].iter_mut().zip(b) {
            *z = z.add(v.mul(w)?)?;
        }
    }
    Ok(c)
}

fn quotient(a: &[Q], b: &[Q]) -> Calc<Vec<Q>> {
    if b[0] == ZERO {
        return Err("нулевой знаменатель в центре ряда".into());
    }
    let mut out = vec![ZERO; a.len()];
    for k in 0..a.len() {
        let mut v = a[k];
        for j in 1..=k {
            v = v.sub(b[j].mul(out[k - j])?)?;
        }
        out[k] = v.div(b[0])?;
    }
    Ok(out)
}

fn expand(e: &E, x: &str, at: Q, len: usize, side: Side, budget: &mut usize) -> Calc<Vec<Q>> {
    *budget = budget
        .checked_sub(len * len)
        .ok_or("слишком сложное выражение для ряда")?;
    let mut out = vec![ZERO; len];
    if let Some(q) = e.exact() {
        out[0] = q;
        return Ok(out);
    }
    match e {
        E::Var(name) if name == x => {
            out[0] = at;
            if len > 1 {
                out[1] = ONE;
            }
        }
        E::Add(args) => {
            for v in args {
                for (a, b) in out.iter_mut().zip(expand(v, x, at, len, side, budget)?) {
                    *a = a.add(b)?;
                }
            }
        }
        E::Mul(args) => {
            out[0] = ONE;
            for v in args {
                out = product(&out, &expand(v, x, at, len, side, budget)?)?;
            }
        }
        E::Pow(base, exp) => {
            let power = exp
                .exact()
                .filter(|v| v.d == 1 && v.n.abs() <= 64)
                .ok_or(UNSUPPORTED)?
                .n;
            let mut factor = expand(base, x, at, len, side, budget)?;
            let mut n = power.abs();
            out[0] = ONE;
            while n > 0 {
                if n % 2 == 1 {
                    out = product(&out, &factor)?;
                }
                n /= 2;
                if n > 0 {
                    factor = product(&factor, &factor)?;
                }
            }
            if power < 0 {
                let mut unit = vec![ZERO; len];
                unit[0] = ONE;
                out = quotient(&unit, &out)?;
            }
        }
        E::Func(name, args) if args.len() == 1 => {
            let u = expand(&args[0], x, at, len, side, budget)?;
            match name.as_str() {
                "abs" if side != Side::Both => {
                    // A zero truncation stays zero on either side to this order.
                    let flip = u
                        .iter()
                        .position(|v| *v != ZERO)
                        .is_some_and(|i| (u[i].n < 0) ^ (side == Side::Left && i % 2 == 1));
                    return Ok(if flip {
                        u.into_iter().map(Q::neg).collect()
                    } else {
                        u
                    });
                }
                "exp" | "sin" | "cos" | "tan" | "sinh" | "cosh" if u[0] == ZERO => {
                    // Differentiate the composition once and compare coefficients.
                    let mut s = vec![ZERO; len];
                    let mut c = vec![ZERO; len];
                    c[0] = ONE;
                    for k in 1..len {
                        for j in 1..=k {
                            let w = int(j).mul(u[j])?;
                            s[k] = s[k].add(w.mul(c[k - j])?)?;
                            let term = w.mul(s[k - j])?;
                            c[k] = if name == "sinh" || name == "cosh" {
                                c[k].add(term)?
                            } else {
                                c[k].sub(term)?
                            };
                        }
                        s[k] = s[k].div(int(k))?;
                        c[k] = c[k].div(int(k))?;
                        if name == "exp" {
                            c[k] = s[k];
                        }
                    }
                    out = match name.as_str() {
                        "cos" | "cosh" | "exp" => c,
                        "tan" => quotient(&s, &c)?,
                        _ => s,
                    };
                }
                "ln" if u[0] == ONE => {
                    // (ln u)' = u'/u.
                    let mut du = vec![ZERO; len];
                    for j in 1..len {
                        du[j - 1] = int(j).mul(u[j])?;
                    }
                    let slope = quotient(&du, &u)?;
                    for j in 1..len {
                        out[j] = slope[j - 1].div(int(j))?;
                    }
                }
                "sqrt" if u[0].n > 0 => {
                    let (n, d) = (u[0].n.isqrt(), u[0].d.isqrt());
                    if n * n != u[0].n || d * d != u[0].d {
                        return Err(UNSUPPORTED.into());
                    }
                    out[0] = Q { n, d };
                    for k in 1..len {
                        let mut v = u[k];
                        for j in 1..k {
                            v = v.sub(out[j].mul(out[k - j])?)?;
                        }
                        out[k] = v.div(int(2).mul(out[0])?)?;
                    }
                }
                _ => return Err(UNSUPPORTED.into()),
            }
        }
        _ => return Err(UNSUPPORTED.into()),
    }
    Ok(out)
}

// Split only top-level negative integer powers, never cancel a zero before
// checking the first nonzero coefficient of the original denominator.
pub(super) fn split(e: &E) -> Calc<(E, E)> {
    let mut top = Vec::new();
    let mut bottom = Vec::new();
    fn visit(e: &E, top: &mut Vec<E>, bottom: &mut Vec<E>) {
        if let E::Mul(args) = e {
            for arg in args {
                visit(arg, top, bottom);
            }
            return;
        }
        if let E::Pow(base, power) = e {
            if let Some(n) = power.exact().filter(|n| n.d == 1 && n.n < 0) {
                bottom.push(E::pow((**base).clone(), n.neg().expr()));
                return;
            }
        }
        top.push(e.clone());
    }
    visit(e, &mut top, &mut bottom);
    Ok((E::Mul(top).simplify()?, E::Mul(bottom).simplify()?))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Side {
    Both,
    Left,
    Right,
}

struct Expansion {
    numerator: Vec<Q>,
    denominator: Vec<Q>,
    order: usize,
}

fn expansion(e: &E, x: &str, at: Q, len: usize, side: Side) -> Calc<Expansion> {
    let (a, b) = split(e)?;
    let mut budget = 250_000;
    let order = if b == E::Num(1.) || expand(&b, x, at, 1, side, &mut budget)?[0] != ZERO {
        0
    } else {
        let v = expand(&b, x, at, 13, side, &mut budget)?;
        v.iter()
            .position(|q| *q != ZERO)
            .ok_or("порядок нуля знаменателя выше 12 или знаменатель тождественно нулевой")?
    };
    let numerator = expand(&a, x, at, len + order, side, &mut budget)?;
    let denominator = expand(&b, x, at, len + order, side, &mut budget)?;
    Ok(Expansion {
        numerator,
        denominator,
        order,
    })
}

fn local(e: &E, x: &str, at: Q, len: usize) -> Calc<Vec<Q>> {
    let Expansion {
        numerator,
        denominator,
        order,
    } = expansion(e, x, at, len, Side::Both)?;
    if numerator[..order].iter().any(|q| *q != ZERO) {
        return Err("нет конечного предела: полюс в заданной точке".into());
    }
    quotient(&numerator[order..], &denominator[order..])
}

pub(super) fn limit(e: &E, x: &str, center: &E, side: Side) -> Calc<E> {
    let inf = E::var("∞");
    let negative = center == &E::neg(inf.clone()).simplify()?;
    if center == &inf || negative {
        if side != Side::Both {
            return Err("направление задано для бесконечной точки".into());
        }
        let (num, den) = split(e)?;
        let a = super::polynomial::coefficients(&num, x)?;
        let b = super::polynomial::coefficients(&den, x)?;
        let ratio = a.last().unwrap().div(*b.last().unwrap())?;
        if a.len() < b.len() {
            return Ok(E::Num(0.));
        }
        if a.len() == b.len() {
            return Ok(ratio.expr());
        }
        let odd = (a.len() - b.len()) % 2 == 1;
        return if (ratio.n < 0) ^ (negative && odd) {
            E::neg(inf).simplify()
        } else {
            Ok(inf)
        };
    }
    let at = center
        .exact()
        .ok_or("limit: нужна точная рациональная точка")?;
    if let Some(v) = elementary(e, x, center, 1)? {
        return Ok(v[0].clone());
    }
    if side == Side::Both {
        let left = finite_limit(e, x, at, Side::Left)?;
        let right = finite_limit(e, x, at, Side::Right)?;
        if left != right {
            return Err("пределы слева и справа различны (скачок или полюс)".into());
        }
        return Ok(left);
    }
    finite_limit(e, x, at, side)
}

fn finite_limit(e: &E, x: &str, at: Q, side: Side) -> Calc<E> {
    let inf = E::var("∞");
    let Expansion {
        numerator,
        denominator,
        order,
    } = expansion(e, x, at, 1, side)?;
    if let Some(i) = numerator[..order].iter().position(|q| *q != ZERO) {
        // The leading term is (a_i / b_order) * (x-at)^(i-order).
        let odd = (order - i) % 2 == 1;
        let negative = (numerator[i].n < 0) ^ (denominator[order].n < 0);
        return if negative ^ (odd && side == Side::Left) {
            E::neg(inf).simplify()
        } else {
            Ok(inf)
        };
    }
    Ok(numerator[order].div(denominator[order])?.expr())
}

// Elementary functions of an affine argument can retain symbolic constants
// such as sin(1) instead of using an approximate numerical coefficient.
fn elementary(e: &E, x: &str, at: &E, len: usize) -> Calc<Option<Vec<E>>> {
    let E::Func(name, args) = e else {
        return Ok(None);
    };
    if args.len() != 1 || !matches!(name.as_str(), "exp" | "sin" | "cos") {
        return Ok(None);
    }
    let Ok(c) = super::polynomial::coefficients(&args[0].simplify()?, x) else {
        return Ok(None);
    };
    if c.len() != 2 {
        return Ok(None);
    }
    let a = args[0].substitute(x, at).simplify()?;
    if a == E::Num(0.) {
        return Ok(None);
    }
    let mut values = Vec::new();
    let mut k = ONE;
    for i in 0..len {
        let cycle = match name.as_str() {
            "sin" => i % 4,
            "cos" => (i + 1) % 4,
            _ => 0,
        };
        let f = if name == "exp" {
            "exp"
        } else if cycle % 2 == 0 {
            "sin"
        } else {
            "cos"
        };
        let weight = if cycle >= 2 { k.neg() } else { k };
        values.push(E::mul(weight.expr(), E::Func(f.into(), vec![a.clone()])).simplify()?);
        if i + 1 < len {
            k = k.mul(c[1])?.div(int(i + 1))?;
        }
    }
    Ok(Some(values))
}

pub(super) fn taylor(
    e: &E,
    x: &str,
    center: &E,
    n: usize,
    domain: Vec<String>,
    native: bool,
) -> Calc<SymResult> {
    if !(1..=13).contains(&n) {
        return Err("series: порядок остатка должен быть от 1 до 13".into());
    }
    let at = center
        .exact()
        .ok_or("series: нужна точная рациональная точка")?;
    let coeff = match elementary(e, x, center, n)? {
        Some(values) => values,
        None => {
            let mut values = local(e, x, at, n)?;
            if native {
                // In Mathcad series counts consecutive powers from the first
                // nonzero term, including zero coefficients inside that span.
                // Grow only when needed so low orders do not overflow due
                // to unused high derivatives.
                while values.len() < 13 && values.iter().all(|v| *v == ZERO) {
                    values = local(e, x, at, (values.len() * 2).min(13))?;
                }
                if let Some(first) = values.iter().position(|v| *v != ZERO) {
                    let end = first + n;
                    if end > values.len() {
                        values = local(e, x, at, end)?;
                    }
                    values.truncate(end);
                } else if e.simplify()? == E::Num(0.) {
                    values.truncate(n);
                } else {
                    return Err("series: не найден ненулевой член до степени 12".into());
                }
            }
            values.into_iter().map(Q::expr).collect()
        }
    };
    let n = coeff.len();
    let h = E::sub(E::var(x), center.clone()).simplify()?;
    let mut terms = Vec::new();
    for (i, q) in coeff.into_iter().enumerate() {
        if q != E::Num(0.) {
            terms.push(E::mul(q, E::pow(h.clone(), int(i).expr())).simplify()?);
        }
    }
    let remainder = E::pow(h, int(n).expr()).simplify()?;
    let display = if terms.is_empty() {
        format!("O({remainder})")
    } else {
        format!("{} + O({remainder})", E::Add(terms))
    };
    // Do not feed a truncated series into a later formula as an exact polynomial.
    Ok(SymResult {
        display,
        expr: None,
        column: None,
        domain,
    })
}
