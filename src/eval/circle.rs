//! Reduce a planar, constant-radius constraint to angle and angular speed.
//! Recognize the equations structurally. A generic algebraic equation must
//! never be treated as a circle merely because it agrees at the initial point.
use super::{prescribed::state_slot, Calc, Context, Expr, Matrix, OdeBlock, Value, MAX_CELLS};
use std::sync::Arc;

#[derive(Debug, PartialEq)]
pub struct Circle {
    radius: f64,
    acceleration: [f64; 2],
    coupling: f64,
    tolerance: f64,
}

fn binary<'a>(e: &'a Expr, name: &str) -> Option<(&'a Expr, &'a Expr)> {
    let Expr::Builtin(op, args) = e else {
        return None;
    };
    let [a, b] = args.as_slice() else { return None };
    (op == name).then_some((a, b))
}

fn constant(e: &Expr, ctx: &Context<'_>) -> Option<f64> {
    match e {
        Expr::Literal(_) | Expr::Ref(_) | Expr::Projected(..) => {
            e.evaluate(ctx).ok()?.scalar().ok()?.real_scalar().ok()
        }
        Expr::Builtin(op, args) => {
            let c = |x| constant(x, ctx);
            let value = match (op.as_str(), args.as_slice()) {
                ("neg", [x]) => -c(x)?,
                ("mult", [x, y]) => c(x)? * c(y)?,
                ("div", [x, y]) => c(x)? / c(y)?,
                ("pow", [x, y]) if c(y)? == 2. => c(x)?.powi(2),
                _ => return None,
            };
            value.is_finite().then_some(value)
        }
        _ => None,
    }
}

