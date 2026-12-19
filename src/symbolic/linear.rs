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
    let mut names = std::collections::HashSet::new();
    for equation in equations {
        equation.collect_vars(&mut names);
    }
    if names.iter().any(|name| !vars.contains(name)) {
        return parameter_system(equations, vars);
    }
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
    answer(vars, values.into_iter().map(Q::expr).collect(), vec![])
}

fn answer(vars: &[String], values: Vec<E>, domain: Vec<String>) -> Calc<SymResult> {
    let answers = vars
        .iter()
        .zip(&values)
        .map(|(x, q)| format!("{x} = {q}"))
        .collect::<Vec<_>>();
    Ok(SymResult {
        expr: None,
        column: Some(values),
        display: answers.join(", "),
        domain,
    })
}

// Cramer's rule keeps a single nonzero condition and avoids assuming a
// symbolic pivot is invertible. Restrict expansion to small square systems.
fn determinant(rows: &[Vec<E>]) -> Calc<E> {
    if rows.len() == 1 {
        return Ok(rows[0][0].clone());
    }
    let mut terms = Vec::new();
    for (col, entry) in rows[0].iter().enumerate() {
        if entry == &E::Num(0.) {
            continue;
        }
        let minor = rows[1..]
            .iter()
            .map(|row| {
                let mut r = row.clone();
                r.remove(col);
                r
            })
            .collect::<Vec<_>>();
        let term = E::mul(entry.clone(), determinant(&minor)?);
        terms.push(if col % 2 == 0 { term } else { E::neg(term) });
    }
    E::Add(terms).expand()
}

fn parameter_system(equations: &[E], vars: &[String]) -> Calc<SymResult> {
    if equations.len() != vars.len() || !(1..=3).contains(&vars.len()) {
        return Err(
            "solve: для системы с параметрами нужна квадратная матрица порядка до 3".into(),
        );
    }
    let mut rows = Vec::new();
    let mut rhs = Vec::new();
    let mut domain = Vec::new();
    for equation in equations {
        let mut guards = Vec::new();
        equation.gather_domain(&mut guards);
        if guards
            .iter()
            .any(|(guard, _)| vars.iter().any(|x| guard.contains_var(x)))
        {
            return Err("solve: проверьте ограничения на неизвестные в системе".into());
        }
        domain.extend(equation.collect_domain());
        let mut rest = equation.clone();
        let mut row = Vec::new();
        for x in vars {
            let mut c = super::polynomial::entries(&rest, x)?;
            let slope = match c.len() {
                1 => E::Num(0.),
                2 => c.pop().unwrap(),
                _ => return Err("solve: нелинейное уравнение в системе".into()),
            };
            if vars.iter().any(|v| slope.contains_var(v)) {
                return Err("solve: произведение неизвестных в линейной системе".into());
            }
            row.push(slope);
            rest = c.pop().unwrap();
        }
        rows.push(row);
        rhs.push(E::neg(rest).simplify()?);
    }
    let det = determinant(&rows)?;
    if det == E::Num(0.) {
        return Err("solve: нулевой определитель, единственного решения нет".into());
    }
    if det.has_any_var() {
        domain.push(format!("{det} ≠ 0"));
    }
    domain.sort();
    domain.dedup();
    let mut values = Vec::new();
    for col in 0..vars.len() {
        let mut replaced = rows.clone();
        for (row, b) in replaced.iter_mut().zip(&rhs) {
            row[col] = b.clone();
        }
        values.push(E::div(determinant(&replaced)?, det.clone()).simplify()?);
    }
    answer(vars, values, domain)
}
