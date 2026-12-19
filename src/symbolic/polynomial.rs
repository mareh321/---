//! Dense coefficients in ascending order. Keep the same power limit as expand.
use super::{
    fraction::{gcd, Fraction as Q, OVERFLOW},
    Calc, SymExpr as E,
};
mod parameters;

const ZERO: Q = Q { n: 0, d: 1 };
const ONE: Q = Q { n: 1, d: 1 };
const DEGREE: &str = "полином должен иметь степень не выше 12";
const LIMIT: &str = "factor: превышен предел поиска рациональных корней";

fn trim(v: &mut Vec<Q>) {
    while v.len() > 1 && v.last() == Some(&ZERO) {
        v.pop();
    }
}
fn multiply(a: &[Q], b: &[Q]) -> Calc<Vec<Q>> {
    if a.len() + b.len() > 14 {
        return Err(DEGREE.into());
    }
    let mut c = vec![ZERO; a.len() + b.len() - 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            c[i + j] = c[i + j].add(x.mul(*y)?)?;
        }
    }
    trim(&mut c);
    Ok(c)
}
pub(super) fn coefficients(e: &E, x: &str) -> Calc<Vec<Q>> {
    if let Some(q) = e.exact() {
        return Ok(vec![q]);
    }
    match e {
        E::Var(name) if name == x => Ok(vec![ZERO, ONE]),
        E::Add(args) => {
            let mut out = vec![ZERO];
            for item in args {
                let v = coefficients(item, x)?;
                out.resize(out.len().max(v.len()), ZERO);
                for (a, b) in out.iter_mut().zip(v) {
                    *a = a.add(b)?;
                }
            }
            trim(&mut out);
            Ok(out)
        }
        E::Mul(args) => args
            .iter()
            .try_fold(vec![ONE], |a, b| multiply(&a, &coefficients(b, x)?)),
        E::Pow(base, exp) => {
            let n = exp
                .exact()
                .filter(|v| v.d == 1 && (0..=12).contains(&v.n))
                .ok_or(DEGREE)?;
            let b = coefficients(base, x)?;
            (0..n.n).try_fold(vec![ONE], |a, _| multiply(&a, &b))
        }
        _ => Err(
            "ожидается полином одной переменной с целыми или рациональными коэффициентами".into(),
        ),
    }
}
fn expression(c: &[Q], x: &str) -> Calc<E> {
    let mut terms = Vec::new();
    for (i, q) in c.iter().enumerate() {
        if *q == ZERO {
            continue;
        }
        terms.push(if i == 0 {
            q.expr()
        } else {
            E::mul(q.expr(), E::pow(E::var(x), E::Num(i as f64)))
        });
    }
    E::Add(terms).simplify()
}

fn primitive(c: &[Q]) -> Calc<(Q, Vec<i128>)> {
    let mut den = 1;
    for q in c {
        den = (den / gcd(den, q.d)).checked_mul(q.d).ok_or(OVERFLOW)?;
    }
    let mut a = c
        .iter()
        .map(|q| q.mul(Q { n: den, d: 1 }).map(|r| r.n))
        .collect::<Calc<Vec<_>>>()?;
    let content = a.iter().copied().fold(0, gcd) * a.last().unwrap().signum();
    for v in &mut a {
        *v /= content;
    }
    Ok((Q::new(content, den)?, a))
}

fn divisors(n: i128) -> Calc<Vec<i128>> {
    let mut list = Vec::new();
    let mut k = 1;
    while k <= n / k {
        if k > 100_000 {
            return Err(LIMIT.into());
        }
        if n % k == 0 {
            list.push(k);
            if k != n / k {
                list.push(n / k);
            }
        }
        k += 1;
    }
    list.sort_unstable();
    Ok(list)
}

