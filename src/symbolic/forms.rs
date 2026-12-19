use super::{fraction::Fraction as Q, Calc, SymExpr as E, SymResult};

const ZERO: Q = Q { n: 0, d: 1 };
const ONE: Q = Q { n: 1, d: 1 };

#[derive(Clone, Copy)]
struct Gaussian(Q, Q);
impl Gaussian {
    fn mul(self, b: Self) -> Calc<Self> {
        Ok(Self(
            self.0.mul(b.0)?.sub(self.1.mul(b.1)?)?,
            self.0.mul(b.1)?.add(self.1.mul(b.0)?)?,
        ))
    }
    fn norm(self) -> Calc<Q> {
        self.0.mul(self.0)?.add(self.1.mul(self.1)?)
    }
    fn parse(e: &E) -> Calc<Self> {
        if let Some(q) = e.exact() {
            return Ok(Self(q, ZERO));
        }
        match e {
            E::Func(name, parts) if name == "complex" && parts.len() == 2 => {
                let exact = |v: &E| {
                    v.simplify()?.exact().ok_or_else(|| {
                        String::from("нужны рациональные компоненты комплексного числа")
                    })
                };
                Ok(Self(exact(&parts[0])?, exact(&parts[1])?))
            }
            E::Add(args) => args.iter().try_fold(Self(ZERO, ZERO), |a, v| {
                let b = Self::parse(v)?;
                Ok(Self(a.0.add(b.0)?, a.1.add(b.1)?))
            }),
            E::Mul(args) => args
                .iter()
                .try_fold(Self(ONE, ZERO), |a, v| a.mul(Self::parse(v)?)),
            E::Pow(base, p) => {
                let mut v = Self::parse(base)?;
                let k = p
                    .simplify()?
                    .exact()
                    .filter(|n| n.d == 1 && n.n.abs() <= 64)
                    .ok_or("ожидается целая степень от −64 до 64")?
                    .n;
                if k < 0 {
                    let norm = v.norm()?;
                    v = Self(v.0.div(norm)?, v.1.neg().div(norm)?);
                }
                (0..k.abs()).try_fold(Self(ONE, ZERO), |a, _| a.mul(v))
            }
            E::Func(name, args) if name == "conjugate" && args.len() == 1 => {
                let z = Self::parse(&args[0])?;
                Ok(Self(z.0, z.1.neg()))
            }
            _ => Err(
                "для комплексной формы требуются рациональные действительная и мнимая части".into(),
            ),
        }
    }

    fn phase(self) -> Calc<String> {
        let Self(a, b) = self;
        if b == ZERO {
            return Ok(if a.n < 0 { "π" } else { "0" }.into());
        }
        let sign = if b.n < 0 { "−" } else { "" };
        if a == ZERO {
            return Ok(format!("{sign}π/2"));
        }
        let ratio = b.div(a)?;
        if ratio.n.abs() == ratio.d {
            return Ok(format!("{sign}{}π/4", if a.n < 0 { "3" } else { "" }));
        }
        let theta = format!("atan({})", ratio.expr());
        Ok(if a.n > 0 {
            theta
        } else {
            format!("{sign}π + {theta}")
        })
    }
}

fn rectangular(real: Q, imaginary: Q) -> String {
    if imaginary == ZERO {
        return real.expr().to_string();
    }
    let abs = Q {
        n: imaginary.n.abs(),
        d: imaginary.d,
    };
    let unit = if abs == ONE {
        "i".to_owned()
    } else {
        format!("{}·i", abs.expr())
    };
    if real == ZERO {
        return format!("{}{unit}", if imaginary.n < 0 { "−" } else { "" });
    }
    format!(
        "{} {} {unit}",
        real.expr(),
        if imaginary.n < 0 { "−" } else { "+" }
    )
}

pub(super) fn complex(e: &E, polar: bool) -> Calc<SymResult> {
    let z = Gaussian::parse(e)?;
    let display = if !polar {
        rectangular(z.0, z.1)
    } else {
        let norm = z.norm()?;
        if norm == ZERO {
            return Err("полярная форма: аргумент нуля не определён".into());
        }
        let radius = E::Func("sqrt".into(), vec![norm.expr()]).simplify()?;
        format!("{radius}·exp(i·({}))", z.phase()?)
    };
    Ok(SymResult {
        display,
        domain: vec![],
        expr: Some(E::Func("complex".into(), vec![z.0.expr(), z.1.expr()])),
        column: None,
    })
}

