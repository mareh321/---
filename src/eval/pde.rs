//! Homogeneous Dirichlet problems on a finite interval. The requested grid
//! determines a discrete sine basis in space and knots for modal propagation.
use super::*;
use std::f64::consts::PI;

#[derive(Debug, PartialEq)]
pub(crate) struct PdeBlock {
    pub axes: [String; 2],
    pub bounds: [Expr; 4],
    pub grid: [Expr; 2],
    pub diffusion: Expr,
    pub drift: Expr,
    pub initial: Vec<Expr>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct PdeSolution {
    bounds: [f64; 4],
    wave: bool,
    tilt: f64,
    rates: Vec<f64>,
    knots: Vec<Vec<[f64; 2]>>,
}

fn propagate(wave: bool, [u, v]: [f64; 2], rate: f64, dt: f64) -> [f64; 2] {
    if dt == 0. {
        [u, v]
    } else if wave {
        let (s, c) = (rate * dt).sin_cos();
        [c * u + (s / rate) * v, c * v - (s * rate) * u]
    } else {
        [u * (-rate * dt).exp(), 0.]
    }
}

impl PdeBlock {
    pub(super) fn shift_refs(&mut self, offset: usize) {
        for expr in self
            .bounds
            .iter_mut()
            .chain(&mut self.grid)
            .chain(&mut self.initial)
            .chain([&mut self.diffusion, &mut self.drift])
        {
            expr.shift_refs(offset);
        }
    }

