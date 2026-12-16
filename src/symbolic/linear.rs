//! Exact affine systems. The same elimination solves coefficient matching
//! for partial fractions. The last column is always the right hand side.
use super::{fraction::Fraction as Q, Calc, SymExpr as E, SymResult};

const ZERO: Q = Q { n: 0, d: 1 };
const ONE: Q = Q { n: 1, d: 1 };

pub(super) fn solve(mut rows: Vec<Vec<Q>>, n: usize) -> Calc<Vec<Q>> {
    if n == 0 || n > 32 || rows.len() > 32 || rows.iter().any(|r| r.len() != n + 1) {
        return Err("solve: неверный размер системы".into());
    }
    let mut rank = 0;
    for col in 0..n {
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
        rank += 1;
    }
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

pub(super) fn system(equations: &[E], vars: &[String]) -> Calc<SymResult> {
    let mut rows = Vec::new();
    for equation in equations {
        if !equation.collect_domain().is_empty() {
            return Err("solve: проверьте ограничения на неизвестные в системе".into());
        }
        let mut row = affine(&equation.simplify()?, vars)?;
        row[vars.len()] = row[vars.len()].neg();
        rows.push(row);
    }
    let values = solve(rows, vars.len())?;
    let answers = vars
        .iter()
        .zip(&values)
        .map(|(x, q)| format!("{x} = {}", q.expr()))
        .collect::<Vec<_>>();
    Ok(SymResult {
        expr: None,
        column: Some(values.into_iter().map(Q::expr).collect()),
        display: answers.join(", "),
        domain: vec![],
    })
}
