//! Exact reduction of one prescribed path. For x = h(t), x' = F(t,x,z)
//! solve F = h'. For x' = v, v' = F(t,x,v,z) solve F = h'' instead.
//! This also covers a scalar second-order equation after order reduction.
//! No free differential coordinates may remain in this special case.
use super::{Calc, Context, Expr, Matrix, OdeBlock, Value, MAX_CELLS};
use std::sync::Arc;

#[derive(Debug, PartialEq)]
pub(crate) struct Prescribed {
    position: usize,
    velocity: Option<usize>,
    path_side: usize,
    coefficient: Option<f64>,
}

pub(super) fn state_slot(expr: &Expr) -> Option<usize> {
    let Expr::Index(array, indices, origin) = expr else {
        return None;
    };
    let [Expr::Literal(index)] = indices.as_slice() else {
        return None;
    };
    if !matches!(array.as_ref(), Expr::Param(1))
        || !matches!(origin.as_ref(), Expr::Literal(v) if v.real_scalar() == Ok(0.))
    {
        return None;
    }
    let slot = index.real_scalar().ok()?;
    (slot.fract() == 0. && (0.0..32.).contains(&slot)).then_some(slot as usize)
}

fn time_only(expr: &Expr) -> bool {
    match expr {
        Expr::Param(0) | Expr::Literal(_) | Expr::Ref(_) | Expr::Projected(..) => true,
        Expr::Builtin(_, args) => args.iter().all(time_only),
        _ => false,
    }
}

// Prove a constant coefficient structurally. Probing F at two values
// could misclassify a nonlinear equation and silently change its branch.
fn coefficient(expr: &Expr, z: usize) -> Option<f64> {
    if let Some(slot) = state_slot(expr) {
        return Some(if slot == z { 1. } else { 0. });
    }
    let Expr::Builtin(op, args) = expr else {
        return time_only(expr).then_some(0.);
    };
    let c = |e| coefficient(e, z);
    match (op.as_str(), args.as_slice()) {
        ("neg", [a]) => Some(-c(a)?),
        ("plus", [a, b]) => Some(c(a)? + c(b)?),
        ("minus", [a, b]) => Some(c(a)? - c(b)?),
        ("mult", [Expr::Literal(k), a] | [a, Expr::Literal(k)]) => {
            Some(k.real_scalar().ok()? * c(a)?)
        }
        ("div", [a, Expr::Literal(k)]) => Some(c(a)? / k.real_scalar().ok()?),
        _ => args.iter().all(|arg| c(arg) == Some(0.)).then_some(0.),
    }
}

impl Prescribed {
    pub(crate) fn detect(rows: &[Expr], algebraic: &[usize], results: &[usize]) -> Option<Self> {
        let &[z] = algebraic else { return None };
        let Expr::Builtin(op, sides) = &rows[z] else {
            return None;
        };
        if op != "minus" || sides.len() != 2 {
            return None;
        }
        for path_side in 0..2 {
            let Some(position) = state_slot(&sides[1 - path_side]) else {
                continue;
            };
            if position == z || !results.contains(&position) || !time_only(&sides[path_side]) {
                continue;
            }
            let velocity = match rows.len() {
                2 => None,
                3 => {
                    let v = state_slot(&rows[position])?;
                    if v == z || v == position || v >= rows.len() {
                        return None;
                    }
                    Some(v)
                }
                _ => return None,
            };
            return Some(Self {
                position,
                velocity,
                path_side,
                coefficient: coefficient(&rows[velocity.unwrap_or(position)], z)
                    .filter(|k| k.is_finite() && k.abs() >= 1e-14),
            });
        }
        None
    }
}

// Forward automatic differentiation. Entries contain the value and the
// actual first and second derivatives (not Taylor coefficients).
#[derive(Clone, Copy)]
struct Jet(f64, f64, f64);

impl Jet {
    fn compose(self, value: f64, first: f64, second: f64) -> Self {
        Self(
            value,
            first * self.1,
            second * self.1 * self.1 + first * self.2,
        )
    }

    fn product(self, b: Self) -> Self {
        Self(
            self.0 * b.0,
            self.1 * b.0 + self.0 * b.1,
            self.2 * b.0 + 2. * self.1 * b.1 + self.0 * b.2,
        )
    }

