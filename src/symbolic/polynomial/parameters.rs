//! Exact polynomial arithmetic for parameters and multivariate factorization.
//! In coefficient mode slot zero is the chosen indeterminate. Expressions
//! independent of it, such as sin(a) or 1/a, may also serve as parameters.
use super::{Calc, DEGREE, E, ONE, Q, ZERO};
use std::collections::BTreeMap;

const SLOTS: usize = 16;
const MAX_TERMS: usize = 256;
const TOO_LARGE: &str = "слишком большой полином с параметрами";
type Powers = [u8; SLOTS];
type Terms = BTreeMap<Powers, Q>;
const UNIT: Powers = [0; SLOTS];

fn accumulate(out: &mut Terms, powers: Powers, q: Q) -> Calc<()> {
    let next = out.get(&powers).copied().unwrap_or(ZERO).add(q)?;
    if next == ZERO {
        out.remove(&powers);
    } else {
        out.insert(powers, next);
        if out.len() > MAX_TERMS {
            return Err(TOO_LARGE.into());
        }
    }
    Ok(())
}

struct Ring<'a> {
    variable: Option<&'a str>,
    atoms: Vec<E>,
    budget: usize,
}

impl<'a> Ring<'a> {
    fn new(variable: Option<&'a str>) -> Self {
        Self {
            variable,
            atoms: variable.into_iter().map(E::var).collect(),
            budget: 50_000,
        }
    }

    fn multiply(&mut self, a: &Terms, b: &Terms) -> Calc<Terms> {
        self.budget = self
            .budget
            .checked_sub(a.len() * b.len())
            .ok_or(TOO_LARGE)?;
        let mut out = Terms::new();
        for (u, p) in a {
            for (v, q) in b {
                let powers: Powers = std::array::from_fn(|i| u[i] + v[i]);
                if powers.iter().any(|&n| n > 12) {
                    return Err(DEGREE.into());
                }
                accumulate(&mut out, powers, p.mul(*q)?)?;
            }
        }
        Ok(out)
    }

    fn parse(&mut self, expr: &E) -> Calc<Terms> {
        if let Some(q) = expr.exact() {
            return Ok(if q == ZERO {
                Terms::new()
            } else {
                Terms::from([(UNIT, q)])
            });
        }
        match expr {
            E::Add(args) => {
                let mut out = Terms::new();
                for arg in args {
                    for (powers, q) in self.parse(arg)? {
                        accumulate(&mut out, powers, q)?;
                    }
                }
                return Ok(out);
            }
            E::Mul(args) => {
                let mut product = Terms::from([(UNIT, ONE)]);
                for arg in args {
                    let part = self.parse(arg)?;
                    product = self.multiply(&product, &part)?;
                }
                return Ok(product);
            }
            E::Pow(base, exponent) => {
                if let Some(n) = exponent
                    .exact()
                    .filter(|v| v.d == 1 && (0..=12).contains(&v.n))
                {
                    let part = self.parse(base)?;
                    let mut product = Terms::from([(UNIT, ONE)]);
                    for _ in 0..n.n {
                        product = self.multiply(&product, &part)?;
                    }
                    return Ok(product);
                }
            }
            _ => {}
        }
        if !matches!(expr, E::Var(_)) && !self.variable.is_some_and(|x| !expr.contains_var(x)) {
            return Err("нужен полином без функций и знаменателей от переменной разложения".into());
        }
        let index = match self.atoms.iter().position(|atom| atom == expr) {
            Some(i) => i,
            None if self.atoms.len() < SLOTS => {
                self.atoms.push(expr.clone());
                self.atoms.len() - 1
            }
            None => return Err(TOO_LARGE.into()),
        };
        let mut powers = UNIT;
        powers[index] = 1;
        Ok(Terms::from([(powers, ONE)]))
    }

    fn term(&self, powers: &Powers, scale: Q) -> Calc<E> {
        let mut factors = vec![scale.expr()];
        for (atom, &n) in self.atoms.iter().zip(powers) {
            match n {
                0 => {}
                1 => factors.push(atom.clone()),
                _ => factors.push(E::pow(atom.clone(), E::Num(n as f64))),
            }
        }
        E::Mul(factors).simplify()
    }

    fn expression(&self, terms: &Terms) -> Calc<E> {
        E::Add(
            terms
                .iter()
                .map(|(p, &q)| self.term(p, q))
                .collect::<Calc<_>>()?,
        )
        .simplify()
    }
}

pub(super) fn coefficients(expr: &E, x: &str) -> Calc<Vec<E>> {
    let mut ring = Ring::new(Some(x));
    let terms = ring.parse(expr)?;
    let degree = terms.keys().next_back().map_or(0, |p| p[0] as usize);
    let mut columns = vec![Terms::new(); degree + 1];
    for (mut powers, q) in terms {
        let exponent = std::mem::take(&mut powers[0]);
        columns[exponent as usize].insert(powers, q);
    }
    columns.iter().map(|terms| ring.expression(terms)).collect()
}

// For a possible binomial q*U - p*V, collect the terms on the line
// through the leading monomial with step V/U. A factor must divide
// this univariate slice, but a root of the slice is only a candidate.
fn slice(terms: &Terms, mut powers: Powers, u: Powers, v: Powers) -> Vec<Q> {
    let mut line = Vec::new();
    loop {
        line.push(terms.get(&powers).copied().unwrap_or(ZERO));
        if (0..SLOTS).any(|i| powers[i] < u[i] || powers[i] - u[i] + v[i] > 12) {
            break;
        }
        powers = std::array::from_fn(|i| powers[i] - u[i] + v[i]);
    }
    super::trim(&mut line);
    line.reverse();
    line
}

