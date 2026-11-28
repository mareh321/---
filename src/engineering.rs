use crate::value::{Calc, Value};
use num_complex::Complex64;
use std::f64::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

/// Error function erf(x) via Abramowitz & Stegun 7.1.26 (max error < 1.5e-7).
pub fn erf_f64(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let poly = (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
        + 0.254829592)
        * t;
    sign * (1.0 - poly * (-ax * ax).exp())
}

pub fn erfc_f64(x: f64) -> f64 {
    1.0 - erf_f64(x)
}

pub fn dnorm(x: f64, mu: f64, sigma: f64) -> Calc<f64> {
    if sigma <= 0.0 || !sigma.is_finite() {
        return Err("dnorm: стандартное отклонение sigma должно быть > 0".into());
    }
    let z = (x - mu) / sigma;
    Ok((-0.5 * z * z).exp() / (sigma * (2.0 * PI).sqrt()))
}

pub fn pnorm(x: f64, mu: f64, sigma: f64) -> Calc<f64> {
    if sigma <= 0.0 || !sigma.is_finite() {
        return Err("pnorm: стандартное отклонение sigma должно быть > 0".into());
    }
    let z = (x - mu) / (sigma * SQRT_2);
    Ok(0.5 * (1.0 + erf_f64(z)))
}