// Exact synthetic division by q*x-p. Reject non-integral quotient terms.
fn divide(a: &[i128], p: i128, q: i128) -> Calc<Option<Vec<i128>>> {
    let mut b = vec![0i128; a.len() - 1];
    let mut carry = 0i128;
    for i in (1..a.len()).rev() {
        let value = a[i]
            .checked_add(carry)
            .filter(|v| *v != i128::MIN)
            .ok_or(OVERFLOW)?;
        if value % q != 0 {
            return Ok(None);
        }
        b[i - 1] = value / q;
        carry = b[i - 1].checked_mul(p).ok_or(OVERFLOW)?;
    }
    Ok((carry == -a[0]).then_some(b))
}

fn linear_factor(a: &[i128], budget: &mut usize) -> Calc<Option<(i128, i128, Vec<i128>)>> {
    if a[0] == 0 {
        return Ok(Some((0, 1, a[1..].to_vec())));
    }
    let numerators = divisors(a[0].abs())?;
    for q in divisors(*a.last().unwrap())? {
        for &n in &numerators {
            if gcd(n, q) != 1 {
                continue;
            }
            for p in [n, -n] {
                *budget = budget.checked_sub(1).ok_or(LIMIT)?;
                if let Some(b) = divide(a, p, q)? {
                    return Ok(Some((p, q, b)));
                }
            }
        }
    }
    Ok(None)
}

// Keep rational-only algorithms (roots, poles, series) on the dense Q path.
// A symbolic coefficient belongs only in collect/coeffs.
pub(super) fn entries(expr: &E, x: &str) -> Calc<Vec<E>> {
    parameters::coefficients(&expr.simplify()?, x)
}

pub(super) fn collect(expr: &E, x: &str) -> Calc<E> {
    let mut terms = Vec::new();
    for (degree, entry) in entries(expr, x)?.into_iter().enumerate() {
        if entry == E::Num(0.) {
            continue;
        }
        terms.push(if degree == 0 {
            entry
        } else {
            E::mul(entry, E::pow(E::var(x), E::Num(degree as f64)))
        });
    }
    E::Add(terms).simplify()
}

pub(super) fn factor(expr: &E) -> Calc<E> {
    let simplified = expr.simplify()?;
    let mut vars = std::collections::HashSet::new();
    simplified.collect_vars(&mut vars);
    if vars.len() > 1 {
        return parameters::factor(&simplified);
    }
    let Some(x) = vars.iter().next() else {
        return Ok(simplified);
    };
    let c = coefficients(&simplified, x)?;
    if c.len() == 1 {
        return expression(&c, x);
    }
    let (content, mut a) = primitive(&c)?;
    let mut factors = vec![content.expr()];
    let mut budget = 50_000;
    while a.len() > 2 {
        let Some((p, q, b)) = linear_factor(&a, &mut budget)? else {
            break;
        };
        factors.push(expression(&[Q { n: -p, d: 1 }, Q { n: q, d: 1 }], x)?);
        a = b;
    }
    let rest = a.into_iter().map(|n| Q { n, d: 1 }).collect::<Vec<_>>();
    factors.push(expression(&rest, x)?);
    E::Mul(factors).simplify()
}

// Subtract the leading multiple at each step. Degree strictly decreases.
fn long_division(num: &[Q], den: &[Q]) -> Calc<(Vec<Q>, Vec<Q>)> {
    if den.last().is_none_or(|v| *v == ZERO) {
        return Err("нулевой знаменатель".into());
    }
    let mut rem = num.to_vec();
    let mut whole = vec![ZERO; num.len().saturating_sub(den.len()) + 1];
    while rem.len() >= den.len() && rem.last() != Some(&ZERO) {
        let degree = rem.len() - den.len();
        let k = rem.last().unwrap().div(*den.last().unwrap())?;
        whole[degree] = k;
        for (dst, v) in rem[degree..].iter_mut().zip(den) {
            *dst = dst.sub(k.mul(*v)?)?;
        }
        trim(&mut rem);
    }
    Ok((whole, rem))
}