// Coefficients of 1, q, F and q*F. Reject higher powers and other slots.
fn polynomial(e: &Expr, q: usize, ctx: &Context<'_>) -> Option<[f64; 4]> {
    if let Some(c) = constant(e, ctx) {
        return Some([c, 0., 0., 0.]);
    }
    if let Some(i) = state_slot(e) {
        return if i == q {
            Some([0., 1., 0., 0.])
        } else if i == 4 {
            Some([0., 0., 1., 0.])
        } else {
            None
        };
    }
    let Expr::Builtin(op, args) = e else {
        return None;
    };
    let poly = |x| polynomial(x, q, ctx);
    match (op.as_str(), args.as_slice()) {
        ("neg", [x]) => Some(poly(x)?.map(|v| -v)),
        ("plus" | "minus", [x, y]) => {
            let (a, b) = (poly(x)?, poly(y)?);
            Some(std::array::from_fn(|i| {
                if op == "plus" {
                    a[i] + b[i]
                } else {
                    a[i] - b[i]
                }
            }))
        }
        ("div", [x, y]) => {
            let k = constant(y, ctx)?;
            Some(poly(x)?.map(|v| v / k))
        }
        ("mult", [x, y]) => {
            let (a, b) = (poly(x)?, poly(y)?);
            let mut out = [0.; 4];
            for (i, u) in a.iter().enumerate() {
                for (j, v) in b.iter().enumerate() {
                    if *u == 0. || *v == 0. {
                        continue;
                    }
                    if i & j != 0 {
                        return None;
                    }
                    out[i | j] += u * v;
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn squares(e: &Expr, first: usize) -> bool {
    let square = |x: &Expr| {
        binary(x, "pow").and_then(|(base, n)| {
            if matches!(n,Expr::Literal(k) if k.real_scalar()==Ok(2.)) {
                state_slot(base)
            } else {
                None
            }
        })
    };
    binary(e, "plus").is_some_and(|(a, b)| {
        let pair = (square(a), square(b));
        pair == (Some(first), Some(first + 2)) || pair == (Some(first + 2), Some(first))
    })
}

impl Circle {
    fn recognize(block: &OdeBlock, ctx: &Context<'_>) -> Option<([f64; 2], f64, Option<f64>)> {
        if block.algebraic_slots != [4] || block.result_slots != [0, 2, 4] {
            return None;
        }
        let Expr::Matrix(_, _, rows) = &block.rhs.body else {
            return None;
        };
        let [vx, ax, vy, ay, constraint] = rows.as_slice() else {
            return None;
        };
        if state_slot(vx) != Some(1) || state_slot(vy) != Some(3) {
            return None;
        }
        let [gx, 0., 0., k] = polynomial(ax, 0, ctx)? else {
            return None;
        };
        let [gy, 0., 0., ky] = polynomial(ay, 2, ctx)? else {
            return None;
        };
        if k != ky || k == 0. || !k.is_finite() {
            return None;
        }
        let (a, b) = binary(constraint, "minus")?;
        for (lhs, rhs) in [(a, b), (b, a)] {
            if squares(lhs, 0) {
                return Some(([gx, gy], k, Some(constant(rhs, ctx)?)));
            }
            // Twice differentiated constraint F = -(v² + g·q)/(k q²).
            if state_slot(rhs) == Some(4) && gx == 0. {
                let (factor, ratio) = binary(lhs, "mult")?;
                let (numerator, denominator) = binary(ratio, "div")?;
                let (speed, gravity) = binary(numerator, "minus")?;
                let [0., g, 0., 0.] = polynomial(gravity, 2, ctx)? else {
                    return None;
                };
                if squares(speed, 1)
                    && squares(denominator, 0)
                    && -g == gy
                    && (constant(factor, ctx)? * k + 1.).abs() < 1e-14
                {
                    return Some(([gx, gy], k, None));
                }
            }
        }
        None
    }

    pub(super) fn detect(
        block: &OdeBlock,
        init: &[Value],
        tol: f64,
        ctx: &Context<'_>,
    ) -> Calc<Option<Self>> {
        let Some((acceleration, coupling, r2)) = Self::recognize(block, ctx) else {
            return Ok(None);
        };
        let x = init[0].real_scalar()?;
        let y = init[2].real_scalar()?;
        let radius = x.hypot(y);
        let vx = init[1].real_scalar()?;
        let vy = init[3].real_scalar()?;
        if radius == 0.
            || !radius.is_finite()
            || r2.is_some_and(|r| r <= 0. || (radius - r.sqrt()).abs() > 1e-10 * radius)
        {
            return Err("Odesolve: начальная точка не лежит на окружности".into());
        }
        if (x * vx + y * vy).abs() > 1e-10 * radius * vx.hypot(vy).max(1.) {
            return Err("Odesolve: начальная скорость должна быть касательной к окружности".into());
        }
        let model = Self {
            radius,
            acceleration,
            coupling,
            tolerance: tol.clamp(1e-13, 1e-10),
        };
        let force = model.force(x, y, (x * vy - y * vx) / radius.powi(2));
        if block.initials[4].is_some()
            && (init[4].real_scalar()? - force).abs() > 1e-9 * force.abs().max(1.)
        {
            return Err(
                "Odesolve: начальная сила не согласована с ускорением на окружности".into(),
            );
        }
        Ok(Some(model))
    }

    fn force(&self, x: f64, y: f64, w: f64) -> f64 {
        -(w * w + (self.acceleration[0] * x + self.acceleration[1] * y) / self.radius.powi(2))
            / self.coupling
    }

    fn step(&self, [q, w]: [f64; 2], h: f64) -> [f64; 2] {
        let accel = |angle: f64| {
            let (s, c) = angle.sin_cos();
            (self.acceleration[1] * c - self.acceleration[0] * s) / self.radius
        };
        let a = accel(q);
        let b = accel(q + h * w / 2.);
        let c = accel(q + h * (w + h * a / 2.) / 2.);
        let d = accel(q + h * (w + h * b / 2.));
        [
            q + h * w + h * h * (a + b + c) / 6.,
            w + h * (a + 2. * b + 2. * c + d) / 6.,
        ]
    }

    pub(super) fn advance(
        &self,
        state: &[Value],
        span: f64,
        ctx: &Context<'_>,
    ) -> Calc<[Value; 5]> {
        let (x, y) = (state[0].number, state[2].number);
        let mut a = [
            y.atan2(x),
            (x * state[3].number - y * state[1].number) / self.radius.powi(2),
        ];
        let mut remaining = span;
        let mut h = span;
        let frequency = (self.acceleration[0].hypot(self.acceleration[1]) / self.radius).sqrt();
        while remaining != 0. {
            ctx.spend(12)?;
            if h == 0. || !h.is_finite() {
                return Err("Odesolve: неразличимый шаг на окружности".into());
            }
            if h.abs() * (frequency + a[1].abs()) > 0.5 {
                h *= 0.5;
                continue;
            }
            let whole = self.step(a, h);
            let halves = self.step(self.step(a, h * 0.5), h * 0.5);
            let err = (whole[0] - halves[0])
                .abs()
                .max((whole[1] - halves[1]).abs() / (1. + halves[1].abs()))
                / 15.;
            if !err.is_finite() || err > self.tolerance {
                h *= 0.5;
                continue;
            }
            a = std::array::from_fn(|i| halves[i] + (halves[i] - whole[i]) / 15.);
            remaining -= h;
            if err < self.tolerance / 64. {
                h *= 2.;
            }
            if h.abs() > remaining.abs() {
                h = remaining;
            }
        }
        let (s, c) = a[0].sin_cos();
        let (x, y) = (self.radius * c, self.radius * s);
        let w = a[1];
        Ok([
            Value::scalar(x)?,
            Value::scalar(-y * w)?,
            Value::scalar(y)?,
            Value::scalar(x * w)?,
            Value::scalar(self.force(x, y, w))?,
        ])
    }

    pub(super) fn table(
        &self,
        start: Value,
        end: Value,
        init: &[Value],
        steps: usize,
        ctx: &Context<'_>,
    ) -> Calc<Arc<Matrix>> {
        let span = end.real_scalar()? - start.real_scalar()?;
        if span == 0. || (steps + 1) * 6 > MAX_CELLS {
            return Err("Odesolve: неверный интервал или размер таблицы окружности".into());
        }
        let mut state = init.to_vec();
        state[4] = self.advance(init, 0., ctx)?[4];
        let mut data = Vec::with_capacity((steps + 1) * 6);
        let mut t = start;
        data.push(t);
        data.extend_from_slice(&state);
        for i in 1..=steps {
            let next = if i == steps {
                end
            } else {
                Value::scalar(start.number + span * (i as f64 / steps as f64))?
            };
            if next.number == t.number {
                return Err("Odesolve: шаг неразличим на сетке".into());
            }
            let advanced = self.advance(&state, next.number - t.number, ctx)?;
            state.copy_from_slice(&advanced);
            data.push(next);
            data.extend_from_slice(&state);
            t = next;
        }
        Ok(Arc::new(Matrix::from_values(steps + 1, 6, data)?))
    }
}
