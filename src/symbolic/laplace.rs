//! Unilateral Laplace transforms, for t >= 0. Coefficients and rates are exact.
use super::{fraction::Fraction as Q, polynomial, series, Calc, SymExpr as E, SymResult};

const ZERO: Q = Q { n: 0, d: 1 };
const UNSUPPORTED: &str = "нет правила преобразования Лапласа для этого выражения";
fn int(n: usize) -> Q {
    Q { n: n as i128, d: 1 }
}
fn factorial(n: usize) -> Q {
    Q {
        n: (1..=n as i128).product(),
        d: 1,
    }
}
fn function(name: &str, k: Q, t: &str) -> Calc<E> {
    E::Func(name.into(), vec![E::mul(k.expr(), E::var(t)).simplify()?]).simplify()
}

fn forward_term(e: &E, t: &str, s: &str) -> Calc<(E, Q)> {
    let factors = match e {
        E::Mul(v) => v.as_slice(),
        v => std::slice::from_ref(v),
    };
    let mut poly = Vec::new();
    let mut rate = ZERO;
    let mut wave = None;
    for term in factors {
        if let E::Func(name, args) = term {
            let [u] = args.as_slice() else {
                return Err(UNSUPPORTED.into());
            };
            let c = polynomial::coefficients(u, t)?;
            let [ZERO, k] = c.as_slice() else {
                return Err(UNSUPPORTED.into());
            };
            match name.as_str() {
                "exp" => rate = rate.add(*k)?,
                "sin" | "cos" if wave.is_none() => wave = Some((name, *k)),
                _ => return Err(UNSUPPORTED.into()),
            }
        } else {
            poly.push(term.clone());
        }
    }
    let h = E::sub(E::var(s), rate.expr()).simplify()?;
    let coefficients = polynomial::coefficients(&E::Mul(poly), t)?;
    if let Some((name, k)) = wave {
        if coefficients.len() != 1 {
            return Err(UNSUPPORTED.into());
        }
        let num = if name == "sin" { k.expr() } else { h.clone() };
        let den = E::add(E::pow(h, E::Num(2.)), k.mul(k)?.expr());
        return Ok((E::div(E::mul(coefficients[0].expr(), num), den), rate));
    }
    let mut terms = Vec::new();
    for (n, q) in coefficients.into_iter().enumerate() {
        if q != ZERO {
            terms.push(E::div(
                q.mul(factorial(n))?.expr(),
                E::pow(h.clone(), int(n + 1).expr()),
            ));
        }
    }
    Ok((E::Add(terms), rate))
}

fn inverse_term(e: &E, s: &str, t: &str) -> Calc<E> {
    let (a, b) = series::split(e)?;
    let num = polynomial::coefficients(&a, s)?;
    let den = polynomial::coefficients(&b, s)?;
    let degree = den.len() - 1;
    if num.len() >= den.len() {
        return Err("invlaplace: нужна правильная рациональная дробь".into());
    }
    let leading = den[degree];
    let rate = den[degree - 1].neg().div(leading)?.div(int(degree))?;
    let exponential = function("exp", rate, t)?;
    let scale = num[0].div(leading)?;
    // Complete the square for sine/cosine, including a real exponential shift.
    if degree == 2 {
        let w2 = den[0].div(leading)?.sub(rate.mul(rate)?)?;
        if w2.n > 0 {
            let w = E::Func("sqrt".into(), vec![w2.expr()])
                .simplify()?
                .exact()
                .ok_or(UNSUPPORTED)?;
            let cosine = num.get(1).copied().unwrap_or(ZERO).div(leading)?;
            let sine = scale.add(cosine.mul(rate)?)?.div(w)?;
            let harmonic = E::add(
                E::mul(cosine.expr(), function("cos", w, t)?),
                E::mul(sine.expr(), function("sin", w, t)?),
            );
            return Ok(E::mul(exponential, harmonic));
        }
    }
    // Only repeated linear poles have this inverse. Verify every coefficient.
    let candidate = E::pow(E::sub(E::var(s), rate.expr()), int(degree).expr()).simplify()?;
    let check = polynomial::coefficients(&candidate, s)?;
    if num.len() != 1
        || check
            != den
                .iter()
                .map(|q| q.div(leading))
                .collect::<Calc<Vec<_>>>()?
    {
        return Err(UNSUPPORTED.into());
    }
    Ok(E::Mul(vec![
        scale.div(factorial(degree - 1))?.expr(),
        E::pow(E::var(t), int(degree - 1).expr()),
        exponential,
    ]))
}

pub(super) fn transform(e: &E, input: &str, output: &str, inverse: bool) -> Calc<SymResult> {
    if input == output || e.contains_var(output) {
        return Err("нужны разные имена исходной и новой переменных".into());
    }
    let simplified = e.simplify()?;
    let terms = match &simplified {
        E::Add(v) => v.as_slice(),
        v => std::slice::from_ref(v),
    };
    let mut domain = Vec::new();
    let mut results = Vec::new();
    for term in terms {
        if inverse {
            if term == &E::Num(0.) {
                continue;
            }
            if let Ok(result) = inverse_term(term, input, output) {
                results.push(result);
            } else {
                let fractions = polynomial::partial(term, input)?;
                let parts = match &fractions {
                    E::Add(v) => v.as_slice(),
                    v => std::slice::from_ref(v),
                };
                for part in parts {
                    results.push(inverse_term(part, input, output)?);
                }
            }
        } else {
            let (result, rate) = forward_term(term, input, output)?;
            results.push(result);
            domain.push(format!("Re({output}) > {}", rate.expr()));
        }
    }
    if inverse {
        domain.push(format!("{output} ≥ 0"));
    }
    domain.sort();
    domain.dedup();
    let value = E::Add(results).simplify()?;
    Ok(SymResult {
        display: value.to_string(),
        expr: Some(value),
        column: None,
        domain,
    })
}
