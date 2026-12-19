//! Rank and consistency of an augmented matrix. Only unconditional, unique
//! solutions may be used as numeric columns by downstream worksheet regions.
use super::{Calc, SymResult, E};

type Matrix = Vec<Vec<E>>;
const ZERO: E = E::Num(0.);
const LIMIT: &str = "solve: слишком много символьных ветвей, задайте часть параметров";

#[derive(Clone, Default)]
struct Conditions {
    required: Vec<E>,
    zero: Vec<E>,
    nonzero: Vec<E>,
}

impl Conditions {
    // p^k and p have the same zero set for positive integer k.
    fn key(e: &E) -> Calc<E> {
        match e {
            E::Mul(factors) if factors.first().is_some_and(|v| v.exact().is_some()) => {
                Self::key(&E::Mul(factors[1..].to_vec()).simplify()?)
            }
            E::Pow(base, p) if p.exact().is_some_and(|v| v.d == 1 && v.n > 0) => Self::key(base),
            _ => Ok(e.clone()),
        }
    }

    fn require(&mut self, e: &E) -> Calc<()> {
        match e {
            E::Mul(factors) => {
                for factor in factors {
                    self.require(factor)?;
                }
            }
            E::Pow(base, p) if p.exact().is_some_and(|v| v.n != 0) => self.require(base)?,
            _ => {}
        }
        let key = Self::key(e)?;
        if !self.required.contains(&key) {
            self.required.push(key);
        }
        Ok(())
    }

    fn known(&self, e: &E) -> Calc<Option<bool>> {
        if let Some(q) = e.number() {
            return Ok(Some(q != 0.));
        }
        // Reciprocals cannot be zero anywhere in their original domain.
        if matches!(e,E::Pow(_,p) if p.exact().is_some_and(|q|q.n<0)) {
            return Ok(Some(true));
        }
        let key = Self::key(e)?;
        if self.zero.contains(&key) {
            return Ok(Some(false));
        }
        if self.required.contains(&key) {
            return Ok(Some(true));
        }
        if let E::Mul(args) = &key {
            let mut all = true;
            for term in args {
                match self.known(term)? {
                    Some(false) => return Ok(Some(false)),
                    None => all = false,
                    _ => {}
                }
            }
            if all {
                return Ok(Some(true));
            }
        }
        Ok(None)
    }

    // For a linear pivot such as a+1, the zero branch fixes a to -1.
    // Substitute that value throughout the augmented matrix, including RHS.
    fn zero_value(key: &E) -> Option<(String, E)> {
        let mut names = std::collections::HashSet::new();
        key.collect_vars(&mut names);
        if names.len() != 1 {
            return None;
        }
        let name = names.into_iter().next()?;
        let coefficients = super::super::polynomial::coefficients(key, &name).ok()?;
        let [b, a] = coefficients.as_slice() else {
            return None;
        };
        Some((name, b.neg().div(*a).ok()?.expr()))
    }

    fn with_zero(&self, rows: &Matrix, key: &E) -> Calc<Option<(Matrix, Self)>> {
        let mut conditions = self.clone();
        let mut other = rows.clone();
        if let Some((name, value)) = Self::zero_value(key) {
            for required in &mut conditions.required {
                *required = required.substitute(&name, &value).simplify()?;
                if *required == ZERO {
                    return Ok(None);
                }
            }
            for entry in other.iter_mut().flatten() {
                *entry = entry.substitute(&name, &value).simplify()?;
            }
        }
        conditions.zero.push(key.clone());
        for entry in other.iter_mut().flatten() {
            if conditions.known(entry)? == Some(false) {
                *entry = ZERO;
            }
        }
        Ok(Some((other, conditions)))
    }

    fn labels(&self) -> Vec<String> {
        self.nonzero
            .iter()
            .map(|e| format!("{e} ≠ 0"))
            .chain(self.zero.iter().map(|e| format!("{e} = 0")))
            .collect()
    }
}

struct Case {
    conditions: Conditions,
    // None marks a free coordinate in the original solve argument order.
    values: Vec<Option<E>>,
}

#[derive(Default)]
struct Cases {
    solutions: Vec<Case>,
    has_empty: bool,
    splits: usize,
    work: usize,
}