pub(super) fn rational_roots(equation: &E, source: &E, x: &str, c: &[Q]) -> Calc<SymResult> {
    let domain = source.collect_domain();
    if c.len() == 1 {
        return Ok(SymResult {
            display: format!("{x} ∈ {}", if c[0] == ZERO { "ℂ" } else { "∅" }),
            expr: None,
            column: None,
            domain,
        });
    }
    if c.len() == 3 {
        let four = Q { n: 4, d: 1 };
        let disc = c[1].mul(c[1])?.sub(four.mul(c[2])?.mul(c[0])?)?;
        if disc.n < 0 {
            if !domain.is_empty() {
                return Err("нужна проверка области комплексных корней".into());
            }
            let denominator = c[2].add(c[2])?;
            let a = c[1].neg().div(denominator)?;
            let radius_squared = disc.neg().div(denominator)?.div(denominator)?;
            let magnitude = E::Func("sqrt".into(), vec![radius_squared.expr()]).simplify()?;
            return root_result(
                x,
                vec![
                    E::Func(
                        "complex".into(),
                        vec![a.expr(), E::neg(magnitude.clone()).simplify()?],
                    ),
                    E::Func("complex".into(), vec![a.expr(), magnitude]),
                ],
                domain,
            );
        }
    }
    let candidates = if c.len() == 3 && c[1] == ZERO {
        let root = E::Func("sqrt".into(), vec![c[0].neg().div(c[2])?.expr()]).simplify()?;
        if root == E::Num(0.) {
            vec![root]
        } else {
            vec![E::neg(root.clone()).simplify()?, root]
        }
    } else {
        equation.solve(x)?
    };
    let mut roots = Vec::new();
    for r in candidates {
        if !domain.is_empty() {
            if r.exact().is_none() {
                return Err("не удалось проверить область корня".into());
            }
            match source.substitute(x, &r).simplify() {
                Ok(_) => {}
                Err(err) if err == "деление на ноль" => continue,
                Err(err) => return Err(err),
            }
        }
        roots.push(r);
    }
    root_result(x, roots, domain)
}

// Native symmetric pairs are serialized positive first. Do not reorder
// arbitrary unrelated roots or the unknowns of a system.
pub(super) fn native_order(roots: &mut [E]) -> Calc<()> {
    for i in 0..roots.len() {
        let (left, right) = roots.split_at_mut(i + 1);
        let a = &mut left[i];
        let (magnitude, complex) = match &*a {
            E::Func(f, v) if f == "complex" && v.len() == 2 => (&v[1], Some(&v[0])),
            v => (v, None),
        };
        let negative = magnitude.number().is_some_and(|v| v < 0.)
            || matches!(magnitude,E::Mul(args) if args.first().and_then(E::number).is_some_and(|v|v<0.));
        if !negative {
            continue;
        }
        let positive = E::neg(magnitude.clone()).simplify()?;
        let opposite = if let Some(real) = complex {
            E::Func("complex".into(), vec![real.clone(), positive])
        } else {
            positive
        };
        if let Some(b) = right.iter_mut().find(|r| **r == opposite) {
            std::mem::swap(a, b);
        }
    }
    Ok(())
}

fn root_text(root: &E) -> String {
    if let E::Func(name, parts) = root {
        if let ("complex", [re, im]) = (name.as_str(), parts.as_slice()) {
            if let (Some(a), Some(b)) = (re.exact(), im.exact()) {
                return rectangular(a, b);
            }
            if *re == E::Num(0.) {
                return format!("{im}·i");
            }
            if let E::Mul(factors) = im {
                if let [E::Num(-1.), magnitude] = factors.as_slice() {
                    return format!("{re} − ({magnitude})·i");
                }
            }
            return format!("{re} + ({im})·i");
        }
    }
    root.to_string()
}

pub(super) fn root_result(x: &str, roots: Vec<E>, domain: Vec<String>) -> Calc<SymResult> {
    let display = match roots.as_slice() {
        [] => format!("{x} ∈ ∅"),
        [v] => format!("{x} = {v}"),
        _ => format!(
            "{x} ∈ {{{}}}",
            roots.iter().map(root_text).collect::<Vec<_>>().join("; ")
        ),
    };
    Ok(SymResult {
        display,
        domain,
        expr: (roots.len() == 1).then(|| roots[0].clone()),
        column: (!roots.is_empty()).then_some(roots),
    })
}