// Lexicographic order gives U > V. Each subtraction strictly lowers
// the leading power vector. Never accept a nonzero remainder.
fn divide_binomial(
    terms: &Terms,
    u: Powers,
    v: Powers,
    root: Q,
    budget: &mut usize,
) -> Calc<Option<Terms>> {
    let mut rem = terms.clone();
    let mut quotient = Terms::new();
    while let Some((powers, scale)) = rem.pop_last() {
        *budget = budget.checked_sub(1).ok_or(TOO_LARGE)?;
        if (0..SLOTS).any(|i| powers[i] < u[i] || powers[i] - u[i] + v[i] > 12) {
            return Ok(None);
        }
        let base: Powers = std::array::from_fn(|i| powers[i] - u[i]);
        let next: Powers = std::array::from_fn(|i| base[i] + v[i]);
        let coefficient = scale.div(Q { n: root.d, d: 1 })?;
        accumulate(&mut quotient, base, coefficient)?;
        accumulate(&mut rem, next, scale.mul(root)?)?;
    }
    Ok(Some(quotient))
}

fn extract(terms: &Terms, budget: &mut usize) -> Calc<Option<(Terms, Terms)>> {
    let Some(&lead) = terms.keys().next_back() else {
        return Ok(None);
    };
    let mut tried = std::collections::BTreeSet::new();
    for other in terms.keys().rev().skip(1) {
        let step = (0..SLOTS)
            .map(|i| lead[i].abs_diff(other[i]) as i128)
            .fold(0, super::gcd) as u8;
        for k in (1..=step).rev().filter(|k| step % k == 0) {
            let u: Powers = std::array::from_fn(|i| lead[i].saturating_sub(other[i]) / k);
            let v: Powers = std::array::from_fn(|i| other[i].saturating_sub(lead[i]) / k);
            if !tried.insert((u, v)) {
                continue;
            }
            let line = slice(terms, lead, u, v);
            let (_, mut a) = super::primitive(&line)?;
            while a.len() > 1 {
                let root = if a.len() == 2 {
                    let r = Q::new(-a[0], a[1])?;
                    a.clear();
                    r
                } else {
                    let Some((p, q, rest)) = super::linear_factor(&a, budget)? else {
                        break;
                    };
                    a = rest;
                    Q::new(p, q)?
                };
                if let Some(rest) = divide_binomial(terms, u, v, root, budget)? {
                    if rest.len() == 1 && rest.contains_key(&UNIT) {
                        continue;
                    }
                    let factor =
                        Terms::from([(u, Q { n: root.d, d: 1 }), (v, Q { n: -root.n, d: 1 })]);
                    return Ok(Some((factor, rest)));
                }
            }
        }
    }
    Ok(None)
}

pub(super) fn factor(expr: &E) -> Calc<E> {
    let mut ring = Ring::new(None);
    let mut terms = ring.parse(expr)?;
    if terms.len() < 2 {
        return ring.expression(&terms);
    }
    // Remove rational content and the common monomial before trying binomials.
    let common = terms
        .keys()
        .copied()
        .reduce(|a, b| std::array::from_fn(|i| a[i].min(b[i])))
        .unwrap();
    let (content, integers) = super::primitive(&terms.values().copied().collect::<Vec<_>>())?;
    terms = terms
        .into_keys()
        .zip(integers)
        .map(|(p, n)| (std::array::from_fn(|i| p[i] - common[i]), Q { n, d: 1 }))
        .collect();
    let mut factors = vec![ring.term(&common, content)?];
    let mut budget = 50_000;
    while let Some((part, rest)) = extract(&terms, &mut budget)? {
        factors.push(ring.expression(&part)?);
        terms = rest;
    }
    if factors.len() == 1 && common == UNIT && content == ONE {
        // Do not expand an already factored input if no split was found.
        return Ok(expr.clone());
    }
    factors.push(ring.expression(&terms)?);
    E::Mul(factors).simplify()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbolic::{elements, from_ml_node, named, ML};

    #[test]
    fn factors_and_coefficients_reconstruct_the_polynomial() {
        let doc =
            roxmltree::Document::parse(include_str!("../../../fixtures/symbolic-multifactor.xmcd"))
                .unwrap();
        for (i, node) in doc
            .descendants()
            .filter(|n| named(*n, ML, "symEval"))
            .enumerate()
        {
            let input = from_ml_node(elements(node).next().unwrap(), 0).unwrap();
            let factored = super::super::factor(&input).unwrap();
            assert_eq!(
                input.expand().unwrap(),
                factored.expand().unwrap(),
                "factor #{}",
                i + 1
            );
            if i != 11 {
                assert!(
                    matches!(factored, E::Mul(_) | E::Pow(..)),
                    "#{}: {factored}",
                    i + 1
                );
            }
            for var in ["a", "x", "y"] {
                let collected = super::super::collect(&input, var).unwrap();
                assert_eq!(
                    input.expand().unwrap(),
                    collected.expand().unwrap(),
                    "collect {var} #{}",
                    i + 1
                );
            }
        }
    }

    #[test]
    fn reject_variable_denominators_functions_and_unbounded_expansion() {
        let x = E::var("x");
        let a = E::var("a");
        for bad in [
            E::div(a.clone(), x.clone()),
            E::Func("sin".into(), vec![x.clone()]),
            E::pow(x.clone(), E::Num(13.)),
            E::pow(a, x),
        ] {
            assert!(coefficients(&bad, "x").is_err());
        }
        let wide = E::Add((0..8).map(|i| E::var(&format!("v{i}"))).collect());
        assert!(coefficients(&E::pow(wide, E::Num(6.)), "x").is_err());
    }
}