// Mathcad returns a column with repeated roots for numeric assignments.
// Count exact linear factors only after solve has rejected excluded points.
pub(super) fn with_multiplicities(e: &E, x: &str, roots: &[E]) -> Calc<Vec<E>> {
    let simplified = e.simplify()?;
    // For a power, each admissible root of its base is repeated, including
    // radical, complex and symbolic roots. The degree bound also limits output.
    if let E::Pow(base, exponent) = &simplified {
        if let Some(n) = exponent
            .exact()
            .filter(|n| n.d == 1 && (2..=12).contains(&n.n))
        {
            let inner = with_multiplicities(base, x, roots)?;
            if inner.len() * n.n as usize > 12 {
                return Err(DEGREE.into());
            }
            return Ok(inner
                .into_iter()
                .flat_map(|v| std::iter::repeat_n(v, n.n as usize))
                .collect());
        }
    }
    let Ok(mut coeffs) = coefficients(&simplified, x) else {
        return Ok(roots.to_vec());
    };
    let mut entries = Vec::new();
    for root in roots {
        let start = entries.len();
        if let Some(q) = root.exact() {
            while coeffs.len() > 1 {
                let (quotient, rem) = long_division(&coeffs, &[q.neg(), ONE])?;
                if rem.iter().any(|r| *r != ZERO) {
                    break;
                }
                entries.push(root.clone());
                coeffs = quotient;
            }
        }
        if entries.len() == start {
            entries.push(root.clone());
        }
    }
    Ok(entries)
}

// Build every distinct denominator power. For a residual quadratic use
// a free linear numerator. Higher irreducible degrees need another method.
fn bases(c: &[Q]) -> Calc<Vec<Vec<Q>>> {
    let (_, mut a) = primitive(c)?;
    let mut result = Vec::new();
    let mut budget = 50_000;
    while a.len() > 2 {
        let Some((p, q, b)) = linear_factor(&a, &mut budget)? else {
            break;
        };
        result.push(vec![Q { n: -p, d: 1 }, Q { n: q, d: 1 }]);
        a = b;
    }
    if a.len() > 3 {
        return Err("parfrac: остался множитель степени выше двух".into());
    }
    if a.len() > 1 {
        result.push(a.into_iter().map(|n| Q { n, d: 1 }).collect());
    }
    Ok(result)
}

pub(super) fn check_poles(e: &E, x: &str, a: Q, b: Q) -> Calc<()> {
    let c = coefficients(&e.simplify()?, x)?;
    if c == [ZERO] {
        return Err("нулевой знаменатель".into());
    }
    for base in bases(&c)? {
        if base.len() == 3 {
            let discriminant = base[1]
                .mul(base[1])?
                .sub(base[0].mul(base[2])?.mul(Q { n: 4, d: 1 })?)?;
            if discriminant.n >= 0 {
                return Err("не удалось исключить действительные полюса на интервале".into());
            }
        } else {
            let u = base[0].add(base[1].mul(a)?)?;
            let v = base[0].add(base[1].mul(b)?)?;
            if u.n.signum() * v.n.signum() <= 0 {
                return Err("интервал содержит полюс подынтегральной функции".into());
            }
        }
    }
    Ok(())
}