    fn power(self, n: i32) -> Self {
        match n {
            0 => Self(1., 0., 0.),
            1 => self,
            _ => self.compose(
                self.0.powi(n),
                n as f64 * self.0.powi(n - 1),
                (n * (n - 1)) as f64 * self.0.powi(n - 2),
            ),
        }
    }

    fn eval(expr: &Expr, time: f64, ctx: &Context<'_>) -> Calc<Self> {
        ctx.spend(1)?;
        let jet = |e: &Expr| Self::eval(e, time, ctx);
        let invalid = "Odesolve: заданная траектория содержит неподдерживаемую операцию для вычисления производной";
        let result = match expr {
            Expr::Param(0) => Self(time, 1., 0.),
            Expr::Literal(_) | Expr::Ref(_) | Expr::Projected(..) => {
                Self(expr.evaluate(ctx)?.scalar()?.real_scalar()?, 0., 0.)
            }
            Expr::Builtin(op, args) => {
                match (op.as_str(), args.as_slice()) {
                    ("neg", [a]) => jet(a)?.product(Self(-1., 0., 0.)),
                    ("plus" | "minus", [a, b]) => {
                        let a = jet(a)?;
                        let b = jet(b)?;
                        let s = if op == "plus" { 1. } else { -1. };
                        Self(a.0 + s * b.0, a.1 + s * b.1, a.2 + s * b.2)
                    }
                    ("mult", [a, b]) => jet(a)?.product(jet(b)?),
                    ("div", [a, b]) => jet(a)?.product(jet(b)?.power(-1)),
                    ("pow", [a, b])
                        if matches!(b, Expr::Literal(_) | Expr::Ref(_) | Expr::Projected(..)) =>
                    {
                        let n = jet(b)?.0;
                        if n.fract() != 0. || n.abs() > 64. {
                            return Err("Odesolve: для траектории нужна постоянная целая степень от −64 до 64".into());
                        }
                        jet(a)?.power(n as i32)
                    }
                    ("sin", [a]) => {
                        let a = jet(a)?;
                        let (s, c) = a.0.sin_cos();
                        a.compose(s, c, -s)
                    }
                    ("cos", [a]) => {
                        let a = jet(a)?;
                        let (s, c) = a.0.sin_cos();
                        a.compose(c, -s, -c)
                    }
                    ("exp", [a]) => {
                        let a = jet(a)?;
                        let e = a.0.exp();
                        a.compose(e, e, e)
                    }
                    ("ln", [a]) => {
                        let a = jet(a)?;
                        a.compose(a.0.ln(), 1. / a.0, -1. / (a.0 * a.0))
                    }
                    _ => return Err(invalid.into()),
                }
            }
            _ => return Err(invalid.into()),
        };
        if !result.0.is_finite() || !result.1.is_finite() || !result.2.is_finite() {
            return Err(
                "Odesolve: траектория или её производная не определена в расчётной точке".into(),
            );
        }
        Ok(result)
    }
}

impl Prescribed {
    fn path(&self, block: &OdeBlock, time: Value, ctx: &Context<'_>) -> Calc<Jet> {
        let Expr::Matrix(_, 1, rows) = &block.rhs.body else {
            return Err("Odesolve: неверная форма системы ограничений".into());
        };
        let Expr::Builtin(_, sides) = &rows[block.algebraic_slots[0]] else {
            return Err("Odesolve: неверная форма заданной траектории".into());
        };
        Jet::eval(&sides[self.path_side], time.real_scalar()?, ctx)
    }

    pub(super) fn set_state(
        &self,
        block: &OdeBlock,
        time: Value,
        state: &mut [Value],
        initial: bool,
        ctx: &Context<'_>,
    ) -> Calc<()> {
        let path = self.path(block, time, ctx)?;
        let mut assign = |slot: usize, expected: f64, name: &str| -> Calc<()> {
            let actual = state[slot].real_scalar()?;
            if initial
                && block.initials[slot].is_some()
                && (actual - expected).abs() > 1e-10 * expected.abs().max(1.)
            {
                return Err(format!("Odesolve: {name} не согласовано с заданной траекторией. Ожидалось {expected}, задано {actual}"));
            }
            state[slot] = Value::scalar(expected)?;
            Ok(())
        };
        assign(self.position, path.0, "начальное значение")?;
        if let Some(slot) = self.velocity {
            assign(slot, path.1, "начальное значение производной")?;
        }
        Ok(())
    }

