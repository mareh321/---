//! Translate Mathcad guesses to the real coordinates used by Levenberg–Marquardt.
//! The seed fixes shape, SI dimensions and whether a variable has an imaginary axis.
use super::*;

fn cells(value: &Datum) -> Calc<&[Value]> {
    match value {
        Datum::Scalar(v) => Ok(std::slice::from_ref(v)),
        Datum::Matrix(m) => Ok(&m.values),
        _ => Err("решатель ожидает число или числовой массив".into()),
    }
}

fn unpack(seeds: &[Datum], x: &[f64]) -> Calc<Vec<Datum>> {
    let mut coords = x.iter().copied();
    seeds
        .iter()
        .map(|seed| {
            let mut read = |template: Value| -> Calc<Value> {
                let mut value =
                    template.with_number(coords.next().ok_or("не хватает координат")?)?;
                if template.imaginary != 0. {
                    let im = coords.next().ok_or("нет мнимой координаты")?;
                    if !im.is_finite() {
                        return Err("неконечная мнимая координата".into());
                    }
                    value.imaginary = im;
                }
                Ok(value)
            };
            match seed {
                Datum::Scalar(v) => Ok(read(*v)?.into()),
                Datum::Matrix(m) => {
                    let data = m.values.iter().copied().map(read).collect::<Calc<_>>()?;
                    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                        m.rows, m.cols, data,
                    )?)))
                }
                _ => Err("недопустимое приближение".into()),
            }
        })
        .collect()
}

