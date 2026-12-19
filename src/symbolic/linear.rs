//! Exact affine systems. The same elimination solves coefficient matching
//! for partial fractions. The last column is always the right hand side.
use super::{fraction::Fraction as Q, Calc, SymExpr as E, SymResult};

mod rank;

const ZERO: Q = Q { n: 0, d: 1 };
const ONE: Q = Q { n: 1, d: 1 };

fn reduce(rows: &mut [Vec<Q>], n: usize) -> Calc<Vec<usize>> {
    if n == 0 || n > 32 || rows.len() > 32 || rows.iter().any(|r| r.len() != n + 1) {
        return Err("solve: неверный размер системы".into());
    }
    let mut pivots = Vec::new();
    for col in 0..n {
        let rank = pivots.len();
        let Some(pivot) = (rank..rows.len()).find(|&r| rows[r][col] != ZERO) else {
            continue;
        };
        rows.swap(rank, pivot);
        let divisor = rows[rank][col];
        for v in &mut rows[rank][col..] {
            *v = v.div(divisor)?;
        }
        let normalized = rows[rank].clone();
        for (i, row) in rows.iter_mut().enumerate() {
            let k = row[col];
            if i == rank || k == ZERO {
                continue;
            }
            for (dst, src) in row[col..].iter_mut().zip(&normalized[col..]) {
                *dst = dst.sub(k.mul(*src)?)?;
            }
        }
        pivots.push(col);
    }
    Ok(pivots)
}

// Coefficient matching (e.g. parfrac) still requires one numeric solution.
pub(super) fn solve(mut rows: Vec<Vec<Q>>, n: usize) -> Calc<Vec<Q>> {
    let rank = reduce(&mut rows, n)?.len();
    if rows[rank..].iter().any(|r| r[n] != ZERO) {
        return Err("solve: система несовместна".into());
    }
    if rank < n {
        return Err("solve: система имеет бесконечно много решений".into());
    }
    Ok(rows[..n].iter().map(|r| r[n]).collect())
}

fn affine(e: &E, vars: &[String]) -> Calc<Vec<Q>> {
    let n = vars.len();
    let mut row = vec![ZERO; n + 1];
    if let Some(q) = e.exact() {
        row[n] = q;
        return Ok(row);
    }
    match e {
        E::Var(x) => {
            let i = vars
                .iter()
                .position(|v| v == x)
                .ok_or_else(|| format!("solve: неизвестный параметр {x}"))?;
            row[i] = ONE;
        }
        E::Add(args) => {
            for arg in args {
                for (a, b) in row.iter_mut().zip(affine(arg, vars)?) {
                    *a = a.add(b)?;
                }
            }
        }
        E::Mul(args) => {
            let mut k = ONE;
            let mut has_vars = false;
            for a in args {
                if let Some(q) = a.exact() {
                    k = k.mul(q)?;
                } else if !has_vars {
                    row = affine(a, vars)?;
                    has_vars = true;
                } else {
                    return Err("solve: произведение неизвестных в линейной системе".into());
                }
            }
            if !has_vars {
                row[n] = ONE;
            }
            for a in &mut row {
                *a = a.mul(k)?;
            }
        }
        _ => return Err("solve: нужны линейные уравнения с рациональными коэффициентами".into()),
    }
    Ok(row)
}

pub(super) fn system(equations: &[E], vars: &[String], source: &E) -> Calc<SymResult> {
    // Restrictions predate simplify/expand. In particular x*a/a keeps a ≠ 0.
    let mut guards = Vec::new();
    source.gather_domain(&mut guards);
    if guards
        .iter()
        .any(|(guard, _)| vars.iter().any(|x| guard.contains_var(x)))
    {
        return Err("solve: проверьте ограничения на неизвестные в системе".into());
    }
    let mut names = std::collections::HashSet::new();
    for equation in equations {
        equation.collect_vars(&mut names);
    }
    if !guards.is_empty() || names.iter().any(|name| !vars.contains(name)) {
        let mut required = Vec::new();
        for (guard, sign) in guards {
            if sign == super::Sign::NONZERO || sign == super::Sign::POSITIVE {
                required.push(guard.clone());
            }
        }
        let rows = parameter_rows(equations, vars)?;
        return rank::parameters(rows, vars, source.collect_domain(), required);
    }
    let mut rows = Vec::new();
    for equation in equations {
        let mut row = affine(&equation.simplify()?, vars)?;
        row[vars.len()] = row[vars.len()].neg();
        rows.push(row);
    }
    let pivots = reduce(&mut rows, vars.len())?;
    rank::numeric(rows, vars, &pivots)
}

// Accumulate an affine row directly. Treat all solve variables as a
// single block, so a 32-variable linear form never consumes 32 parameter
// slots in the multivariate polynomial factorizer.
fn add_term(expr: &E, scale: &E, vars: &[String], parts: &mut [Vec<E>]) -> Calc<()> {
    let depends = |v: &E| vars.iter().any(|name| v.contains_var(name));
    match expr {
        E::Add(args) => {
            for arg in args {
                add_term(arg, scale, vars, parts)?;
            }
        }
        E::Var(name) if vars.contains(name) => {
            let slot = vars.iter().position(|v| v == name).unwrap();
            parts[slot].push(scale.clone());
        }
        E::Mul(args) => {
            let mut coefficient = vec![scale.clone()];
            let mut unknown = None;
            for arg in args {
                if depends(arg) {
                    if unknown.replace(arg).is_some() {
                        return Err("solve: произведение неизвестных в линейной системе".into());
                    }
                } else {
                    coefficient.push(arg.clone());
                }
            }
            let coefficient = E::Mul(coefficient).simplify()?;
            if let Some(arg) = unknown {
                add_term(arg, &coefficient, vars, parts)?;
            } else {
                parts[vars.len()].push(coefficient);
            }
        }
        _ if !depends(expr) => parts[vars.len()].push(E::mul(scale.clone(), expr.clone())),
        _ => return Err("solve: нелинейное уравнение в системе".into()),
    }
    Ok(())
}

fn parameter_rows(equations: &[E], vars: &[String]) -> Calc<Vec<Vec<E>>> {
    let n = vars.len();
    let mut rows = Vec::with_capacity(equations.len());
    for eq in equations {
        let mut parts = vec![Vec::new(); n + 1];
        add_term(&eq.simplify()?, &E::Num(1.), vars, &mut parts)?;
        let mut row = parts
            .into_iter()
            .map(|terms| E::Add(terms).expand())
            .collect::<Calc<Vec<_>>>()?;
        row[n] = E::neg(row[n].clone()).expand()?;
        rows.push(row);
    }
    Ok(rows)
}
