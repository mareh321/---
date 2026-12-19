//! Polynomial solve beyond the numeric linear and quadratic cases.
//! Results with free parameters describe the indicated real branch.
//! Never return a partial root list if a remaining factor is unsupported.
use super::{forms, polynomial, Calc, HashSet, SymExpr as E, SymResult};

pub(super) fn solve(e: &E, source: &E, x: &str) -> Calc<SymResult> {
    let equation = e.simplify()?;
    let mut names = HashSet::new();
    equation.collect_vars(&mut names);
    names.remove(x);
    if names.is_empty() {
        let mut guards = Vec::new();
        source.gather_domain(&mut guards);
        if !guards.is_empty() && guards.iter().all(|(_, sign)| *sign == super::Sign::NONZERO) {
            let excluded = guards.iter().map(|(arg, _)| *arg).collect::<Vec<_>>();
            let reduced = polynomial::admissible_numerator(&equation, &excluded, x)?;
            let mut answer = solve(&reduced, &reduced, x)?;
            answer.domain = source.collect_domain();
            return Ok(answer);
        }
        let c = polynomial::coefficients(&equation, x)?;
        if c.len() <= 3 {
            return forms::rational_roots(&equation, source, x, &c);
        }
    }
    let entries = polynomial::entries(&equation, x)?;
    if let [constant] = entries.as_slice() {
        // A vanishing leading coefficient can leave a condition on an
        // unresolved parameter. Neither branch is a finite numeric vector.
        let display = if constant.has_any_var() {
            format!("{x} ∈ ℂ при {constant} = 0, {x} ∈ ∅ при {constant} ≠ 0")
        } else if *constant == E::Num(0.) {
            format!("{x} ∈ ℂ")
        } else {
            format!("{x} ∈ ∅")
        };
        return Ok(SymResult {
            display,
            domain: source.collect_domain(),
            column: None,
            expr: None,
        });
    }
    let mut domain = source.collect_domain();
    let mut restrictions = Vec::new();
    source.gather_domain(&mut restrictions);
    if restrictions.iter().any(|(arg, _)| arg.contains_var(x)) {
        return Err("solve: требуется проверка исключённых значений неизвестной".into());
    }
    // Preserve explicit factors (including irreducible quadratics). Otherwise
    // use exact division to discover factors, then solve each independently.
    let decomposed = if matches!(equation, E::Mul(_) | E::Pow(..)) {
        equation
    } else if entries.len() >= 3 {
        match polynomial::factor(&equation) {
            Ok(factored) => factored,
            Err(_) if entries.len() == 3 => equation,
            Err(err) => return Err(err),
        }
    } else {
        equation
    };
    let mut roots = Vec::new();
    solve_part(&decomposed, x, &mut roots, &mut domain)?;
    domain.sort();
    domain.dedup();
    forms::root_result(x, roots, domain)
}