/// Inverse standard normal CDF (Peter Acklam's rational approximation, accuracy ~1e-9).
pub fn qnorm(p: f64, mu: f64, sigma: f64) -> Calc<f64> {
    if !(0.0 < p && p < 1.0) {
        return Err("qnorm: вероятность p должна лежать строго в интервале (0, 1)".into());
    }
    if sigma <= 0.0 || !sigma.is_finite() {
        return Err("qnorm: стандартное отклонение sigma должно быть > 0".into());
    }
    const A: [f64; 6] = [
        -3.969683028665376e+01,
        2.209460984245205e+02,
        -2.759285104469687e+02,
        1.383577518672690e+02,
        -3.066479806614716e+01,
        2.506628277459239e+00,
    ];
    const B: [f64; 5] = [
        -5.447609879822406e+01,
        1.615858368580409e+02,
        -1.556989798598866e+02,
        6.680131188771972e+01,
        -1.328068155288572e+01,
    ];
    const C: [f64; 6] = [
        -7.784894002430293e-03,
        -3.223964580411365e-01,
        -2.400758277161838e+00,
        -2.549732539343734e+00,
        4.374664141464968e+00,
        2.938163982698783e+00,
    ];
    const D: [f64; 4] = [
        7.784695709041462e-03,
        3.224671290700398e-01,
        2.445134137142996e+00,
        3.754408661907416e+00,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    let z = if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    // One Halley/Newton refinement step for high precision
    let err = 0.5 * erfc_f64(-z * FRAC_1_SQRT_2) - p;
    let z = z - err * (2.0 * PI).sqrt() * (0.5 * z * z).exp();
    Ok(mu + sigma * z)
}

/// A DFT with the negative forward exponent and normalization on the inverse.
pub fn fft_complex(input: &[Complex64], inverse: bool) -> Calc<Vec<Complex64>> {
    let mut out = dft(input, inverse)?;
    if inverse {
        let scale = (input.len() as f64).recip();
        out.iter_mut().for_each(|bin| *bin *= scale);
    }
    Ok(out)
}

/// Cooley-Tukey radix-2 FFT, or a bounded direct DFT for other lengths.
fn dft(input: &[Complex64], positive_sign: bool) -> Calc<Vec<Complex64>> {
    let n = input.len();
    if n == 0 {
        return Err("преобразование Фурье требует непустой массив".into());
    }
    if !n.is_power_of_two() && n > 4096 {
        return Err(
            "преобразование Фурье: длина оси, не равная степени двойки, ограничена 4096".into(),
        );
    }
    let sign = if positive_sign { 1.0 } else { -1.0 };
    let out = if n.is_power_of_two() {
        let mut a = input.to_vec();
        // Bit-reversal permutation
        let mut j = 0usize;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j ^= bit;
            if i < j {
                a.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let ang = sign * 2.0 * PI / (len as f64);
            let wlen = Complex64::new(ang.cos(), ang.sin());
            let mut i = 0;
            while i < n {
                let mut w = Complex64::new(1.0, 0.0);
                for k in 0..(len / 2) {
                    let u = a[i + k];
                    let v = a[i + k + len / 2] * w;
                    a[i + k] = u + v;
                    a[i + k + len / 2] = u - v;
                    w *= wlen;
                }
                i += len;
            }
            len <<= 1;
        }
        a
    } else {
        let mut a = vec![Complex64::new(0.0, 0.0); n];
        for (k, slot) in a.iter_mut().enumerate() {
            let mut acc = Complex64::new(0.0, 0.0);
            for (m, &x) in input.iter().enumerate() {
                let ang = sign * 2.0 * PI * ((k * m) % n) as f64 / n as f64;
                acc += x * Complex64::from_polar(1., ang);
            }
            *slot = acc;
        }
        a
    };
    Ok(out)
}

fn dft_matrix(
    input: &[Complex64],
    rows: usize,
    cols: usize,
    positive_sign: bool,
) -> Calc<Vec<Complex64>> {
    if rows == 1 || cols == 1 {
        return dft(input, positive_sign);
    }
    let mut out = Vec::with_capacity(input.len());
    for row in input.chunks_exact(cols) {
        out.extend(dft(row, positive_sign)?);
    }
    let mut column = Vec::with_capacity(rows);
    for col in 0..cols {
        column.extend(out[col..].iter().step_by(cols).copied());
        for (value, bin) in out[col..]
            .iter_mut()
            .step_by(cols)
            .zip(dft(&column, positive_sign)?)
        {
            *value = bin;
        }
        column.clear();
    }
    Ok(out)
}

pub(crate) fn worksheet_fft(
    name: &str,
    input: &[Complex64],
    rows: usize,
    cols: usize,
) -> Calc<(usize, usize, Vec<Complex64>)> {
    if input.is_empty() || rows.checked_mul(cols) != Some(input.len()) {
        return Err(format!("{name} требует непустой числовой массив"));
    }
    let real = matches!(name, "fft" | "FFT" | "ifft" | "IFFT");
    let inverse = matches!(name, "ifft" | "IFFT" | "icfft" | "ICFFT");
    let uppercase = matches!(name, "FFT" | "IFFT" | "CFFT" | "ICFFT");
    let positive_sign = inverse == uppercase;
    let (output_rows, output_cols, size, mut output) = if real {
        if cols != 1 {
            return Err(format!("{name} требует вектор-столбец"));
        }
        if inverse {
            let intervals = rows - 1;
            if intervals < 4 || !intervals.is_power_of_two() {
                return Err(format!(
                    "{name}: длина спектра должна быть 1 + 2^k (k >= 2)"
                ));
            }
            let size = intervals * 2;
            if size > crate::eval::MAX_CELLS {
                return Err(format!(
                    "{name}: результат превышает допустимый размер массива"
                ));
            }
            let mut spectrum = Vec::with_capacity(size);
            spectrum.extend_from_slice(input);
            // Both real inverse variants ignore imaginary DC and Nyquist components.
            spectrum[0].im = 0.;
            spectrum[intervals].im = 0.;
            spectrum.extend(input[1..intervals].iter().rev().map(Complex64::conj));
            (size, 1, size, dft(&spectrum, positive_sign)?)
        } else {
            if rows < 8 || !rows.is_power_of_two() {
                return Err(format!(
                    "{name}: длина вектора должна быть степенью двойки и не меньше 8"
                ));
            }
            if input.iter().any(|value| value.im != 0.) {
                return Err(format!("{name} требует действительные значения"));
            }
            (1 + rows / 2, 1, rows, dft(input, positive_sign)?)
        }
    } else {
        (
            rows,
            cols,
            input.len(),
            dft_matrix(input, rows, cols, positive_sign)?,
        )
    };
    let scale = match (uppercase, inverse) {
        (false, _) => (size as f64).sqrt().recip(),
        (true, false) => (size as f64).recip(),
        (true, true) => 1.,
    };
    output.truncate(output_rows * output_cols);
    for bin in &mut output {
        *bin *= scale;
        if real && inverse {
            bin.im = 0.;
        }
    }
    if real && !inverse {
        output[0].im = 0.;
        output[output_rows - 1].im = 0.;
    }
    Ok((output_rows, output_cols, output))
}

/// Householder QR decomposition for m x n real matrix (m >= n). Returns (Q (m x m), R (m x n)).
pub fn qr_decompose(rows: usize, cols: usize, a_in: &[f64]) -> Calc<(Vec<f64>, Vec<f64>)> {
    if rows == 0 || cols == 0 || rows < cols || rows > 64 || cols > 64 {
        return Err("qr требует матрицу m×n (m >= n, до 64×64)".into());
    }
    let mut r = a_in.to_vec();
    let mut q = vec![0.0; rows * rows];
    for i in 0..rows {
        q[i * rows + i] = 1.0;
    }
    for k in 0..cols.min(rows.saturating_sub(1)) {
        let mut norm_sq = 0.0;
        for i in k..rows {
            norm_sq += r[i * cols + k].powi(2);
        }
        let norm = norm_sq.sqrt();
        if norm < 1e-15 {
            continue;
        }
        let alpha = if r[k * cols + k] >= 0.0 { -norm } else { norm };
        let mut v = vec![0.0; rows - k];
        v[0] = r[k * cols + k] - alpha;
        for i in (k + 1)..rows {
            v[i - k] = r[i * cols + k];
        }
        let v_norm_sq: f64 = v.iter().map(|x| x * x).sum();
        if v_norm_sq < 1e-30 {
            continue;
        }
        let beta = 2.0 / v_norm_sq;
        // Apply H to R from left
        for j in k..cols {
            let mut dot = 0.0;
            for i in k..rows {
                dot += v[i - k] * r[i * cols + j];
            }
            for i in k..rows {
                r[i * cols + j] -= beta * dot * v[i - k];
            }
        }
        // Apply H to Q from right: Q <- Q * H
        for i in 0..rows {
            let mut dot = 0.0;
            for j in k..rows {
                dot += q[i * rows + j] * v[j - k];
            }
            for j in k..rows {
                q[i * rows + j] -= beta * dot * v[j - k];
            }
        }
    }
    for val in &mut r {
        if val.abs() < 1e-13 {
            *val = 0.0;
        }
    }
    Ok((q, r))
}

/// Matrix rank via Gaussian elimination with partial pivoting.
pub fn matrix_rank(rows: usize, cols: usize, a_in: &[f64]) -> usize {
    let mut a = a_in.to_vec();
    let max_val = a.iter().map(|v| v.abs()).fold(0.0f64, f64::max);
    let tol = 1e-11 * max_val.max(1.0);
    let mut rank = 0;
    let mut row = 0;
    for col in 0..cols {
        if row >= rows {
            break;
        }
        let mut pivot = row;
        let mut best = a[row * cols + col].abs();
        for r in (row + 1)..rows {
            if a[r * cols + col].abs() > best {
                best = a[r * cols + col].abs();
                pivot = r;
            }
        }
        if best <= tol {
            continue;
        }
        if pivot != row {
            for c in col..cols {
                a.swap(row * cols + c, pivot * cols + c);
            }
        }
        let diag = a[row * cols + col];
        for r in (row + 1)..rows {
            let factor = a[r * cols + col] / diag;
            for c in (col + 1)..cols {
                a[r * cols + c] -= factor * a[row * cols + c];
            }
        }
        rank += 1;
        row += 1;
    }
    rank
}

/// Eigenvalues of a real square matrix (up to 32x32) via shifted QR iteration + 2x2 Schur blocks.
pub fn eigenvals_real(n: usize, a_in: &[f64]) -> Calc<Vec<Complex64>> {
    if n == 0 || n > 32 {
        return Err("eigenvals поддерживает квадратные матрицы от 1×1 до 32×32".into());
    }
    let mut h = a_in.to_vec();
    // 1. Reduce to upper Hessenberg via Householder reflections
    for k in 0..n.saturating_sub(2) {
        let m = n - k - 1;
        let mut x = vec![0.0; m];
        for i in 0..m {
            x[i] = h[(k + 1 + i) * n + k];
        }
        let norm = x.iter().map(|v| v * v).sum::<f64>().sqrt();
        if norm < 1e-15 {
            continue;
        }
        let alpha = if x[0] >= 0.0 { -norm } else { norm };
        x[0] -= alpha;
        let v_sq: f64 = x.iter().map(|v| v * v).sum();
        if v_sq < 1e-30 {
            continue;
        }
        let beta = 2.0 / v_sq;
        // Left multiply
        for j in k..n {
            let mut dot = 0.0;
            for i in 0..m {
                dot += x[i] * h[(k + 1 + i) * n + j];
            }
            for i in 0..m {
                h[(k + 1 + i) * n + j] -= beta * dot * x[i];
            }
        }
        // Right multiply
        for i in 0..n {
            let mut dot = 0.0;
            for j in 0..m {
                dot += h[i * n + (k + 1 + j)] * x[j];
            }
            for j in 0..m {
                h[i * n + (k + 1 + j)] -= beta * dot * x[j];
            }
        }
    }

    // 2. Shifted QR iteration on active submatrix [0..m]
    let mut eigs = Vec::with_capacity(n);
    let mut m = n;
    let mut iter = 0usize;
    let max_iter = 400 * n;
    while m > 0 {
        if m == 1 {
            eigs.push(Complex64::new(h[0], 0.0));
            break;
        }
        iter += 1;
        if iter > max_iter {
            // Extract remaining diagonal/2x2 blocks
            let mut i = 0;
            while i < m {
                if i + 1 < m && h[(i + 1) * n + i].abs() > 1e-9 {
                    let (e1, e2) = eig_2x2(
                        h[i * n + i],
                        h[i * n + i + 1],
                        h[(i + 1) * n + i],
                        h[(i + 1) * n + i + 1],
                    );
                    eigs.push(e1);
                    eigs.push(e2);
                    i += 2;
                } else {
                    eigs.push(Complex64::new(h[i * n + i], 0.0));
                    i += 1;
                }
            }
            break;
        }

        let scale = h[(m - 1) * n + (m - 1)]
            .abs()
            .max(h[(m - 2) * n + (m - 2)].abs())
            .max(1.0);
        if h[(m - 1) * n + (m - 2)].abs() <= 1e-12 * scale {
            eigs.push(Complex64::new(h[(m - 1) * n + (m - 1)], 0.0));
            m -= 1;
            continue;
        }
        if m == 2
            || h[(m - 2) * n + (m - 3)].abs()
                <= 1e-12
                    * (h[(m - 2) * n + (m - 2)].abs() + h[(m - 3) * n + (m - 3)].abs()).max(1.0)
        {
            let (e1, e2) = eig_2x2(
                h[(m - 2) * n + (m - 2)],
                h[(m - 2) * n + (m - 1)],
                h[(m - 1) * n + (m - 2)],
                h[(m - 1) * n + (m - 1)],
            );
            if e1.im.abs() > 1e-12 || m == 2 {
                eigs.push(e1);
                eigs.push(e2);
                m -= 2;
                continue;
            }
        }

        // Wilkinson shift from bottom-right 2x2
        let a = h[(m - 2) * n + (m - 2)];
        let b = h[(m - 2) * n + (m - 1)];
        let c = h[(m - 1) * n + (m - 2)];
        let d = h[(m - 1) * n + (m - 1)];
        let tr = a + d;
        let det = a * d - b * c;
        let disc = tr * tr - 4.0 * det;
        let mu = if disc >= 0.0 {
            let s = disc.sqrt();
            let l1 = 0.5 * (tr + s);
            let l2 = 0.5 * (tr - s);
            if (l1 - d).abs() < (l2 - d).abs() {
                l1
            } else {
                l2
            }
        } else if iter % 15 == 0 {
            // Exceptional shift to break symmetry
            d + 0.75 * (c.abs() + b.abs())
        } else {
            d
        };

        // Shifted QR step on top-left m x m via Givens rotations
        for i in 0..m {
            h[i * n + i] -= mu;
        }
        let mut cs = Vec::with_capacity(m - 1);
        let mut sn = Vec::with_capacity(m - 1);
        for i in 0..(m - 1) {
            let x = h[i * n + i];
            let y = h[(i + 1) * n + i];
            let r = x.hypot(y);
            let (c_g, s_g) = if r < 1e-15 {
                (1.0, 0.0)
            } else {
                (x / r, y / r)
            };
            cs.push(c_g);
            sn.push(s_g);
            for j in i..m {
                let t1 = c_g * h[i * n + j] + s_g * h[(i + 1) * n + j];
                let t2 = -s_g * h[i * n + j] + c_g * h[(i + 1) * n + j];
                h[i * n + j] = t1;
                h[(i + 1) * n + j] = t2;
            }
        }
        for i in 0..(m - 1) {
            let c_g = cs[i];
            let s_g = sn[i];
            let row_lim = (i + 2).min(m);
            for r in 0..row_lim {
                let t1 = c_g * h[r * n + i] + s_g * h[r * n + (i + 1)];
                let t2 = -s_g * h[r * n + i] + c_g * h[r * n + (i + 1)];
                h[r * n + i] = t1;
                h[r * n + (i + 1)] = t2;
            }
        }
        for i in 0..m {
            h[i * n + i] += mu;
        }
    }

    for z in &mut eigs {
        if z.im.abs() < 1e-11 * z.re.abs().max(1.0) {
            z.im = 0.0;
        }
        if z.re.abs() < 1e-12 && z.im == 0.0 {
            z.re = 0.0;
        }
    }
    eigs.sort_by(|a, b| b.re.total_cmp(&a.re).then(a.im.total_cmp(&b.im)));
    Ok(eigs)
}

fn eig_2x2(a: f64, b: f64, c: f64, d: f64) -> (Complex64, Complex64) {
    let tr = a + d;
    let det = a * d - b * c;
    let disc = tr * tr - 4.0 * det;
    if disc >= 0.0 {
        let s = disc.sqrt();
        (
            Complex64::new(0.5 * (tr + s), 0.0),
            Complex64::new(0.5 * (tr - s), 0.0),
        )
    } else {
        let s = (-disc).sqrt();
        (
            Complex64::new(0.5 * tr, 0.5 * s),
            Complex64::new(0.5 * tr, -0.5 * s),
        )
    }
}

/// Natural cubic spline second derivatives `y2` for strictly increasing `vx` and matching `vy`.
pub fn cspline_second_derivs(vx: &[f64], vy: &[f64]) -> Calc<Vec<f64>> {
    let n = vx.len();
    if n < 3 || vy.len() != n {
        return Err("cspline требует два вектора одинаковой длины (не менее 3 точек)".into());
    }
    for w in vx.windows(2) {
        if w[1] <= w[0] {
            return Err("cspline: вектор X должен строго возрастать".into());
        }
    }
    let mut y2 = vec![0.0; n];
    let mut u = vec![0.0; n - 1];
    for i in 1..(n - 1) {
        let sig = (vx[i] - vx[i - 1]) / (vx[i + 1] - vx[i - 1]);
        let p = sig * y2[i - 1] + 2.0;
        y2[i] = (sig - 1.0) / p;
        let dd =
            (vy[i + 1] - vy[i]) / (vx[i + 1] - vx[i]) - (vy[i] - vy[i - 1]) / (vx[i] - vx[i - 1]);
        u[i] = (6.0 * dd / (vx[i + 1] - vx[i - 1]) - sig * u[i - 1]) / p;
    }
    for k in (0..(n - 1)).rev() {
        y2[k] = y2[k] * y2[k + 1] + u[k];
    }
    Ok(y2)
}

pub fn eval_cspline(vs: &[f64], vx: &[f64], vy: &[f64], x: f64) -> Calc<f64> {
    let n = vx.len();
    if n < 3 || vy.len() != n || vs.len() != n {
        return Err(
            "interp: длины векторов сплайна vs, vx, vy должны совпадать (не менее 3)".into(),
        );
    }
    for w in vx.windows(2) {
        if w[1] <= w[0] {
            return Err("interp: вектор X должен строго возрастать".into());
        }
    }
    let seg = if x <= vx[0] {
        0
    } else if x >= vx[n - 1] {
        n - 2
    } else {
        let mut lo = 0;
        let mut hi = n - 1;
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if vx[mid] > x {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        lo
    };
    let h = vx[seg + 1] - vx[seg];
    let a = (vx[seg + 1] - x) / h;
    let b = (x - vx[seg]) / h;
    Ok(a * vy[seg]
        + b * vy[seg + 1]
        + ((a * a * a - a) * vs[seg] + (b * b * b - b) * vs[seg + 1]) * (h * h) / 6.0)
}

fn polynomial_term_count(variables: usize, degree: usize, limit: usize) -> Calc<usize> {
    if variables == 0 || degree == 0 || limit == 0 {
        return Err("regress: требуются переменные, данные и положительная степень".into());
    }
    let smaller = variables.min(degree);
    let larger = variables.max(degree);
    let mut count = 1_usize;
    for i in 1..=smaller {
        count = count
            .checked_mul(larger.checked_add(i).ok_or("слишком большая степень")?)
            .ok_or("слишком много коэффициентов регрессии")?
            / i;
        if count > limit {
            return Err("regress: число коэффициентов превышает число наблюдений".into());
        }
    }
    Ok(count)
}

fn polynomial_terms(variables: usize, degree: usize) -> Vec<Vec<u32>> {
    fn generate(terms: &mut Vec<Vec<u32>>, exponents: &mut [u32], vars: usize, degree: usize) {
        // Mathcad QuickSheet COrder lists the last-variable terms first.
        if vars == 1 {
            for power in 0..=degree {
                exponents[0] = power as u32;
                terms.push(exponents.to_vec());
            }
            exponents[0] = 0;
        } else if degree == 1 {
            for i in 0..vars {
                exponents[i] += 1;
                terms.push(exponents.to_vec());
                exponents[i] -= 1;
            }
            terms.push(exponents.to_vec());
        } else {
            exponents[vars - 1] += 1;
            generate(terms, exponents, vars, degree - 1);
            exponents[vars - 1] -= 1;
            generate(terms, exponents, vars - 1, degree);
        }
    }
    let mut terms = Vec::new();
    generate(&mut terms, &mut vec![0; variables], variables, degree);
    terms
}

fn monomial(point: &[f64], powers: &[u32]) -> f64 {
    point
        .iter()
        .zip(powers)
        .map(|(&x, &power)| x.powi(power as i32))
        .product()
}

fn regression_qr(mut columns: Vec<Vec<f64>>, mut y: Vec<f64>) -> Calc<Vec<f64>> {
    let n = y.len();
    let threshold = f64::EPSILON * n as f64 * (n as f64).sqrt();
    for j in 0..columns.len() {
        let (_, tail) = columns.split_at_mut(j);
        let (current, following) = tail.split_first_mut().expect("current column");
        let diagonal = current[j];
        let norm = current[j..].iter().map(|x| x * x).sum::<f64>().sqrt();
        if norm <= threshold {
            return Err("regress: данные не определяют все коэффициенты полинома".into());
        }
        let alpha = -norm.copysign(diagonal);
        current[j] -= alpha;
        let reflector = &current[j..];
        let reflector_norm = reflector.iter().map(|v| v * v).sum::<f64>();
        let reflect = |column: &mut [f64]| {
            let projection = 2.
                * reflector
                    .iter()
                    .zip(&column[j..])
                    .map(|(a, b)| a * b)
                    .sum::<f64>()
                / reflector_norm;
            for (entry, v) in column[j..].iter_mut().zip(reflector) {
                *entry -= projection * v;
            }
        };
        for column in following {
            reflect(column);
        }
        reflect(&mut y);
        current[j] = alpha;
    }
    let mut coeffs = vec![0.; columns.len()];
    for i in (0..columns.len()).rev() {
        let upper = ((i + 1)..columns.len()).map(|j| columns[j][i] * coeffs[j]);
        coeffs[i] = (y[i] - upper.sum::<f64>()) / columns[i][i];
    }
    Ok(coeffs)
}

fn fit_regression_columns(columns: Vec<Vec<f64>>, y: Vec<f64>) -> Calc<Vec<f64>> {
    let mut unique = Vec::new();
    let mut groups: Vec<usize> = Vec::new();
    let mut counts = Vec::new();
    for column in columns {
        if let Some(i) = unique.iter().position(|existing| existing == &column) {
            groups.push(i);
            counts[i] += 1;
        } else {
            groups.push(unique.len());
            unique.push(column);
            counts.push(1);
        }
    }
    let coefficients = regression_qr(unique, y)?;
    // Identical columns share the fitted weight equally.
    Ok(groups
        .into_iter()
        .map(|i| coefficients[i] / f64::from(counts[i]))
        .collect())
}

/// Least-squares coefficients in Mathcad's monomial order, without the three-field header.
pub(crate) fn regress_surface(
    xs: &[f64],
    ys: &[f64],
    variables: usize,
    degree: usize,
) -> Calc<Vec<f64>> {
    let n = ys.len();
    if n.checked_mul(variables) != Some(xs.len()) {
        return Err("regress: число строк X должно совпадать с длиной Y".into());
    }
    let count = polynomial_term_count(variables, degree, n)?;
    if variables == 1 {
        let mut distinct = xs.to_vec();
        distinct.sort_unstable_by(f64::total_cmp);
        distinct.dedup();
        if distinct.len() == 1 {
            let mut coefficients = vec![0.; count];
            coefficients[0] = ys.iter().map(|y| y / n as f64).sum();
            return Ok(coefficients);
        }
        if distinct.len() < count {
            // Keep all observations in the fit, but drop powers the samples cannot distinguish.
            let mut coefficients = regress_surface(xs, ys, 1, distinct.len() - 1)?;
            coefficients.resize(count, 0.);
            return Ok(coefficients);
        }
    }
    if count
        .checked_mul(count)
        .and_then(|square| square.checked_mul(n))
        .is_none_or(|work| work > 40_000_000)
    {
        return Err("regress: слишком большая задача для плотной полиномиальной регрессии".into());
    }
    let terms = polynomial_terms(variables, degree);
    let (center, scale): (Vec<_>, Vec<_>) = (0..variables)
        .map(|j| {
            let (min, max) = xs[j..]
                .iter()
                .step_by(variables)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| {
                    (a.min(x), b.max(x))
                });
            let center = f64::midpoint(min, max);
            let scale = (max - center).max(center - min);
            (center, if scale == 0. { 1. } else { scale })
        })
        .unzip();
    let scaled: Vec<f64> = xs
        .chunks_exact(variables)
        .flat_map(|row| {
            row.iter()
                .enumerate()
                .map(|(i, x)| (x - center[i]) / scale[i])
        })
        .collect();
    let columns = terms
        .iter()
        .map(|powers| {
            scaled
                .chunks_exact(variables)
                .map(|row| monomial(row, powers))
                .collect()
        })
        .collect();
    let y_scale = ys.iter().fold(1_f64, |a, y| a.max(y.abs()));
    let mut coeffs = fit_regression_columns(columns, ys.iter().map(|y| y / y_scale).collect())?;
    // Substitute (x−center)/scale into the fitted polynomial one variable at a time.
    let index: std::collections::HashMap<_, _> = terms
        .iter()
        .cloned()
        .enumerate()
        .map(|(i, powers)| (powers, i))
        .collect();
    for axis in 0..variables {
        let mut transformed = vec![0.; count];
        for (powers, &coefficient) in terms.iter().zip(&coeffs) {
            let mut key = powers.clone();
            let power = key[axis];
            let x_coefficient = scale[axis].recip();
            let constant = -center[axis] / scale[axis];
            let mut choose = 1.;
            for exponent in 0..=power {
                key[axis] = exponent;
                let factor = choose
                    * x_coefficient.powi(exponent as i32)
                    * constant.powi((power - exponent) as i32);
                transformed[index[&key]] += coefficient * factor;
                choose *= (power - exponent) as f64 / (exponent + 1) as f64;
            }
        }
        coeffs = transformed;
    }
    coeffs.iter_mut().for_each(|x| *x *= y_scale);
    if coeffs.iter().any(|x| !x.is_finite()) {
        return Err("regress: коэффициенты выходят за числовой диапазон".into());
    }
    Ok(coeffs)
}

pub fn poly_regress(vx: &[f64], vy: &[f64], degree: usize) -> Calc<Vec<f64>> {
    regress_surface(vx, vy, 1, degree)
}

pub(crate) fn eval_polynomial(coeffs: &[f64], point: &[f64], degree: usize) -> Calc<f64> {
    if polynomial_term_count(point.len(), degree, coeffs.len())? != coeffs.len() {
        return Err("interp: неверное число коэффициентов полинома".into());
    }
    if point.len() == 1 {
        return Ok(coeffs
            .iter()
            .rev()
            .fold(0_f64, |y, c| y.mul_add(point[0], *c)));
    }
    if degree == 1 {
        let (constant, slopes) = coeffs.split_last().ok_or("interp: нет коэффициентов")?;
        return Ok(slopes
            .iter()
            .zip(point)
            .fold(*constant, |y, (slope, x)| slope.mul_add(*x, y)));
    }
    if point
        .len()
        .checked_mul(coeffs.len())
        .is_none_or(|work| work > 4_000_000)
    {
        return Err("interp: слишком много членов полинома".into());
    }
    Ok(polynomial_terms(point.len(), degree)
        .iter()
        .zip(coeffs)
        .map(|(powers, c)| c * monomial(point, powers))
        .sum())
}

/// Temperature affine conversions: Celsius/Fahrenheit <-> Kelvin Value.
pub fn celsius_to_kelvin(t_c: f64) -> Calc<Value> {
    let k = Value::constant("K").ok_or("нет единицы K")?;
    k.multiply_number(t_c + 273.15)
}

pub fn fahrenheit_to_kelvin(t_f: f64) -> Calc<Value> {
    let k = Value::constant("K").ok_or("нет единицы K")?;
    k.multiply_number((t_f - 32.0) * (5.0 / 9.0) + 273.15)
}

pub fn kelvin_to_celsius(temp: Value) -> Calc<Value> {
    let k = Value::constant("K").ok_or("нет единицы K")?;
    let val_k = temp.in_units(k)?.real_scalar()?;
    Value::scalar(val_k - 273.15)
}

pub fn kelvin_to_fahrenheit(temp: Value) -> Calc<Value> {
    let k = Value::constant("K").ok_or("нет единицы K")?;
    let val_k = temp.in_units(k)?.real_scalar()?;
    Value::scalar((val_k - 273.15) * 1.8 + 32.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regression_fits_shifted_data_without_normal_equation_amplification() {
        let x: Vec<_> = (-3..=4).map(|offset| 10_000. + f64::from(offset)).collect();
        let y: Vec<_> = x
            .iter()
            .map(|value| {
                let delta = value - 10_000.;
                2. * delta * delta - 3. * delta + 7.
            })
            .collect();
        let fit = poly_regress(&x, &y, 2).unwrap();
        let predicted = eval_polynomial(&fit, &[10_000.5], 2).unwrap();
        assert!((predicted - 6.).abs() < 1e-6);
        let constant = poly_regress(&[1.; 4], &[1., 2., 3., 4.], 1).unwrap();
        assert_eq!(constant, [2.5, 0.]);
        assert!(poly_regress(&x[..2], &y[..2], 2).is_err());
        assert!(poly_regress(&x, &y, 0).is_err());
    }

    #[test]
    fn regression_surface_uses_mathcad_monomial_order() {
        let mut x = Vec::new();
        let mut y = Vec::new();
        for a in [-1., 0., 1.] {
            for b in [-1., 0., 1.] {
                x.extend([a, b]);
                y.push(1. + 2. * a + 3. * b + 5. * a * a + 7. * a * b + 11. * b * b);
            }
        }
        let coefficients = regress_surface(&x, &y, 2, 2).unwrap();
        for (&coefficient, expected) in coefficients.iter().zip([7., 11., 3., 1., 2., 5.]) {
            assert!((coefficient - expected).abs() < 1e-12);
        }
        assert!((eval_polynomial(&coefficients, &[2., 3.], 2).unwrap() - 175.).abs() < 1e-12);
        assert!(regress_surface(&x[..10], &y[..5], 2, 2).is_err());
        assert!(eval_polynomial(&coefficients, &[1.], 2).is_err());
    }

    #[test]
    fn regression_handles_repeated_samples_and_identical_predictors() {
        let coefficients = poly_regress(&[1., 1., 2., 2.], &[0., 2., 3., 5.], 2).unwrap();
        for (actual, expected) in coefficients.into_iter().zip([-2., 3., 0.]) {
            assert!((actual - expected).abs() < 1e-12);
        }
        let coefficients = regress_surface(&[0., 0., 1., 1., 2., 2.], &[0., 1., 2.], 2, 1).unwrap();
        for (actual, expected) in coefficients.into_iter().zip([0.5, 0.5, 0.]) {
            assert!((actual - expected).abs() < 1e-12);
        }
        let collinear = [0., 1., 0., 1., 1., 0., 1., 0.];
        assert!(regress_surface(&collinear, &[0., 0., 1., 1.], 2, 1).is_err());
    }

    #[test]
    fn eigenvals_qr_and_rank_match_known_matrices() {
        // Matrix [[2, 1], [1, 2]] has eigenvalues 3 and 1
        let eigs = eigenvals_real(2, &[2., 1., 1., 2.]).unwrap();
        assert!((eigs[0].re - 3.0).abs() < 1e-8);
        assert!((eigs[1].re - 1.0).abs() < 1e-8);

        // Rotation 90 deg [[0, -1], [1, 0]] has eigenvalues +i and -i
        let rot = eigenvals_real(2, &[0., -1., 1., 0.]).unwrap();
        assert!(rot[0].re.abs() < 1e-8 && (rot[0].im.abs() - 1.0).abs() < 1e-8);

        // QR decomposition: Q*R == A
        let a = [1., 2., 3., 4., 5., 6.]; // 3x2
        let (q, r) = qr_decompose(3, 2, &a).unwrap();
        for i in 0..3 {
            for j in 0..2 {
                let mut sum = 0.0;
                for k in 0..3 {
                    sum += q[i * 3 + k] * r[k * 2 + j];
                }
                assert!((sum - a[i * 2 + j]).abs() < 1e-9);
            }
        }
        assert_eq!(matrix_rank(2, 2, &[1., 2., 2., 4.]), 1);
    }

    #[test]
    fn fft_ifft_roundtrips_and_cspline_regress_norm_work() {
        let sig: Vec<Complex64> = [1.0, 2.0, 3.0, 4.0]
            .iter()
            .map(|&x| Complex64::new(x, 0.0))
            .collect();
        let spec = fft_complex(&sig, false).unwrap();
        let back = fft_complex(&spec, true).unwrap();
        for (a, b) in sig.iter().zip(&back) {
            assert!((a - b).norm() < 1e-10);
        }

        // Cubic spline on y = x^2 at [0, 1, 2, 3]
        let vx = [0., 1., 2., 3.];
        let vy = [0., 1., 4., 9.];
        let vs = cspline_second_derivs(&vx, &vy).unwrap();
        let mid = eval_cspline(&vs, &vx, &vy, 1.5).unwrap();
        assert!((mid - 2.25).abs() < 0.15);

        // Polynomial regression y = 1 + 2x + 3x^2
        let rx = [0., 1., 2., 3., 4.];
        let ry = [1., 6., 17., 34., 57.];
        let c = poly_regress(&rx, &ry, 2).unwrap();
        assert!((c[0] - 1.0).abs() < 1e-9);
        assert!((c[1] - 2.0).abs() < 1e-9);
        assert!((c[2] - 3.0).abs() < 1e-9);

        // Normal distribution
        assert!((pnorm(0.0, 0.0, 1.0).unwrap() - 0.5).abs() < 1e-6);
        assert!((qnorm(0.975, 0.0, 1.0).unwrap() - 1.959964).abs() < 1e-5);
        assert!((dnorm(0.0, 0.0, 1.0).unwrap() - 0.39894228).abs() < 1e-6);
    }

    #[test]
    fn worksheet_real_fft_has_half_spectrum_and_case_sensitive_sign_and_scale() {
        let mut signal = vec![Complex64::default(); 8];
        signal[1].re = 1.;
        for (forward, inverse, expected_dc, expected_bin) in [
            ("fft", "ifft", 1. / 8_f64.sqrt(), Complex64::new(0.25, 0.25)),
            (
                "FFT",
                "IFFT",
                1. / 8.,
                Complex64::new(1., -1.) / (8. * 2_f64.sqrt()),
            ),
        ] {
            let (rows, cols, mut spectrum) = worksheet_fft(forward, &signal, 8, 1).unwrap();
            assert_eq!((rows, cols), (5, 1));
            assert!((spectrum[0] - expected_dc).norm() < 1e-14);
            assert!((spectrum[1] - expected_bin).norm() < 1e-14);
            spectrum[0].im = 17.;
            spectrum[4].im = -33.;
            let (rows, cols, restored) = worksheet_fft(inverse, &spectrum, 5, 1).unwrap();
            assert_eq!((rows, cols), (8, 1));
            for (result, target) in restored.iter().zip(&signal) {
                assert_eq!(result.im, 0.);
                assert!((result - target).norm() < 1e-14);
            }
        }
        assert!(worksheet_fft("fft", &signal[..4], 4, 1).is_err());
        assert!(worksheet_fft("fft", &signal, 1, 8).is_err());
        assert!(worksheet_fft("IFFT", &signal[..6], 6, 1).is_err());
        signal[1].im = 1.;
        assert!(worksheet_fft("FFT", &signal, 8, 1).is_err());
    }

    #[test]
    fn worksheet_complex_fft_preserves_rectangular_shape_and_normalizes_by_all_cells() {
        let value = Complex64::new(2., 3.);
        let mut matrix = vec![Complex64::default(); 6];
        matrix[4] = value;
        for (forward, inverse, scale, sign) in [
            ("cfft", "icfft", 1. / 6_f64.sqrt(), 1.),
            ("CFFT", "ICFFT", 1. / 6., -1.),
        ] {
            let (rows, cols, spectrum) = worksheet_fft(forward, &matrix, 2, 3).unwrap();
            assert_eq!((rows, cols), (2, 3));
            let expected_bin = value * Complex64::from_polar(scale, sign * 5. * PI / 3.);
            assert!((spectrum[4] - expected_bin).norm() < 1e-14);
            assert!((spectrum[0] - value * scale).norm() < 1e-14);
            let (_, _, restored) = worksheet_fft(inverse, &spectrum, rows, cols).unwrap();
            for (result, target) in restored.iter().zip(&matrix) {
                assert!((result - target).norm() < 1e-14);
            }
        }
        let (rows, cols, spectrum) = worksheet_fft("cfft", &matrix, 1, 6).unwrap();
        assert_eq!((rows, cols), (1, 6));
        assert!((spectrum[0] - value / 6_f64.sqrt()).norm() < 1e-14);
        let (_, _, spectrum) = worksheet_fft("CFFT", &[value], 1, 1).unwrap();
        assert_eq!(&spectrum, &[value]);
    }
}