    pub(super) fn evaluate(&self, ctx: &Context<'_>) -> Calc<CachedValue> {
        let real = |expr: &Expr| expr.evaluate(ctx)?.scalar()?.real_scalar();
        let size = |expr: &Expr, min: usize| -> Calc<usize> {
            let n = real(expr)?;
            if n.fract() != 0. || n < min as f64 || n > MAX_CELLS as f64 {
                return Err(format!(
                    "Pdesolve: размер сетки должен быть целым от {min} до {MAX_CELLS}"
                ));
            }
            Ok(n as usize)
        };
        let nx = size(&self.grid[0], 3)?;
        let nt = size(&self.grid[1], 1)?;
        let wave = self.initial.len() == 2;
        let cells = nx * (nt + 1);
        if cells > MAX_CELLS / if wave { 4 } else { 1 } {
            return Err("Pdesolve: слишком большая сетка".into());
        }
        let [a, b, t0, t1] = &self.bounds;
        let (a, b, t0, t1) = (real(a)?, real(b)?, real(t0)?, real(t1)?);
        let width = b - a;
        let duration = t1 - t0;
        for (start, end, step) in [
            (a, b, width / (nx - 1) as f64),
            (t0, t1, duration / nt as f64),
        ] {
            if step <= 0. || !step.is_finite() || start + step == start || end - step == end {
                return Err("Pdesolve: нужны возрастающие границы с различимым шагом".into());
            }
        }
        let d = real(&self.diffusion)?;
        let drift = real(&self.drift)?;
        if d <= 0. || (wave && drift != 0.) || !(1..=2).contains(&self.initial.len()) {
            return Err("Pdesolve: требуется положительная диффузия или квадрат скорости волны без переноса".into());
        }
        // u=exp(tilt*(x-a))*y removes the first derivative. Do not amplify
        // rounding errors by an arbitrarily large exponential at the far end.
        let tilt = -0.5 * (drift / d);
        if !tilt.is_finite() || tilt.abs() * width > 16. {
            return Err("Pdesolve: слишком сильный перенос для устойчивого разложения".into());
        }
        ctx.spend(nx * nx + cells * 2)?;
        let mut initial = vec![[0.; 2]; nx];
        for (slot, expression) in self.initial.iter().enumerate() {
            let mut scale = 0_f64;
            for (i, pair) in initial.iter_mut().enumerate() {
                let x = if i == nx - 1 {
                    b
                } else {
                    a + width * (i as f64 / (nx - 1) as f64)
                };
                let value = expression
                    .evaluate(&Context {
                        params: &[Value::scalar(x)?.into()],
                        ..*ctx
                    })?
                    .scalar()?
                    .real_scalar()?;
                scale = scale.max(value.abs());
                pair[slot] = value;
            }
            if initial[0][slot].abs().max(initial[nx - 1][slot].abs()) > 1e-10 * scale.max(1.) {
                return Err(
                    "Pdesolve: начальные данные не согласованы с нулевыми краевыми условиями"
                        .into(),
                );
            }
        }
        let mut rates = Vec::with_capacity(nx - 2);
        let mut amplitudes = Vec::with_capacity(nx - 2);
        for n in 1..nx - 1 {
            let k = n as f64 * PI / width;
            let rate = if wave {
                d.sqrt() * k
            } else {
                d * (k * k + tilt * tilt)
            };
            if !rate.is_finite() || rate <= 0. || !(rate * duration).is_finite() {
                return Err("Pdesolve: параметры вне численного диапазона".into());
            }
            rates.push(rate);
            let mut coeff = [0.; 2];
            for (j, pair) in initial.iter().enumerate().take(nx - 1).skip(1) {
                let dx = width * (j as f64 / (nx - 1) as f64);
                let weight = 2. / (nx - 1) as f64 * (k * dx).sin() * (-tilt * dx).exp();
                coeff[0] += weight * pair[0];
                coeff[1] += weight * pair[1];
            }
            amplitudes.push(coeff);
        }
        let mut knots = Vec::with_capacity(nt + 1);
        for i in 0..=nt {
            let dt = duration * (i as f64 / nt as f64);
            let row = amplitudes
                .iter()
                .zip(&rates)
                .map(|(&uv, &rate)| propagate(wave, uv, rate, dt))
                .collect::<Vec<_>>();
            if row.iter().flatten().any(|v| !v.is_finite()) {
                return Err("Pdesolve: переполнение при расчёте мод".into());
            }
            knots.push(row);
        }
        let solution = Arc::new(PdeSolution {
            bounds: [a, b, t0, t1],
            wave,
            tilt,
            rates,
            knots,
        });
        let outputs = (0..self.initial.len())
            .map(|slot| {
                Datum::Function(Arc::new(Function {
                    params: self.axes.to_vec(),
                    body: Expr::PdeSample(solution.clone(), slot),
                }))
            })
            .collect::<Vec<_>>();
        let datum = if wave {
            ctx.spend(cells * (nx - 2))?;
            let mut table = Vec::with_capacity(cells * 4);
            for (i, row) in solution.knots.iter().enumerate() {
                let t = if i == nt {
                    t1
                } else {
                    t0 + duration * (i as f64 / nt as f64)
                };
                for j in 0..nx {
                    let x = if j == nx - 1 {
                        b
                    } else {
                        a + width * (j as f64 / (nx - 1) as f64)
                    };
                    let [w, v] = solution.at(x, row, 0.);
                    for value in [x, t, w, v] {
                        table.push(Value::scalar(value)?);
                    }
                }
            }
            Datum::Matrix(Arc::new(Matrix::from_values(cells, 4, table)?))
        } else {
            outputs[0].clone()
        };
        Ok(CachedValue {
            datum,
            solver_error: None,
            outputs,
        })
    }
}

impl PdeSolution {
    fn at(&self, x: f64, row: &[[f64; 2]], dt: f64) -> [f64; 2] {
        let [a, b, _, _] = self.bounds;
        if x == a || x == b {
            return [0.; 2];
        }
        let phase = PI * ((x - a) / (b - a));
        let factor = (self.tilt * (x - a)).exp();
        let mut sum = [0.; 2];
        for (i, (&state, &rate)) in row.iter().zip(&self.rates).enumerate() {
            let [u, v] = propagate(self.wave, state, rate, dt);
            let basis = (phase * (i + 1) as f64).sin();
            sum[0] += u * basis;
            sum[1] += v * basis;
        }
        [sum[0] * factor, sum[1] * factor]
    }

    pub(super) fn sample(&self, slot: usize, ctx: &Context<'_>) -> Calc<Datum> {
        let [x, t] = ctx.params else {
            return Err("Pdesolve: укажите координату и время".into());
        };
        let (x, t) = (x.scalar()?.real_scalar()?, t.scalar()?.real_scalar()?);
        let [a, b, t0, t1] = self.bounds;
        if !(a..=b).contains(&x) || !(t0..=t1).contains(&t) || slot > usize::from(self.wave) {
            return Err("Pdesolve: запрос за пределами области решения".into());
        }
        ctx.spend(self.rates.len())?;
        let nt = self.knots.len() - 1;
        let i = (((t - t0) / (t1 - t0) * nt as f64).floor() as usize).min(nt);
        let start = if i == nt {
            t1
        } else {
            t0 + (t1 - t0) * (i as f64 / nt as f64)
        };
        let result = self.at(x, &self.knots[i], (t - start).max(0.));
        Ok(Value::scalar(result[slot])?.into())
    }
}