    // The affine case has only one root. Avoid Newton, finite differences
    // and continuation, but verify the result against the original RHS.
    pub(super) fn solve_affine(
        &self,
        block: &OdeBlock,
        time: Value,
        state: &mut [Value],
        ctx: &Context<'_>,
    ) -> Calc<bool> {
        let Some(k) = self.coefficient else {
            return Ok(false);
        };
        let z = block.algebraic_slots[0];
        self.set_state(block, time, state, false, ctx)?;
        state[z] = Value::scalar(0.)?;
        let offset = block.constraint_values(time, state, ctx)?[0];
        state[z] = Value::scalar(-offset / k)?;
        let error = block.constraint_values(time, state, ctx)?[0];
        if error.abs() > 1e-10 * offset.abs().max(1.) {
            return Err(
                "Odesolve: потеря точности при восстановлении алгебраической переменной".into(),
            );
        }
        Ok(true)
    }

    pub(super) fn residual(
        &self,
        block: &OdeBlock,
        time: Value,
        rows: &[Expr],
        scope: &Context<'_>,
    ) -> Calc<Vec<f64>> {
        let path = self.path(block, time, scope)?;
        let slot = self.velocity.unwrap_or(self.position);
        let equation = rows[slot].evaluate(scope)?.scalar()?.real_scalar()?;
        let expected = if self.velocity.is_some() {
            path.2
        } else {
            path.1
        };
        Ok(vec![equation - expected])
    }
}

impl OdeBlock {
    // A constraint containing only time and differential coordinates
    // needs a different diagnosis from a singular root such as z²=0.
    pub(super) fn hidden_constraint(&self) -> bool {
        let Expr::Matrix(_, 1, rows) = &self.rhs.body else {
            return false;
        };
        self.algebraic_slots.iter().any(|&row| {
            self.algebraic_slots
                .iter()
                .all(|&z| coefficient(&rows[row], z) == Some(0.))
        })
    }

    pub(super) fn prescribed_table(
        &self,
        start: Value,
        end: Value,
        mut state: Vec<Value>,
        steps: usize,
        ctx: &Context<'_>,
    ) -> Calc<Arc<Matrix>> {
        let span = end.real_scalar()? - start.real_scalar()?;
        let cols = state.len() + 1;
        if (steps + 1) * cols > MAX_CELLS {
            return Err("Odesolve: слишком большая результирующая таблица".into());
        }
        let mut values = Vec::with_capacity((steps + 1) * cols);
        let mut time = start;
        let z = self.algebraic_slots[0];
        let path = self
            .prescribed
            .as_ref()
            .ok_or("Odesolve: нет заданной траектории")?;
        let mut previous = None;
        let mut reference = None;
        values.push(time);
        values.extend_from_slice(&state);
        for i in 1..=steps {
            let next = if i == steps {
                end
            } else {
                Value::scalar(start.number + span * (i as f64 / steps as f64))?
            };
            if next.number == time.number {
                return Err("Odesolve: соседние узлы траектории совпадают. Проверьте интервал и число шагов".into());
            }
            let mut target = state.clone();
            // On a uniform grid the last two accepted roots give a cheap
            // secant predictor. Reuse the last verified Jacobian. A large
            // displacement or a failed chord test needs full continuation.
            let mut accepted = None;
            if let Some(old) = previous {
                let current = state[z].number;
                let delta: f64 = current - old;
                let limit = 0.01 * current.abs().max(1.);
                if delta.abs() < limit {
                    path.set_state(self, next, &mut target, false, ctx)?;
                    target[z] = Value::scalar(current + delta)?;
                    let jac = match reference.take() {
                        Some(jac) => jac,
                        None => self.constraint_jacobian(time, &state, ctx)?,
                    };
                    if let Ok(Some(new_jac)) = self.constrain(next, &mut target, Some(&jac), ctx) {
                        if (target[z].number - current).abs() < limit
                            && self.local_chord(time, &state, next, &target, &jac, ctx)?
                        {
                            accepted = Some(new_jac);
                        }
                    }
                }
            }
            if accepted.is_none() {
                target.copy_from_slice(&state);
                self.project_branch(time, &state, next, &mut target, ctx)?;
            }
            if path.coefficient.is_none() {
                previous = Some(state[z].number);
                reference = accepted;
            }
            values.push(next);
            values.extend_from_slice(&target);
            state = target;
            time = next;
        }
        Ok(Arc::new(Matrix::from_values(steps + 1, cols, values)?))
    }
}