pub(super) fn solve(
    sb: &SolveBlockExpr,
    ctx: &Context<'_>,
    tolerance: Option<f64>,
) -> Calc<CachedValue> {
    if sb.constraints.is_empty() {
        return Err("блок Given … Find требует хотя бы одно уравнение или ограничение".into());
    }
    let mut x0 = Vec::new();
    let mut seeds = Vec::new();
    for i in 0..sb.vars.len() {
        let seed = sb.guess(i, ctx)?;
        for v in cells(&seed)? {
            x0.push(v.number);
            if v.imaginary != 0. {
                x0.push(v.imaginary);
            }
            if x0.len() > 32 {
                return Err(
                    "решатель поддерживает до 32 действительных координат неизвестных".into(),
                );
            }
        }
        seeds.push(seed);
    }
    // Always retain both components of an equality, even if a particular probe
    // has zero imaginary part. Otherwise the Jacobian changes size at real roots.
    let mut residuals = |x: &[f64]| -> Calc<Vec<f64>> {
        let mut locals = ctx.locals.to_vec();
        for ((name, _), value) in sb.vars.iter().zip(unpack(&seeds, x)?) {
            set_local(&mut locals, name, value);
        }
        let current = Context {
            locals: &locals,
            ..*ctx
        };
        let mut out = Vec::new();
        for (kind, expr) in &sb.constraints {
            let result = expr.evaluate(&current)?;
            for v in cells(&result)? {
                if out.len() >= 2 * MAX_CELLS {
                    return Err("слишком много ограничений".into());
                }
                let pair = match kind {
                    ConstraintKind::Eq => [v.number, v.imaginary],
                    _ if v.imaginary != 0. => {
                        return Err("неравенства требуют действительных величин".into())
                    }
                    ConstraintKind::Le => [v.number.max(0.), 0.],
                    ConstraintKind::Ge => [(-v.number).max(0.), 0.],
                };
                out.extend(pair);
            }
        }
        Ok(out)
    };
    let sol = solve_lm(&mut residuals, &x0, false, ctx)?;
    let errors = residuals(&sol)?;
    if let Some(tolerance) = tolerance {
        let max_error = errors
            .chunks_exact(2)
            .map(|p| p[0].hypot(p[1]))
            .fold(0., f64::max);
        if max_error > tolerance {
            return Err(format!(
                "решатель не сошёлся (макс. невязка {max_error:.2e} выше CTOL={tolerance:.2e}); уточните начальное приближение или используйте minerr"
            ));
        }
    }
    let norm = errors.into_iter().fold(0., f64::hypot);
    let mut solutions = unpack(&seeds, &sol)?;
    let datum = if solutions.len() == 1 {
        solutions.remove(0)
    } else {
        Datum::array(solutions.len(), 1, solutions)?
    };
    Ok(CachedValue {
        datum,
        solver_error: Some(Value::scalar(norm)?),
        outputs: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use crate::sheet::Sheet;

    fn sheet(seed: &str, left: &str, op: &str, right: &str, method: &str, probe: &str) -> Sheet {
        let doc = format!(
            r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30" xmlns:m="http://schemas.mathsoft.com/math30"><regions>
          <region region-id="1" top="10"><math><m:define><m:id>z</m:id>{seed}</m:define></math></region>
          <region region-id="2" top="40"><math><m:id>Given</m:id></math></region>
          <region region-id="3" top="70"><math><m:apply><m:{op}/>{left}{right}</m:apply></math></region>
          <region region-id="4" top="100"><math><m:define><m:id>ans</m:id><m:apply><m:{method}/><m:id>z</m:id></m:apply></m:define></math></region>
          <region region-id="5" top="130"><math><m:eval>{probe}</m:eval></math></region>
        </regions></worksheet>"#
        );
        let mut s = Sheet::import(&doc).unwrap();
        s.full();
        s
    }
    const Z: &str = "<m:id>z</m:id>";
    const I: &str = r#"<m:imag symbol="i">1</m:imag>"#;
    const Z2: &str = "<m:apply><m:pow/><m:id>z</m:id><m:real>2</m:real></m:apply>";
    const NEG4: &str = "<m:real>-4</m:real>";
    const ANS: &str = "<m:id>ans</m:id>";

    fn check(s: &Sheet, index: usize, target: f64) {
        let actual = s.display(index).unwrap().parse::<f64>().unwrap();
        assert!((actual - target).abs() < 1e-8, "{actual}");
    }

    #[test]
    fn complex_guess_finds_imaginary_root_and_preserves_real_domain() {
        let probe = format!("<m:apply><m:div/>{ANS}{I}</m:apply>");
        for method in ["Find", "Minerr"] {
            let s = sheet(I, Z2, "equal", NEG4, method, &probe);
            check(&s, 4, 2.);
        }
        let real = sheet("<m:real>1</m:real>", Z2, "equal", NEG4, "Find", ANS);
        assert!(real.display(3).unwrap_err().contains("CTOL"));
        let invalid = sheet(I, Z, "lessOrEqual", NEG4, "Find", ANS);
        assert!(invalid.display(3).unwrap_err().contains("неравенства"));
    }

    #[test]
    fn vector_shape_and_values_round_trip_through_solver() {
        let seed = r#"<m:matrix rows="2" cols="1"><m:real>1</m:real><m:real>1</m:real></m:matrix>"#;
        let target =
            r#"<m:matrix rows="2" cols="1"><m:real>3</m:real><m:real>-2</m:real></m:matrix>"#;
        for method in ["Find", "Minerr"] {
            let s = sheet(seed, Z, "equal", target, method, ANS);
            let csv = s.export_csv(3, ',', None).unwrap();
            let vals: Vec<f64> = csv.lines().map(|l| l.parse().unwrap()).collect();
            assert_eq!(vals.len(), 2);
            assert!((vals[0] - 3.).abs() < 1e-8 && (vals[1] + 2.).abs() < 1e-8);
        }
    }

    #[test]
    fn compatible_units_preserved_and_incompatible_rejected() {
        let m = "<m:id>m</m:id>";
        let probe = format!("<m:apply><m:div/>{ANS}{m}</m:apply>");
        let rhs = "<m:apply><m:mult/><m:real>250</m:real><m:id>cm</m:id></m:apply>";
        let s = sheet(m, Z, "equal", rhs, "Find", &probe);
        check(&s, 4, 2.5);
        assert!(sheet(m, Z, "equal", "<m:id>s</m:id>", "Find", ANS)
            .display(3)
            .is_err());
    }

    #[test]
    fn rank_deficient_constraints_check_consistency() {
        let left = r#"<m:matrix rows="2" cols="1"><m:id>z</m:id><m:id>z</m:id></m:matrix>"#;
        let right =
            r#"<m:matrix rows="2" cols="1"><m:real>2</m:real><m:real>2</m:real></m:matrix>"#;
        let seed = "<m:real>0</m:real>";
        check(&sheet(seed, left, "equal", right, "Find", ANS), 3, 2.);
        let bad = right.replacen(">2<", ">4<", 1);
        assert!(sheet(seed, left, "equal", &bad, "Find", ANS)
            .display(3)
            .unwrap_err()
            .contains("CTOL"));
        check(&sheet(seed, left, "equal", &bad, "Minerr", ANS), 3, 3.);
    }
}