impl Cases {
    // Limit total work across branches, including copies of large expressions.
    // The branch count alone does not bound the size of intermediate rows.
    fn charge(&mut self, expr: &E) -> Calc<()> {
        self.work += 1;
        if self.work > 500_000 {
            return Err(
                "solve: слишком большая промежуточная матрица, задайте часть параметров".into(),
            );
        }
        match expr {
            E::Mul(v) | E::Add(v) | E::Func(_, v) => {
                for term in v {
                    self.charge(term)?;
                }
            }
            E::Pow(base, exp) => {
                self.charge(base)?;
                self.charge(exp)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(
        &mut self,
        mut rows: Matrix,
        vars: &[String],
        pivots: &[usize],
        mut conditions: Conditions,
    ) -> Calc<()> {
        let n = vars.len();
        for i in pivots.len()..rows.len() {
            let residual = &rows[i][n];
            match conditions.known(residual)? {
                Some(true) => {
                    self.has_empty = true;
                    return Ok(());
                }
                Some(false) => {}
                None => {
                    self.has_empty = true;
                    // A compatibility equation can fix a parameter used
                    // by later rows, or contradict an earlier pivot.
                    let key = Conditions::key(residual)?;
                    let Some((updated, next)) = conditions.with_zero(&rows, &key)? else {
                        return Ok(());
                    };
                    rows = updated;
                    conditions = next;
                }
            }
        }
        let mut values = vec![None; n];
        for (row, &col) in rows.iter().zip(pivots) {
            let mut terms = vec![row[n].clone()];
            for (j, coefficient) in row[..n].iter().enumerate() {
                if j != col && *coefficient != ZERO {
                    terms.push(E::mul(E::neg(coefficient.clone()), E::var(&vars[j])));
                }
            }
            let numerator = E::Add(terms).simplify()?;
            values[col] = Some(if numerator == row[col] {
                E::Num(1.)
            } else {
                E::div(numerator, row[col].clone()).simplify()?
            });
        }
        self.solutions.push(Case { conditions, values });
        Ok(())
    }

    fn render(self, vars: &[String], domain: Vec<String>) -> SymResult {
        let mut column = None;
        let mut alternatives = Vec::new();
        for case in self.solutions {
            let parts = vars
                .iter()
                .zip(&case.values)
                .map(|(name, value)| match value {
                    Some(expr) => format!("{name} = {expr}"),
                    None => format!("{name} ∈ ℂ"),
                })
                .collect::<Vec<_>>();
            let mut text = parts.join(", ");
            let labels = case.conditions.labels();
            if !labels.is_empty() {
                text.push_str(" при ");
                text.push_str(&labels.join(" и "));
            } else {
                column = case.values.into_iter().collect::<Option<Vec<_>>>();
            }
            alternatives.push(text);
        }
        if alternatives.is_empty() {
            alternatives.push("∅".into());
        } else if self.has_empty {
            alternatives.push("иначе ∅".into());
        }
        SymResult {
            display: alternatives.join("; "),
            expr: None,
            column,
            domain,
        }
    }

    fn reduce(
        &mut self,
        mut rows: Matrix,
        vars: &[String],
        mut pivots: Vec<usize>,
        mut conditions: Conditions,
    ) -> Calc<()> {
        let n = vars.len();
        loop {
            for entry in rows.iter().flatten() {
                self.charge(entry)?;
            }
            let rank = pivots.len();
            // Search the entire remaining block for a proven nonzero pivot
            // before introducing a case distinction on a parameter.
            let mut pivot = None;
            'search: for col in 0..n {
                if pivots.contains(&col) {
                    continue;
                }
                for (i, row) in rows.iter_mut().enumerate().skip(rank) {
                    match conditions.known(&row[col])? {
                        Some(false) => row[col] = ZERO,
                        Some(true) => {
                            pivot = Some((i, col, true));
                            break 'search;
                        }
                        None => {
                            if pivot.is_none() {
                                pivot = Some((i, col, false));
                            }
                        }
                    }
                }
            }
            let Some((i, col, certain)) = pivot else {
                return self.finish(rows, vars, &pivots, conditions);
            };
            let divisor = rows[i][col].clone();
            let excluded = if !certain {
                self.splits += 1;
                if self.splits > 32 {
                    return Err(LIMIT.into());
                }
                let key = Conditions::key(&divisor)?;
                let other = conditions.with_zero(&rows, &key)?;
                conditions.require(&key)?;
                conditions.nonzero.push(key);
                other.map(|(matrix, zero_case)| (matrix, zero_case, pivots.clone()))
            } else {
                None
            };
            rows.swap(rank, i);
            let mut pivot_row = rows[rank].clone();
            let scale = if divisor.exact().is_some() {
                for entry in &mut pivot_row {
                    *entry = E::div(entry.clone(), divisor.clone()).expand()?;
                }
                rows[rank] = pivot_row.clone();
                E::Num(1.)
            } else {
                divisor
            };
            // No division by an undecided expression. Other pivot columns
            // stay zero because the pivot row already vanishes there.
            for (r, row) in rows.iter_mut().enumerate() {
                if r == rank || row[col] == ZERO {
                    continue;
                }
                let k = row[col].clone();
                for (entry, src) in row.iter_mut().zip(&pivot_row) {
                    *entry = E::sub(
                        E::mul(scale.clone(), entry.clone()),
                        E::mul(k.clone(), src.clone()),
                    )
                    .expand()?;
                }
                row[col] = ZERO;
            }
            pivots.push(col);
            if let Some((other, zero_case, old_pivots)) = excluded {
                self.reduce(rows, vars, pivots, conditions)?;
                return self.reduce(other, vars, old_pivots, zero_case);
            }
        }
    }
}

pub(super) fn parameters(
    rows: Matrix,
    vars: &[String],
    domain: Vec<String>,
    required: Vec<E>,
) -> Calc<SymResult> {
    let mut cases = Cases::default();
    let mut conditions = Conditions::default();
    for guard in required {
        conditions.require(&guard.simplify()?)?;
    }
    cases.reduce(rows, vars, Vec::new(), conditions)?;
    Ok(cases.render(vars, domain))
}

pub(super) fn numeric(
    rows: Vec<Vec<super::Q>>,
    vars: &[String],
    pivots: &[usize],
) -> Calc<SymResult> {
    let mut cases = Cases::default();
    let rows = rows
        .into_iter()
        .map(|row| row.into_iter().map(super::Q::expr).collect())
        .collect();
    cases.finish(rows, vars, pivots, Conditions::default())?;
    Ok(cases.render(vars, vec![]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbolic::{named, HashMap, SymbolicCommand, SymbolicProgram, ML};

    #[test]
    fn symbolic_branches_match_exact_rank_and_satisfy_original_equations() {
        let doc =
            roxmltree::Document::parse(include_str!("../../../fixtures/symbolic-pivots.xmcd"))
                .unwrap();
        for (index, node) in doc
            .descendants()
            .filter(|n| named(*n, ML, "symEval"))
            .take(10)
            .enumerate()
        {
            let program = SymbolicProgram::from_xml(node).unwrap();
            let [SymbolicCommand::Solve(vars)] = program.commands.as_slice() else {
                panic!()
            };
            let (E::Func(_, equations), _) = program.operand.evaluate(HashMap::new()).unwrap()
            else {
                panic!()
            };
            let rows = super::super::parameter_rows(&equations, vars).unwrap();
            let mut cases = Cases::default();
            cases
                .reduce(rows, vars, vec![], Conditions::default())
                .unwrap();
            for [a, b, c, d] in [
                [0, 0, 0, 0],
                [0, 0, 1, 1],
                [0, 1, 0, 2],
                [0, 2, 1, -1],
                [1, 1, 1, 1],
                [1, 2, 3, 4],
                [-1, 2, -2, 3],
                [-1, 1, 3, 0],
                [2, 1, 4, 2],
                [2, 0, 0, 0],
            ] {
                let env: HashMap<_, _> = [("a", a), ("b", b), ("c", c), ("d", d)]
                    .into_iter()
                    .map(|(name, v)| (name.to_string(), E::Num(v as f64)))
                    .collect();
                let eval = |e: &E| e.substitute_map(&env).simplify().unwrap();
                let matches = cases
                    .solutions
                    .iter()
                    .filter(|case| {
                        case.conditions.nonzero.iter().all(|e| eval(e) != ZERO)
                            && case.conditions.zero.iter().all(|e| eval(e) == ZERO)
                    })
                    .collect::<Vec<_>>();
                let n = vars.len();
                let mut numeric = equations
                    .iter()
                    .map(|e| {
                        let mut row = super::super::affine(&eval(e), vars).unwrap();
                        row[n] = row[n].neg();
                        row
                    })
                    .collect::<Vec<_>>();
                let rank = super::super::reduce(&mut numeric, n).unwrap().len();
                let consistent = numeric[rank..]
                    .iter()
                    .all(|row| row[n] == super::super::ZERO);
                assert_eq!(
                    matches.len(),
                    usize::from(consistent),
                    "region {} inputs {env:?}",
                    index + 1
                );
                if let Some(case) = matches.first() {
                    assert_eq!(case.values.iter().flatten().count(), rank);
                    for offset in [-2., 3.] {
                        let mut mapping = env.clone();
                        for (i, name) in vars.iter().enumerate() {
                            if case.values[i].is_none() {
                                mapping.insert(name.clone(), E::Num(offset + i as f64));
                            }
                        }
                        for (name, value) in vars.iter().zip(&case.values) {
                            if let Some(v) = value {
                                let result = v.substitute_map(&mapping).simplify().unwrap();
                                assert!(result.exact().is_some());
                                mapping.insert(name.clone(), result);
                            }
                        }
                        for row in &equations {
                            assert_eq!(
                                row.substitute_map(&mapping).simplify().unwrap(),
                                ZERO,
                                "region {} inputs {mapping:?}",
                                index + 1
                            );
                        }
                    }
                }
            }
        }
    }
}