fn solve_part(e: &E, x: &str, roots: &mut Vec<E>, domain: &mut Vec<String>) -> Calc<()> {
    if !e.contains_var(x) {
        if e.has_any_var() {
            domain.push(format!("{e} ≠ 0"));
        }
        return Ok(());
    }
    if let E::Mul(factors) = e {
        for f in factors {
            solve_part(f, x, roots, domain)?;
        }
        return Ok(());
    }
    if let E::Pow(base, exponent) = e {
        if exponent.exact().is_some_and(|q| q.d == 1 && q.n > 0) {
            return solve_part(base, x, roots, domain);
        }
    }
    let c = polynomial::entries(e, x)?;
    if c.len() > 3 {
        let factored = polynomial::factor(e)?;
        if let E::Mul(parts) = &factored {
            // Recurse only when the degree in x actually decreases.
            if parts.iter().filter(|part| part.contains_var(x)).count() >= 2 {
                return solve_part(&factored, x, roots, domain);
            }
        }
        return Err(
            "solve: остался множитель степени выше двух, полный набор корней не найден".into(),
        );
    }
    let values = if let Some(dense) = c.iter().map(E::exact).collect::<Option<Vec<_>>>() {
        forms::rational_roots(e, e, x, &dense)?
            .column
            .ok_or("solve: нет конечного набора корней")?
    } else {
        parameter_roots(&c, domain)?
    };
    for root in values {
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    Ok(())
}

fn parameter_roots(c: &[E], domain: &mut Vec<String>) -> Calc<Vec<E>> {
    let leading = c.last().unwrap();
    if leading.has_any_var() {
        domain.push(format!("{leading} ≠ 0"));
    }
    let roots = match c {
        [constant, slope] => vec![E::div(E::neg(constant.clone()), slope.clone()).simplify()?],
        [constant, linear, quadratic] => {
            let (middle, radicand, denom) = if *linear == E::Num(0.) {
                (
                    E::Num(0.),
                    E::div(E::neg(constant.clone()), quadratic.clone()).simplify()?,
                    E::Num(1.),
                )
            } else {
                let disc = E::sub(
                    E::pow(linear.clone(), E::Num(2.)),
                    E::Mul(vec![E::Num(4.), quadratic.clone(), constant.clone()]),
                )
                .expand()?;
                (
                    E::neg(linear.clone()),
                    disc,
                    E::mul(E::Num(2.), quadratic.clone()),
                )
            };
            let radical = E::Func("sqrt".into(), vec![radicand]);
            domain.extend(radical.collect_domain());
            let radical = radical.simplify()?;
            vec![
                E::div(E::sub(middle.clone(), radical.clone()), denom.clone()).simplify()?,
                E::div(E::add(middle, radical), denom).simplify()?,
            ]
        }
        _ => return Err("solve: задайте числовые параметры".into()),
    };
    Ok(roots)
}

pub(super) fn filter_roots(
    mut answer: SymResult,
    x: &str,
    sign: super::Sign,
    equation: &E,
    native: bool,
) -> Calc<SymResult> {
    let Some(candidates) = answer.column.take() else {
        if equation.simplify()? == E::Num(0.) {
            answer.domain.push(sign.condition(x));
            answer.display = format!("{x} ∈ ℝ");
        } else if equation.has_any_var() && !equation.contains_var(x) {
            answer.domain.push(sign.condition(x));
        }
        return Ok(answer);
    };
    let mut roots = Vec::new();
    for root in &candidates {
        if sign.accepts(root)? {
            roots.push(root.clone());
        }
    }
    // On a native keyword arrow assume guides simplification. Mathcad
    // returns the unconstrained roots if none survive (see empty.xmcd).
    // An excluded denominator is never in candidates in the first place.
    if native && roots.is_empty() {
        roots = candidates;
        if roots.iter().all(|r| r.number().is_some()) {
            roots.sort_by(|a, b| b.number().unwrap().total_cmp(&a.number().unwrap()));
        }
    }
    forms::root_result(x, roots, answer.domain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbolic::{named, HashMap, SymbolicProgram, ML};

    fn sheet() -> Vec<SymbolicProgram> {
        let doc =
            roxmltree::Document::parse(include_str!("../../fixtures/symbolic-equations.xmcd"))
                .unwrap();
        doc.descendants()
            .filter(|n| named(*n, ML, "symEval"))
            .map(|n| SymbolicProgram::from_xml(n).unwrap())
            .collect()
    }

    #[test]
    fn exact_substitution_checks_roots_and_parameter_systems() {
        let programs = sheet();
        for (a, b, c) in [(1., -5., 6.), (4., -4., 1.), (9., 3., -2.)] {
            let env = HashMap::from([
                ("a".into(), E::Num(a)),
                ("b".into(), E::Num(b)),
                ("c".into(), E::Num(c)),
            ]);
            for i in [1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15] {
                let program = &programs[i - 1];
                // Region 13 now includes the singular branches, so its
                // numeric column exists only after specialization.
                let answer = if i == 13 {
                    program.evaluate(&env)
                } else {
                    program.evaluate(&HashMap::new())
                }
                .unwrap();
                let values = answer.column.unwrap();
                let (expr, _) = program.operand.evaluate(env.clone()).unwrap();
                if let E::Func(_, rows) = expr {
                    let names: &[&str] = match i {
                        13 => &["x", "y"],
                        14 => &["y", "x"],
                        15 => &["x", "y", "z"],
                        _ => panic!(),
                    };
                    let mapping: HashMap<_, _> = names
                        .iter()
                        .zip(values)
                        .map(|(name, v)| {
                            (name.to_string(), v.substitute_map(&env).simplify().unwrap())
                        })
                        .collect();
                    for row in rows {
                        assert_eq!(
                            row.substitute_map(&mapping).simplify().unwrap(),
                            E::Num(0.),
                            "system #{i}"
                        );
                    }
                } else {
                    for root in values {
                        let v = root.substitute_map(&env).simplify().unwrap();
                        assert_eq!(
                            expr.substitute("x", &v).simplify().unwrap(),
                            E::Num(0.),
                            "equation #{i}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn reject_partial_roots_and_recheck_singular_inputs() {
        let programs = sheet();
        let mut env = HashMap::from([
            ("a".into(), E::Num(-1.)),
            ("b".into(), E::Num(3.)),
            ("c".into(), E::Num(1.)),
        ]);
        let singular = programs[12].evaluate(&env).unwrap();
        assert_eq!(singular.display, "∅");
        assert!(singular.column.is_none());
        env.insert("a".into(), E::Num(0.));
        assert_eq!(programs[5].evaluate(&env).unwrap().to_string(), "x = -1/3");
        let x = E::var("x");
        let irreducible = E::sub(E::pow(x.clone(), E::Num(3.)), E::Num(2.));
        let product = E::mul(irreducible, x);
        assert!(solve(&product, &product, "x")
            .unwrap_err()
            .contains("полный набор"));
        let nonlinear = vec![
            E::mul(E::var("x"), E::var("y")),
            E::sub(E::var("y"), E::var("a")),
        ];
        assert!(crate::symbolic::linear::system(
            &nonlinear,
            &["x".into(), "y".into()],
            &E::Add(nonlinear.clone())
        )
        .is_err());
    }
}