// Exact numerator and denominator for sums, products and integer powers.
// Source restrictions are kept separately: cancelling a denominator here
// must never restore a point excluded by the worksheet expression.
fn ratio(e: &E, x: &str) -> Calc<(Vec<Q>, Vec<Q>)> {
    match e {
        E::Add(args) => {
            let (mut n, mut d) = (vec![ZERO], vec![ONE]);
            for arg in args {
                let (p, q) = ratio(arg, x)?;
                let rhs = if d == q {
                    p
                } else {
                    n = multiply(&n, &q)?;
                    let right = multiply(&p, &d)?;
                    d = multiply(&d, &q)?;
                    right
                };
                n.resize(n.len().max(rhs.len()), ZERO);
                for (a, b) in n.iter_mut().zip(rhs) {
                    *a = a.add(b)?;
                }
                trim(&mut n);
            }
            Ok((n, d))
        }
        E::Mul(args) => {
            let (mut n, mut d) = (vec![ONE], vec![ONE]);
            for arg in args {
                let (p, q) = ratio(arg, x)?;
                n = multiply(&n, &p)?;
                d = multiply(&d, &q)?;
            }
            Ok((n, d))
        }
        E::Pow(base, exponent) => {
            let power = exponent
                .exact()
                .filter(|v| v.d == 1 && v.n.abs() <= 12)
                .ok_or(DEGREE)?
                .n;
            let (mut p, mut q) = ratio(base, x)?;
            if power < 0 {
                if p == [ZERO] {
                    return Err("деление на ноль".into());
                }
                std::mem::swap(&mut p, &mut q);
            }
            let (mut n, mut d) = (vec![ONE], vec![ONE]);
            for _ in 0..power.abs() {
                n = multiply(&n, &p)?;
                d = multiply(&d, &q)?;
            }
            Ok((n, d))
        }
        _ => Ok((coefficients(e, x)?, vec![ONE])),
    }
}

// Remove every multiplicity of a forbidden factor. Dividing by the gcd
// only once would leave a spurious root in (x-1)^3 / (x-1) = 0.
fn exclude(n: &mut Vec<Q>, forbidden: &[Q]) -> Calc<()> {
    if forbidden == [ZERO] {
        return Err("solve: тождественно нулевой знаменатель".into());
    }
    while n.len() > 1 && forbidden.len() > 1 {
        let (mut a, mut b) = (n.clone(), forbidden.to_vec());
        while b != [ZERO] {
            let (_, rem) = long_division(&a, &b)?;
            a = b;
            b = rem;
        }
        if a.len() == 1 {
            break;
        }
        let (reduced, rem) = long_division(n, &a)?;
        if rem != [ZERO] {
            return Err("solve: нет точного деления на общий множитель".into());
        }
        *n = reduced;
    }
    Ok(())
}

pub(super) fn admissible_numerator(e: &E, guards: &[&E], x: &str) -> Calc<E> {
    let (mut n, d) = ratio(e, x)?;
    exclude(&mut n, &d)?;
    for arg in guards {
        let (p, q) = ratio(&arg.simplify()?, x)?;
        exclude(&mut n, &p)?;
        exclude(&mut n, &q)?;
    }
    expression(&n, x)
}

pub(super) fn partial(e: &E, x: &str) -> Calc<E> {
    let (num, den) = ratio(&e.simplify()?, x)?;
    let (whole, rest) = long_division(&num, &den)?;
    let mut terms = vec![expression(&whole, x)?];
    if rest == [ZERO] {
        return Ok(terms.remove(0));
    }
    let degree = den.len() - 1;
    let mut matrix = vec![vec![ZERO; degree + 1]; degree];
    for (row, &value) in matrix.iter_mut().zip(&rest) {
        row[degree] = value;
    }
    let mut basis = Vec::new();
    let mut seen: Vec<Vec<Q>> = Vec::new();
    for base in bases(&den)? {
        let power = 1 + seen.iter().filter(|v| **v == base).count();
        let mut divisor = vec![ONE];
        for _ in 0..power {
            divisor = multiply(&divisor, &base)?;
        }
        let (column, remainder) = long_division(&den, &divisor)?;
        if remainder != [ZERO] {
            return Err("parfrac: нет точного деления".into());
        }
        let denom = E::pow(expression(&base, x)?, E::Num(power as f64));
        for shift in 0..base.len() - 1 {
            for (row, value) in matrix.iter_mut().skip(shift).zip(&column) {
                row[basis.len()] = *value;
            }
            basis.push(E::div(
                E::pow(E::var(x), E::Num(shift as f64)),
                denom.clone(),
            ));
        }
        seen.push(base);
    }
    let values = super::linear::solve(matrix, degree)?;
    for (q, term) in values.into_iter().zip(basis) {
        if q != ZERO {
            terms.push(E::mul(q.expr(), term));
        }
    }
    E::Add(terms).simplify()
}
