use crate::value::UnitSystem;
use crate::value::{display_number, Calc, NumberDisplay, Value};
use num_complex::Complex64;
use std::{cell::Cell, fmt, path::Path, sync::Arc};

mod circle;
mod pde;
pub(crate) use pde::{PdeBlock, PdeSolution};
mod prescribed;
mod prn_format;
pub(crate) use prescribed::Prescribed;

pub const MAX_CELLS: usize = 100_000;
pub type Cache = [Option<Calc<CachedValue>>];

#[derive(Clone, Debug, PartialEq)]
pub struct CachedValue {
    pub datum: Datum,
    solver_error: Option<Value>,
    outputs: Vec<Datum>,
}

impl From<Datum> for CachedValue {
    fn from(datum: Datum) -> Self {
        Self {
            datum,
            solver_error: None,
            outputs: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameRef {
    Value(usize),
    Projected(usize, usize),
    SolverError(usize),
}

impl NameRef {
    pub fn index(self) -> usize {
        match self {
            Self::Value(index) | Self::Projected(index, _) | Self::SolverError(index) => index,
        }
    }

    pub fn shifted(self, offset: usize) -> Self {
        match self {
            Self::Value(index) => Self::Value(index + offset),
            Self::Projected(index, slot) => Self::Projected(index + offset, slot),
            Self::SolverError(index) => Self::SolverError(index + offset),
        }
    }

    pub fn read(self, value: &CachedValue) -> Calc<Datum> {
        match self {
            Self::Value(_) => Ok(value.datum.clone()),
            Self::Projected(_, slot) => {
                if let Some(output) = value.outputs.get(slot) {
                    return Ok(output.clone());
                }
                let Datum::Matrix(matrix) = &value.datum else {
                    return Err("нет компонента результата присваивания".into());
                };
                matrix
                    .values
                    .get(slot)
                    .copied()
                    .map(Datum::from)
                    .ok_or_else(|| "нет компонента результата присваивания".into())
            }
            Self::SolverError(_) => value
                .solver_error
                .map(Datum::from)
                .ok_or_else(|| "ERR не определена".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Datum {
    Scalar(Value),
    Text(Arc<str>),
    Matrix(Arc<Matrix>),
    NestedMatrix(Arc<NestedMatrix>),
    Range(Span),
    Function(Arc<Function>),
    Symbolic(Arc<crate::symbolic::SymResult>),
}

impl From<Value> for Datum {
    fn from(value: Value) -> Self {
        Self::Scalar(value)
    }
}

impl Datum {
    pub(crate) fn array(rows: usize, cols: usize, items: Vec<Self>) -> Calc<Self> {
        if items.iter().all(|item| matches!(item, Self::Scalar(_))) {
            let values = items.iter().map(Self::scalar).collect::<Calc<_>>()?;
            return Ok(Self::Matrix(Arc::new(Matrix::from_values(
                rows, cols, values,
            )?)));
        }
        if rows == 0
            || cols == 0
            || rows.checked_mul(cols) != Some(items.len())
            || items.len() > MAX_CELLS
        {
            return Err("неверный размер вложенной матрицы".into());
        }
        let mut depth = 1;
        for item in &items {
            match item {
                Self::Scalar(_) | Self::Text(_) | Self::Matrix(_) => {}
                Self::NestedMatrix(array) => depth = depth.max(array.depth + 1),
                _ => return Err("ячейка массива должна содержать число, строку или массив".into()),
            }
        }
        if depth > 16 {
            return Err("слишком большая глубина вложения массива".into());
        }
        Ok(Self::NestedMatrix(Arc::new(NestedMatrix {
            rows,
            cols,
            items,
            depth,
        })))
    }

    pub fn scalar(&self) -> Calc<Value> {
        if let Self::Scalar(value) = self {
            Ok(*value)
        } else {
            Err("требуется скаляр".into())
        }
    }

    pub fn near(&self, other: &Self) -> bool {
        self.near_with_units(other, UnitSystem::Legacy)
    }

    pub(crate) fn near_with_units(&self, other: &Self, units: UnitSystem) -> bool {
        let near = |mut a: Value, mut b: Value| {
            if units == UnitSystem::Cgs && !a.compatible(b) {
                a = crate::value::to_cgs_dimensions(a).unwrap_or(a);
                b = crate::value::to_cgs_dimensions(b).unwrap_or(b);
            }
            let scale = a.number.hypot(a.imaginary).max(b.number.hypot(b.imaginary));
            a.compatible(b)
                && (a.number - b.number).hypot(a.imaginary - b.imaginary) <= 1e-11 + 1e-9 * scale
        };
        match (self, other) {
            (Self::Scalar(a), Self::Scalar(b)) => near(*a, *b),
            (Self::Matrix(a), Self::Matrix(b)) => {
                a.rows == b.rows
                    && a.cols == b.cols
                    && a.values.iter().zip(&b.values).all(|(&x, &y)| near(x, y))
            }
            (Self::NestedMatrix(a), Self::NestedMatrix(b)) => {
                a.rows == b.rows
                    && a.cols == b.cols
                    && a.items
                        .iter()
                        .zip(&b.items)
                        .all(|(left, right)| left.near_with_units(right, units))
            }
            _ => self == other,
        }
    }

    pub(crate) fn format_result(&self, display: NumberDisplay) -> String {
        match self {
            Self::Scalar(value) => value.format_result(display),
            Self::Text(text) => crate::data_io::quote_formula_text(text),
            Self::Function(function) => format!("функция ({})", function.params.join(", ")),
            Self::Symbolic(sym) => sym.to_string(),
            Self::Range(span) => format!(
                "{} … {} (шаг {}, {} знач.)",
                display.number(span.start),
                display.number(span.start + span.step * (span.count - 1) as f64),
                display.number(span.step),
                span.count
            ),
            Self::NestedMatrix(array) => array.format(display),
            Self::Matrix(matrix) => {
                let mut out = format!("{}×{} [", matrix.rows, matrix.cols);
                for (i, value) in matrix.values.iter().take(12).enumerate() {
                    if i > 0 {
                        out.push_str(if i % matrix.cols == 0 { "; " } else { ", " });
                    }
                    out.push_str(&value.format_result(display));
                }
                if matrix.values.len() > 12 {
                    out.push_str(", …");
                }
                out.push(']');
                out
            }
        }
    }

    pub(crate) fn details_result(&self, display: NumberDisplay) -> String {
        let Self::Matrix(matrix) = self else {
            return self.format_result(display);
        };
        let mut lines = Vec::with_capacity(matrix.rows);
        for row in matrix.values.chunks_exact(matrix.cols) {
            lines.push(
                row.iter()
                    .map(|v| v.format_result(display))
                    .collect::<Vec<_>>()
                    .join("\t"),
            );
        }
        lines.join("\n")
    }

    #[cfg(feature = "mcp")]
    pub(crate) fn first_vector_value(&self) -> Option<Value> {
        match self {
            Self::Scalar(value) => Some(*value),
            Self::Matrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => {
                matrix.values.first().copied()
            }
            Self::NestedMatrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => {
                matrix.items.iter().find_map(|cell| cell.scalar().ok())
            }
            Self::Range(range) => Value::scalar(range.start).ok(),
            _ => None,
        }
    }

    pub fn vector_values(&self) -> Calc<Vec<Value>> {
        match self {
            Self::Matrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => {
                Ok(matrix.values.clone())
            }
            Self::Range(span) => span.values().collect(),
            _ => Err("для графика требуется вектор или диапазон".into()),
        }
    }

    #[cfg(feature = "mcp")]
    pub(crate) fn chart_vector_values(&self) -> Calc<Vec<Option<Value>>> {
        match self {
            Self::Scalar(value) => Ok(vec![Some(*value)]),
            Self::NestedMatrix(matrix) if matrix.rows == 1 || matrix.cols == 1 => matrix
                .items
                .iter()
                .enumerate()
                .map(|(index, cell)| match cell {
                    Self::Text(text) if text.is_empty() => Ok(None),
                    Self::Scalar(value) => Ok(Some(*value)),
                    _ => Err(format!(
                        "Точка {} графика должна содержать число или пустую ячейку",
                        index + 1
                    )),
                })
                .collect(),
            _ => self
                .vector_values()
                .map(|values| values.into_iter().map(Some).collect()),
        }
    }

    #[cfg(feature = "mcp")]
    pub(crate) fn matrix_columns(&self) -> Option<usize> {
        match self {
            Self::Matrix(matrix) => Some(matrix.cols),
            Self::NestedMatrix(matrix) => Some(matrix.cols),
            _ => None,
        }
    }

    pub fn to_csv(&self, delimiter: char, digits: usize) -> Calc<String> {
        match self {
            Self::Function(_) => Err("функцию нельзя выгрузить в CSV".into()),
            Self::Symbolic(sym) => Ok(format!("{sym}\n")),
            Self::Text(text) => {
                let mut out = String::new();
                crate::data_io::push_csv_text(&mut out, text);
                out.push('\n');
                Ok(out)
            }
            Self::NestedMatrix(matrix) => {
                let mut out = String::new();
                for row in matrix.items.chunks_exact(matrix.cols) {
                    for (col, cell) in row.iter().enumerate() {
                        if col != 0 {
                            out.push(delimiter);
                        }
                        match cell {
                            Self::Text(text) => crate::data_io::push_csv_text(&mut out, text),
                            Self::Scalar(value) => out.push_str(&value.format_precision(digits)),
                            _ => {
                                return Err("CSV не поддерживает вложенные массивы в ячейках".into())
                            }
                        }
                    }
                    out.push('\n');
                }
                Ok(out)
            }
            _ => self.to_delimited(delimiter, |value| Ok(value.format_precision(digits))),
        }
    }

    pub fn to_prn(&self) -> Calc<String> {
        self.to_delimited(' ', |value| {
            if !value.dimensionless() || value.imaginary != 0. || !value.number.is_finite() {
                return Err("PRN требует конечных вещественных чисел без единиц измерения".into());
            }
            let text = value.number.to_string();
            if text.len() <= 24 {
                Ok(text)
            } else {
                Ok(format!("{:e}", value.number))
            }
        })
    }

    fn to_delimited(
        &self,
        delimiter: char,
        format_cell: impl Fn(&Value) -> Calc<String>,
    ) -> Calc<String> {
        let mut out = String::new();
        match self {
            Self::Matrix(matrix) => {
                for row in matrix.values.chunks_exact(matrix.cols) {
                    for (c, val) in row.iter().enumerate() {
                        if c > 0 {
                            out.push(delimiter);
                        }
                        out.push_str(&format_cell(val)?);
                    }
                    out.push('\n');
                }
                Ok(out)
            }
            Self::Range(span) => {
                for val in span.values() {
                    out.push_str(&format_cell(&val?)?);
                    out.push('\n');
                }
                Ok(out)
            }
            Self::Scalar(value) => {
                out.push_str(&format_cell(value)?);
                out.push('\n');
                Ok(out)
            }
            _ => Err("для экспорта требуется численный результат".into()),
        }
    }

    pub fn as_real_matrix(&self) -> Option<(usize, usize, Vec<f64>)> {
        let Self::Matrix(matrix) = self else {
            return None;
        };
        if matrix.rows > 64 || matrix.cols > 32 {
            return None;
        }
        let nums: Option<Vec<f64>> = matrix
            .values
            .iter()
            .map(|v| (v.dimensionless() && v.imaginary == 0.).then_some(v.number))
            .collect();
        Some((matrix.rows, matrix.cols, nums?))
    }

    #[cfg(feature = "mcp")]
    pub(crate) fn as_table(&self) -> Option<(usize, usize, bool, Vec<crate::data_io::TableCell>)> {
        use crate::data_io::TableCell;
        if let Self::NestedMatrix(matrix) = self {
            if matrix.rows > 64 || matrix.cols > 32 {
                return None;
            }
            let cells = matrix
                .items
                .iter()
                .map(|cell| match cell {
                    Self::Scalar(value) if value.dimensionless() && value.imaginary == 0. => {
                        Some(TableCell::Number(value.number))
                    }
                    Self::Text(text) => Some(TableCell::Text(text.to_string())),
                    _ => None,
                })
                .collect::<Option<_>>()?;
            return Some((matrix.rows, matrix.cols, true, cells));
        }
        let (rows, cols, values) = self.as_real_matrix()?;
        Some((
            rows,
            cols,
            false,
            values.into_iter().map(TableCell::Number).collect(),
        ))
    }

    #[cfg(feature = "mcp")]
    pub(crate) fn table_preview(
        &self,
        display: NumberDisplay,
        max_rows: usize,
        max_cols: usize,
    ) -> Option<(usize, usize, Vec<Vec<String>>)> {
        let (rows, cols) = match self {
            Self::Matrix(matrix) => (matrix.rows, matrix.cols),
            Self::NestedMatrix(matrix) => (matrix.rows, matrix.cols),
            _ => return None,
        };
        let cells = (0..rows.min(max_rows))
            .map(|row| {
                (0..cols.min(max_cols))
                    .map(|col| {
                        let index = row * cols + col;
                        match self {
                            Self::Matrix(matrix) => matrix.values[index].format_result(display),
                            Self::NestedMatrix(matrix) => match &matrix.items[index] {
                                Self::Text(text) => text.to_string(),
                                cell => cell.format_result(display),
                            },
                            _ => unreachable!("checked above"),
                        }
                    })
                    .collect()
            })
            .collect();
        Some((rows, cols, cells))
    }

    #[cfg(feature = "mcp")]
    pub fn as_surface_matrix(&self) -> Calc<(usize, usize, Vec<f64>)> {
        let Self::Matrix(matrix) = self else {
            return Err("для графика по матрице требуется матрица не меньше 2×2".into());
        };
        if matrix.rows < 2 || matrix.cols < 2 {
            return Err("матрица для 3D/контурного графика должна быть не меньше 2×2".into());
        }
        let first = matrix.values[0];
        if matrix
            .values
            .iter()
            .any(|v| v.imaginary != 0. || !first.compatible(*v) || !v.number.is_finite())
        {
            return Err("матрица для 3D/контурного графика должна содержать действительные числа одной размерности".into());
        }
        Ok((
            matrix.rows,
            matrix.cols,
            matrix.values.iter().map(|v| v.number).collect(),
        ))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NestedMatrix {
    rows: usize,
    cols: usize,
    items: Vec<Datum>,
    depth: u8,
}

impl NestedMatrix {
    fn format(&self, display: NumberDisplay) -> String {
        let mut budget = 96;
        self.format_items(display, &mut budget)
    }

    fn format_items(&self, display: NumberDisplay, budget: &mut usize) -> String {
        let mut out = format!("{}×{} [", self.rows, self.cols);
        for (i, item) in self.items.iter().enumerate() {
            if i > 0 {
                out.push_str(if i % self.cols == 0 { "; " } else { ", " });
            }
            if *budget == 0 || i == 12 {
                out.push('…');
                break;
            }
            *budget -= 1;
            match item {
                Datum::Matrix(matrix) if !display.expand_nested_arrays => {
                    out.push_str(&format!("{{{},{}}}", matrix.rows, matrix.cols));
                }
                Datum::NestedMatrix(matrix) if display.expand_nested_arrays => {
                    out.push_str(&matrix.format_items(display, budget));
                }
                Datum::NestedMatrix(matrix) => {
                    out.push_str(&format!("{{{},{}}}", matrix.rows, matrix.cols));
                }
                _ => out.push_str(&item.format_result(display)),
            }
        }
        out.push(']');
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Matrix {
    rows: usize,
    cols: usize,
    values: Vec<Value>,
}

impl Matrix {
    pub fn from_values(rows: usize, cols: usize, values: Vec<Value>) -> Calc<Self> {
        if rows == 0
            || cols == 0
            || rows.checked_mul(cols) != Some(values.len())
            || values.len() > MAX_CELLS
        {
            return Err("неверный размер матрицы или превышен предел числа ячеек".into());
        }
        Ok(Self { rows, cols, values })
    }

    fn get(&self, row: usize, col: usize) -> Calc<Value> {
        if row >= self.rows || col >= self.cols {
            return Err("индекс за пределами массива".into());
        }
        Ok(self.values[row * self.cols + col])
    }

    fn write(&mut self, row: usize, col: usize, value: Value) -> Calc<()> {
        let rows = self.rows.max(row + 1);
        let cols = self.cols.max(col + 1);
        if rows > MAX_CELLS / cols {
            return Err("слишком много ячеек в массиве".into());
        }
        if cols != self.cols {
            let mut values = vec![Value::scalar(0.)?; rows * cols];
            for (r, old_row) in self.values.chunks(self.cols.max(1)).enumerate() {
                values[r * cols..r * cols + self.cols].copy_from_slice(old_row);
            }
            self.values = values;
        } else if rows != self.rows {
            self.values.resize(rows * cols, Value::scalar(0.)?);
        }
        self.rows = rows;
        self.cols = cols;
        self.values[row * cols + col] = value;
        Ok(())
    }

    fn transpose(&self) -> Self {
        let mut values = Vec::with_capacity(self.values.len());
        for col in 0..self.cols {
            for row in 0..self.rows {
                values.push(self.values[row * self.cols + col]);
            }
        }
        Self {
            rows: self.cols,
            cols: self.rows,
            values,
        }
    }

    fn zip(&self, other: &Self, op: &str) -> Calc<Self> {
        if self.rows != other.rows || self.cols != other.cols {
            return Err("размеры матриц должны совпадать".into());
        }
        let values = self
            .values
            .iter()
            .zip(&other.values)
            .map(|(&a, &b)| a.binary(op, b))
            .collect::<Calc<_>>()?;
        Self::from_values(self.rows, self.cols, values)
    }

    fn multiply(&self, other: &Self) -> Calc<Datum> {
        if self.cols == 1 && other.cols == 1 {
            if self.rows != other.rows {
                return Err("длины векторов должны совпадать".into());
            }
            let terms = self
                .values
                .iter()
                .zip(&other.values)
                .map(|(&a, &b)| a.binary("mult", b.unary("conj")?));
            return Ok(sum(terms)?.into());
        }
        if self.cols != other.rows
            || self.rows > MAX_CELLS / other.cols
            || self.rows * other.cols > 5_000_000 / self.cols
        {
            return Err("несовместимые размеры или слишком большое произведение матриц".into());
        }
        let mut values = Vec::with_capacity(self.rows * other.cols);
        for row in 0..self.rows {
            for col in 0..other.cols {
                let terms =
                    (0..self.cols).map(|i| self.get(row, i)?.binary("mult", other.get(i, col)?));
                values.push(sum(terms)?);
            }
        }
        Ok(Datum::Matrix(Arc::new(Self::from_values(
            self.rows, other.cols, values,
        )?)))
    }

    fn identity(size: usize) -> Calc<Self> {
        let cells = size
            .checked_mul(size)
            .filter(|&n| n > 0 && n <= MAX_CELLS)
            .ok_or("неверный размер единичной матрицы")?;
        let mut values = vec![Value::scalar(0.)?; cells];
        for i in 0..size {
            values[i * size + i] = Value::scalar(1.)?;
        }
        Self::from_values(size, size, values)
    }

    fn column(&self, col: usize) -> Calc<Self> {
        if col >= self.cols {
            return Err("индекс столбца за пределами матрицы".into());
        }
        let mut values = Vec::with_capacity(self.rows);
        for row in 0..self.rows {
            values.push(self.values[row * self.cols + col]);
        }
        Self::from_values(self.rows, 1, values)
    }

    fn row_vec(&self, row: usize) -> Calc<Self> {
        if row >= self.rows {
            return Err("индекс строки за пределами матрицы".into());
        }
        let start = row * self.cols;
        Self::from_values(1, self.cols, self.values[start..start + self.cols].to_vec())
    }

    fn augment(&self, other: &Self) -> Calc<Self> {
        if self.rows != other.rows {
            return Err("augment требует одинаковое число строк".into());
        }
        let cols = self
            .cols
            .checked_add(other.cols)
            .ok_or("слишком много столбцов")?;
        let mut values = Vec::with_capacity(self.rows * cols);
        for r in 0..self.rows {
            values.extend_from_slice(&self.values[r * self.cols..(r + 1) * self.cols]);
            values.extend_from_slice(&other.values[r * other.cols..(r + 1) * other.cols]);
        }
        Self::from_values(self.rows, cols, values)
    }

    fn stack(&self, other: &Self) -> Calc<Self> {
        if self.cols != other.cols {
            return Err("stack требует одинаковое число столбцов".into());
        }
        let rows = self
            .rows
            .checked_add(other.rows)
            .ok_or("слишком много строк")?;
        let mut values = Vec::with_capacity(rows * self.cols);
        values.extend_from_slice(&self.values);
        values.extend_from_slice(&other.values);
        Self::from_values(rows, self.cols, values)
    }

    fn eliminate(&self, rhs: Option<&Self>) -> Calc<Datum> {
        let n = self.rows;
        let columns = rhs.map_or(0, |matrix| matrix.cols);
        if n != self.cols || rhs.is_some_and(|b| b.rows != n) || n * n > 5_000_000 / (n + columns) {
            return Err("несовместимые размеры системы либо слишком большая матрица".into());
        }
        if self.values.iter().any(|v| !v.dimensionless()) {
            return Err("матрица коэффициентов должна быть безразмерной".into());
        }
        let mut a = self.values.clone();
        let mut b = rhs.map(|rhs| rhs.values.clone()).unwrap_or_default();
        let mut det = Value::scalar(1.)?;
        for j in 0..n {
            let pivot = (j..n)
                .max_by(|&x, &y| {
                    a[x * n + j]
                        .magnitude()
                        .total_cmp(&a[y * n + j].magnitude())
                })
                .ok_or("пустая система")?;
            if a[pivot * n + j].magnitude() == 0. {
                if rhs.is_none() {
                    return Ok(Value::scalar(0.)?.into());
                }
                return Err("матрица вырождена".into());
            }
            if pivot != j {
                for k in j..n {
                    a.swap(j * n + k, pivot * n + k);
                }
                for k in 0..columns {
                    b.swap(j * columns + k, pivot * columns + k);
                }
                det = det.unary("neg")?;
            }
            let divisor = a[j * n + j];
            if rhs.is_none() {
                det = det.binary("mult", divisor)?;
            }
            for r in j + 1..n {
                let factor = a[r * n + j].binary("div", divisor)?;
                if factor.magnitude() == 0. {
                    continue;
                }
                for k in j + 1..n {
                    a[r * n + k] =
                        a[r * n + k].binary("minus", factor.binary("mult", a[j * n + k])?)?;
                }
                for k in 0..columns {
                    b[r * columns + k] = b[r * columns + k]
                        .binary("minus", factor.binary("mult", b[j * columns + k])?)?;
                }
            }
        }
        if rhs.is_none() {
            return Ok(det.into());
        }
        for j in (0..n).rev() {
            for k in 0..columns {
                let mut value = b[j * columns + k];
                for i in j + 1..n {
                    value =
                        value.binary("minus", a[j * n + i].binary("mult", b[i * columns + k])?)?;
                }
                b[j * columns + k] = value.binary("div", a[j * n + j])?;
            }
        }
        Ok(Datum::Matrix(Arc::new(Self::from_values(n, columns, b)?)))
    }
}

fn sum(mut terms: impl Iterator<Item = Calc<Value>>) -> Calc<Value> {
    let first = terms.next().ok_or("нет элементов")??;
    terms.try_fold(first, |a, b| a.binary("plus", b?))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    start: f64,
    step: f64,
    count: usize,
}

impl Span {
    fn new(start: f64, next: Option<f64>, end: f64) -> Calc<Self> {
        let step = next.map_or(1., |value| value - start);
        let distance = (end - start) / step;
        let count = (distance + 1e-12 * distance.abs()).floor() + 1.;
        if step == 0.
            || !step.is_finite()
            || !count.is_finite()
            || count < 1.
            || count > MAX_CELLS as f64
        {
            return Err("неверный шаг или превышен размер диапазона".into());
        }
        Ok(Self {
            start,
            step,
            count: count as usize,
        })
    }

    fn values(self) -> impl Iterator<Item = Calc<Value>> {
        (0..self.count).map(move |i| Value::scalar(self.start + self.step * i as f64))
    }
}

impl fmt::Display for Datum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scalar(value) => write!(f, "{value}"),
            Self::Text(text) => f.write_str(&crate::data_io::quote_formula_text(text)),
            Self::Function(function) => write!(f, "функция ({})", function.params.join(", ")),
            Self::Symbolic(sym) => write!(f, "{sym}"),
            Self::Range(span) => write!(
                f,
                "{} … {} (шаг {}, {} знач.)",
                display_number(span.start),
                display_number(span.start + span.step * (span.count - 1) as f64),
                display_number(span.step),
                span.count
            ),
            Self::NestedMatrix(array) => f.write_str(&array.format(NumberDisplay {
                digits: 12,
                ..NumberDisplay::default()
            })),
            Self::Matrix(matrix) => {
                write!(f, "{}×{} [", matrix.rows, matrix.cols)?;
                for (i, value) in matrix.values.iter().take(12).enumerate() {
                    if i > 0 {
                        write!(f, "{}", if i % matrix.cols == 0 { "; " } else { ", " })?;
                    }
                    write!(f, "{value}")?;
                }
                if matrix.values.len() > 12 {
                    write!(f, ", …")?;
                }
                write!(f, "]")
            }
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Function {
    pub params: Vec<String>,
    pub body: Expr,
}

#[cfg(feature = "mcp")]
impl Function {
    pub fn sample(&self, cache: &Cache, x: Value) -> Calc<Value> {
        self.body
            .evaluate(&Context {
                cache,
                params: &[x.into()],
                bindings: &[],
                locals: &[],
                budget: &Cell::new(16_000),
                call_depth: 0,
                write_files: false,
            })?
            .scalar()
    }

    pub fn sample2(&self, cache: &Cache, x: Value, y: Value) -> Calc<Value> {
        self.body
            .evaluate(&Context {
                cache,
                params: &[x.into(), y.into()],
                bindings: &[],
                locals: &[],
                budget: &Cell::new(16_000),
                call_depth: 0,
                write_files: false,
            })?
            .scalar()
    }
}

#[derive(Debug, PartialEq)]
pub enum Stmt {
    Expr(Expr),
    LocalAssign(String, Expr),
    LocalIndexedAssign {
        name: String,
        indices: Vec<Expr>,
        origin: Expr,
        value: Expr,
    },
    If {
        cond: Expr,
        then_branch: Vec<Stmt>,
        else_branch: Vec<Stmt>,
    },
    For {
        var: String,
        iter: Expr,
        body: Vec<Stmt>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    Return(Expr),
    Break,
    Continue,
}

impl Stmt {
    pub fn shift_refs(&mut self, offset: usize) {
        match self {
            Self::Expr(e) | Self::LocalAssign(_, e) | Self::Return(e) => e.shift_refs(offset),
            Self::LocalIndexedAssign {
                indices,
                origin,
                value,
                ..
            } => {
                for idx in indices {
                    idx.shift_refs(offset);
                }
                origin.shift_refs(offset);
                value.shift_refs(offset);
            }
            Self::If {
                cond,
                then_branch,
                else_branch,
            } => {
                cond.shift_refs(offset);
                for s in then_branch {
                    s.shift_refs(offset);
                }
                for s in else_branch {
                    s.shift_refs(offset);
                }
            }
            Self::For { iter, body, .. } => {
                iter.shift_refs(offset);
                for s in body {
                    s.shift_refs(offset);
                }
            }
            Self::While { cond, body } => {
                cond.shift_refs(offset);
                for s in body {
                    s.shift_refs(offset);
                }
            }
            Self::Break | Self::Continue => {}
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum TableRead {
    Csv(Box<[Option<Expr>; 4]>),
    Prn,
}

impl TableRead {
    fn read(&self, argument: Datum, directory: Option<&Path>, ctx: &Context<'_>) -> Calc<Datum> {
        let path = table_path(argument, directory)?;
        match self {
            Self::Csv(arguments) => {
                let argument = |index: usize| {
                    arguments[index]
                        .as_ref()
                        .map(|expr| expr.evaluate(ctx))
                        .transpose()
                };
                let rows = csv_selection(argument(0)?, "rows")?;
                let cols = csv_selection(argument(1)?, "cols")?;
                use crate::data_io::TableCell;
                let fill = match argument(2)? {
                    None => None,
                    Some(Datum::Text(text)) => Some(TableCell::Text(text.to_string())),
                    Some(Datum::Scalar(value))
                        if value.dimensionless()
                            && value.imaginary == 0.
                            && value.number.is_finite() =>
                    {
                        Some(TableCell::Number(value.number))
                    }
                    _ => return Err(
                        "READCSV: emptyfill должен быть строкой или конечным вещественным числом"
                            .into(),
                    ),
                };
                let delimiter = match argument(3)? {
                    None => None,
                    Some(Datum::Text(text)) => match text.as_ref() {
                        "," => Some(','),
                        ";" => Some(';'),
                        "\t" => Some('\t'),
                        _ => return Err("READCSV: delimiter должен быть запятой, точкой с запятой или табуляцией".into()),
                    },
                    _ => return Err("READCSV: delimiter должен быть строкой".into()),
                };
                let table = crate::data_io::read_formula_csv(
                    &path,
                    crate::data_io::FormulaCsvOptions {
                        rows,
                        cols,
                        fill,
                        delimiter,
                    },
                )?;
                let cells = table
                    .cells
                    .into_iter()
                    .map(|cell| match cell {
                        crate::data_io::TableCell::Number(value) => {
                            Value::scalar(value).map(Datum::from)
                        }
                        crate::data_io::TableCell::Text(text) => Ok(Datum::Text(text.into())),
                    })
                    .collect::<Calc<_>>()?;
                Datum::array(table.rows, table.cols, cells)
            }
            Self::Prn => prn_format::read(&crate::data_io::read_formula_prn_text(&path)?),
        }
    }
}

fn csv_selection(argument: Option<Datum>, label: &str) -> Calc<Option<std::ops::Range<usize>>> {
    let Some(argument) = argument else {
        return Ok(None);
    };
    let invalid = || {
        format!("READCSV: {label} требует положительное целое число или возрастающий диапазон из двух индексов")
    };
    let endpoint = |value: Value| {
        let value = value.real_scalar().map_err(|_| invalid())?;
        (value.fract() == 0. && (1. ..=usize::MAX as f64).contains(&value))
            .then_some(value as usize)
            .ok_or_else(invalid)
    };
    let (start, end) = match argument {
        Datum::Scalar(value) => (1, endpoint(value)?),
        Datum::Matrix(matrix)
            if (matrix.rows == 1 || matrix.cols == 1) && matrix.values.len() == 2 =>
        {
            (endpoint(matrix.values[0])?, endpoint(matrix.values[1])?)
        }
        _ => return Err(invalid()),
    };
    if start > end {
        return Err(invalid());
    }
    Ok(Some(start - 1..end))
}

fn table_path(argument: Datum, directory: Option<&Path>) -> Calc<std::path::PathBuf> {
    let Datum::Text(name) = argument else {
        return Err("имя файла должно быть строкой".into());
    };
    if name.is_empty() {
        return Err("имя файла пусто".into());
    }
    let path = Path::new(name.as_ref());
    if path.is_absolute() {
        return Ok(path.to_owned());
    }
    let directory = directory.ok_or("для относительного пути нужен файл листа")?;
    Ok(directory.join(path))
}

#[derive(Debug, PartialEq)]
pub(crate) enum TableWrite {
    Csv,
    Prn {
        precision: Expr,
        width: Expr,
        append: bool,
    },
}

impl TableWrite {
    fn write(
        &self,
        path: Datum,
        matrix: Datum,
        directory: Option<&Path>,
        ctx: &Context<'_>,
    ) -> Calc<Datum> {
        let path = table_path(path, directory)?;
        let number = |value: &Value| {
            value.real_scalar().and_then(|value| {
                if value.is_finite() {
                    Ok(value)
                } else {
                    Err("таблица требует конечных чисел".into())
                }
            })
        };
        crate::data_io::write_formula_table(&path, || {
            let content = match self {
                Self::Csv => {
                    let mut out = String::from("\u{feff}");
                    let format = |value: &Value| {
                        number(value).map(|value| crate::data_io::table_significant(value, 15, 2))
                    };
                    match &matrix {
                        Datum::Matrix(_) => {
                            out.push_str(&matrix.to_delimited(',', format)?.replace('\n', "\r\n"));
                        }
                        Datum::NestedMatrix(matrix) => {
                            for row in matrix.items.chunks_exact(matrix.cols) {
                                for (column, cell) in row.iter().enumerate() {
                                    if column > 0 {
                                        out.push(',');
                                    }
                                    match cell {
                                        Datum::Scalar(value) => out.push_str(&format(value)?),
                                        Datum::Text(text) => {
                                            crate::data_io::push_csv_text(&mut out, text)
                                        }
                                        _ => return Err(
                                            "WRITECSV принимает только числа и строки в ячейках"
                                                .into(),
                                        ),
                                    }
                                }
                                out.push_str("\r\n");
                            }
                        }
                        _ => return Err("WRITECSV требует матрицу".into()),
                    }
                    out.into_bytes()
                }
                Self::Prn {
                    precision,
                    width,
                    append,
                } => {
                    let setting = |expr: &Expr, name, max| -> Calc<usize> {
                        let value = expr.evaluate(ctx)?.scalar()?.real_scalar()?;
                        if value.fract() != 0. || !(1. ..=max).contains(&value) {
                            return Err(format!("{name} требует целое число от 1 до {max}"));
                        }
                        Ok(value as usize)
                    };
                    let precision = setting(precision, "PRNPRECISION", 17.)?;
                    let width = setting(width, "PRNCOLWIDTH", 256.)?;
                    if *append {
                        let existing = crate::data_io::read_prn_for_append(&path)?;
                        return prn_format::append(existing, matrix, precision, width);
                    }
                    prn_format::write(&matrix, precision, width)?
                }
            };
            Ok((content, matrix))
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Expr {
    Text(Arc<str>),
    Literal(Value),
    Ref(usize),
    Projected(usize, usize),
    SolverError(usize),
    Param(usize),
    Local(String),
    Builtin(String, Vec<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Function(Arc<Function>),
    Call(NameRef, Vec<Expr>),
    Invoke(Box<Expr>, Vec<Expr>),
    ReadTable(TableRead, Box<Expr>, Option<Arc<Path>>),
    WriteTable(Box<(TableWrite, Expr, Expr)>, Option<Arc<Path>>),
    Matrix(usize, usize, Vec<Expr>),
    Range(Vec<Expr>),
    Index(Box<Expr>, Vec<Expr>, Box<Expr>),
    Assign(Box<IndexedAssignment>),
    Program(Vec<Stmt>),
    Calculus(Box<CalculusExpr>),
    RootInterval(Box<RootIntervalExpr>),
    IntegralCall(Box<IntegralCall>),
    Symbolic {
        program: Box<crate::symbolic::SymbolicProgram>,
        bindings: Vec<(String, Expr)>,
        numeric: bool,
    },
    SolveBlock(Box<SolveBlockExpr>),
    Unpack(Box<Expr>, usize),
    PdeBlock(Arc<PdeBlock>),
    PdeSample(Arc<PdeSolution>, usize),
    OdeBlock(Arc<OdeBlock>),
    OdeSample(Arc<Matrix>, usize, OdeInterpolation),
}

#[derive(Debug, PartialEq)]
pub enum OdeInterpolation {
    Linear,
    Hermite,
    Circle(Arc<circle::Circle>),
    Algebraic(Arc<OdeBlock>),
}

#[derive(Debug, PartialEq)]
pub struct OdeBlock {
    pub(crate) prescribed: Option<Prescribed>,
    pub variable: String,
    pub rhs: Function,
    pub initials: Vec<Option<(Expr, Expr)>>,
    pub boundary_value: Option<(Expr, Expr)>,
    pub result_slots: Vec<usize>,
    pub algebraic_slots: Vec<usize>,
    pub end: Expr,
    pub intervals: Expr,
    pub method: OdeMethod<Expr>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OdeMethod<T, R = T> {
    Fixed,
    Adaptive(T),
    Auto(T),
    Radau(R),
}

#[derive(Debug, PartialEq)]
pub struct RootIntervalExpr {
    pub variable: String,
    pub body: Expr,
    pub bounds: [Expr; 2],
    pub tolerance: Expr,
}

#[derive(Debug, PartialEq)]
pub struct IntegralCall {
    pub function: Expr,
    pub report_error: bool,
    pub integral: Integral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegralMethod {
    Adaptive,
    EqualInterval,
    Infinite,
    Oscillating,
    Romberg,
    Singular,
}

#[derive(Debug, PartialEq)]
pub struct Integral {
    pub bounds: [IntegralBound<Expr>; 2],
    pub method: IntegralMethod,
    pub breakpoints: Option<Expr>,
    pub tolerance: Expr,
}

impl Integral {
    fn shift_refs(&mut self, offset: usize) {
        if let Some(points) = &mut self.breakpoints {
            points.shift_refs(offset);
        }
        for bound in &mut self.bounds {
            bound.shift_refs(offset);
        }
        self.tolerance.shift_refs(offset);
    }
}

#[derive(Debug, PartialEq)]
pub enum IntegralBound<T> {
    Finite(T),
    Infinite { negative: bool },
}

impl IntegralBound<Expr> {
    fn shift_refs(&mut self, offset: usize) {
        if let Self::Finite(expr) = self {
            expr.shift_refs(offset);
        }
    }

    fn evaluate(&self, ctx: &Context<'_>) -> Calc<IntegralBound<Value>> {
        Ok(match self {
            Self::Finite(expr) => IntegralBound::Finite(expr.evaluate(ctx)?.scalar()?),
            Self::Infinite { negative } => IntegralBound::Infinite {
                negative: *negative,
            },
        })
    }
}

#[derive(Debug, PartialEq)]
pub struct CalculusExpr {
    pub variable: String,
    pub body: Expr,
    pub domain: CalculusDomain,
}

#[derive(Debug, PartialEq)]
pub enum CalculusDomain {
    Derivative { point: Expr, order: Option<Expr> },
    Integral(Integral),
    Sum([Expr; 2]),
    Product([Expr; 2]),
    RangeFold { range: Expr, op: &'static str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolveMode {
    Find,
    Minerr,
    Minimize,
    Maximize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstraintKind {
    Eq,
    Le,
    Ge,
}

#[derive(Debug, PartialEq)]
pub struct SolveBlockExpr {
    pub mode: SolveMode,
    pub conjugate: bool,
    pub constraint_tolerance: Option<Expr>,
    pub vars: Vec<(String, Expr)>,
    pub objective: Option<Expr>,
    pub constraints: Vec<(ConstraintKind, Expr)>,
}

#[derive(Debug, PartialEq)]
pub struct IndexedAssignment {
    pub previous: Option<usize>,
    pub indices: Vec<Expr>,
    pub origin: Expr,
    pub body: Expr,
}

struct Context<'a> {
    cache: &'a Cache,
    params: &'a [Datum],
    bindings: &'a [(usize, Value)],
    locals: &'a [(String, Datum)],
    budget: &'a Cell<usize>,
    call_depth: usize,
    write_files: bool,
}

pub(crate) const DEPENDENCY_ERROR_PREFIX: &str = "ошибка в зависимой формуле #";

impl Context<'_> {
    fn get(&self, index: usize) -> Calc<Datum> {
        if let Some((_, value)) = self.bindings.iter().rev().find(|(at, _)| *at == index) {
            return Ok((*value).into());
        }
        self.entry(index).map(|entry| entry.datum.clone())
    }

    fn entry(&self, index: usize) -> Calc<&CachedValue> {
        self.cache[index]
            .as_ref()
            .ok_or("зависимость ещё не рассчитана")?
            .as_ref()
            .map_err(|_| format!("{DEPENDENCY_ERROR_PREFIX}{}", index + 1))
    }

    fn spend(&self, count: usize) -> Calc<()> {
        let remaining = self
            .budget
            .get()
            .checked_sub(count)
            .ok_or("превышен предел операций для одной формулы")?;
        self.budget.set(remaining);
        Ok(())
    }
}

fn index(value: Value, origin: f64) -> Calc<usize> {
    let n = value.real_scalar()? - origin;
    if n.fract() != 0. || n < 0. || n >= MAX_CELLS as f64 {
        return Err("целый индекс находится за пределами поддерживаемого диапазона".into());
    }
    Ok(n as usize)
}

fn as_indices(rows: usize, cols: usize, indices: &[usize]) -> Calc<(usize, usize)> {
    match indices {
        [row, col] => Ok((*row, *col)),
        [i] if cols == 1 => Ok((*i, 0)),
        [i] if rows == 1 => Ok((0, *i)),
        _ => Err("у матрицы требуются два индекса".into()),
    }
}

impl IndexedAssignment {
    fn evaluate(&self, ctx: &Context<'_>) -> Calc<Datum> {
        let origin = self.origin.evaluate(ctx)?.scalar()?.real_scalar()?;
        if origin.fract() != 0. {
            return Err("ORIGIN должен быть целым".into());
        }
        let mut array = match self.previous.map(|i| ctx.get(i)).transpose()? {
            Some(Datum::Matrix(array)) => (*array).clone(),
            None => Matrix {
                rows: 0,
                cols: 0,
                values: Vec::new(),
            },
            _ => return Err("индексированное присваивание требует массива".into()),
        };
        let mut axes = Vec::new();
        for expr in &self.indices {
            axes.push(match expr.evaluate(ctx)? {
                Datum::Scalar(value) => (None, vec![value]),
                Datum::Range(span) => {
                    let Expr::Ref(id) = expr else {
                        return Err("для записи укажите имя диапазона".into());
                    };
                    (Some(*id), span.values().collect::<Calc<_>>()?)
                }
                _ => return Err("неверный индекс массива".into()),
            });
        }
        let [(first_binding, first), rem @ ..] = axes.as_slice() else {
            return Err("нет индекса".into());
        };
        let zero = [Value::scalar(origin)?];
        let (second_binding, second) = match rem {
            [(binding, values)] => (*binding, values.as_slice()),
            [] => (None, zero.as_slice()),
            _ => return Err("у массива не более двух индексов".into()),
        };
        if first_binding.is_some() && *first_binding == second_binding {
            return Err("для двух измерений укажите разные диапазоны".into());
        }
        ctx.spend(
            first
                .len()
                .checked_mul(second.len())
                .ok_or("слишком большой диапазон индексов")?,
        )?;
        let mut bindings = ctx.bindings.to_vec();
        let base = bindings.len();
        for &a in first {
            let i = index(a, origin)?;
            for &b in second {
                let j = index(b, origin)?;
                if let Some(id) = first_binding {
                    bindings.push((*id, a));
                }
                if let Some(id) = second_binding {
                    bindings.push((id, b));
                }
                let value = self
                    .body
                    .evaluate(&Context {
                        bindings: &bindings,
                        ..*ctx
                    })?
                    .scalar()?;
                bindings.truncate(base);
                let (row, col) = if rem.is_empty() && array.rows == 1 && array.cols > 1 {
                    (0, i)
                } else {
                    if rem.is_empty() && array.cols > 1 {
                        return Err("у матрицы требуются два индекса".into());
                    }
                    (i, j)
                };
                array.write(row, col, value)?;
            }
        }
        Ok(Datum::Matrix(Arc::new(array)))
    }
}

impl Expr {
    pub fn shift_refs(&mut self, offset: usize) {
        if offset == 0 {
            return;
        }
        match self {
            Self::Literal(_) | Self::Text(_) | Self::Param(_) | Self::Local(_) => {}
            Self::Ref(idx) | Self::SolverError(idx) => *idx += offset,
            Self::ReadTable(format, path, _) => {
                path.shift_refs(offset);
                if let TableRead::Csv(args) = format {
                    for expr in args.iter_mut().flatten() {
                        expr.shift_refs(offset);
                    }
                }
            }
            Self::WriteTable(output, _) => {
                let (format, path, matrix) = output.as_mut();
                path.shift_refs(offset);
                matrix.shift_refs(offset);
                if let TableWrite::Prn {
                    precision, width, ..
                } = format
                {
                    precision.shift_refs(offset);
                    width.shift_refs(offset);
                }
            }
            Self::Builtin(_, args) | Self::Matrix(_, _, args) | Self::Range(args) => {
                for arg in args {
                    arg.shift_refs(offset);
                }
            }
            Self::Conditional(a, b, c) => {
                a.shift_refs(offset);
                b.shift_refs(offset);
                c.shift_refs(offset);
            }
            Self::Function(func) => {
                if let Some(inner) = Arc::get_mut(func) {
                    inner.body.shift_refs(offset);
                }
            }
            Self::Invoke(callee, args) => {
                callee.shift_refs(offset);
                for arg in args {
                    arg.shift_refs(offset);
                }
            }
            Self::Call(reference, args) => {
                *reference = reference.shifted(offset);
                for arg in args {
                    arg.shift_refs(offset);
                }
            }
            Self::Index(arr, indices, origin) => {
                arr.shift_refs(offset);
                for idx in indices {
                    idx.shift_refs(offset);
                }
                origin.shift_refs(offset);
            }
            Self::Assign(assign) => {
                if let Some(prev) = &mut assign.previous {
                    *prev += offset;
                }
                for idx in &mut assign.indices {
                    idx.shift_refs(offset);
                }
                assign.origin.shift_refs(offset);
                assign.body.shift_refs(offset);
            }
            Self::Program(stmts) => {
                for stmt in stmts {
                    stmt.shift_refs(offset);
                }
            }
            Self::Calculus(calc) => {
                calc.body.shift_refs(offset);
                match &mut calc.domain {
                    CalculusDomain::Derivative { point, order } => {
                        point.shift_refs(offset);
                        if let Some(order) = order {
                            order.shift_refs(offset);
                        }
                    }
                    CalculusDomain::RangeFold { range, .. } => range.shift_refs(offset),
                    CalculusDomain::Integral(integral) => integral.shift_refs(offset),
                    CalculusDomain::Sum(limits) | CalculusDomain::Product(limits) => {
                        for limit in limits {
                            limit.shift_refs(offset);
                        }
                    }
                }
            }
            Self::IntegralCall(call) => {
                call.function.shift_refs(offset);
                call.integral.shift_refs(offset);
            }
            Self::RootInterval(root) => {
                root.body.shift_refs(offset);
                for bound in &mut root.bounds {
                    bound.shift_refs(offset);
                }
                root.tolerance.shift_refs(offset);
            }
            Self::PdeBlock(block) => {
                if let Some(block) = Arc::get_mut(block) {
                    block.shift_refs(offset);
                }
            }
            Self::PdeSample(..) | Self::OdeSample(..) => {}
            Self::Projected(index, _) => *index += offset,
            Self::Unpack(value, _) => value.shift_refs(offset),
            Self::OdeBlock(block) => {
                // Imported formulas are shifted before evaluation creates sampled functions.
                let Some(block) = Arc::get_mut(block) else {
                    return;
                };
                block.rhs.body.shift_refs(offset);
                for (x, y) in block.initials.iter_mut().flatten() {
                    x.shift_refs(offset);
                    y.shift_refs(offset);
                }
                if let Some((point, value)) = &mut block.boundary_value {
                    point.shift_refs(offset);
                    value.shift_refs(offset);
                }
                block.end.shift_refs(offset);
                block.intervals.shift_refs(offset);
                match &mut block.method {
                    OdeMethod::Fixed => {}
                    OdeMethod::Adaptive(tol) | OdeMethod::Auto(tol) | OdeMethod::Radau(tol) => {
                        tol.shift_refs(offset)
                    }
                }
            }
            Self::Symbolic { bindings, .. } => {
                for (_, source) in bindings {
                    source.shift_refs(offset);
                }
            }
            Self::SolveBlock(sb) => {
                for (_, guess) in &mut sb.vars {
                    guess.shift_refs(offset);
                }
                if let Some(obj) = &mut sb.objective {
                    obj.shift_refs(offset);
                }
                if let Some(tolerance) = &mut sb.constraint_tolerance {
                    tolerance.shift_refs(offset);
                }
                for (_, c) in &mut sb.constraints {
                    c.shift_refs(offset);
                }
            }
        }
    }

    pub fn eval(&self, cache: &Cache) -> Calc<Datum> {
        self.eval_cached(cache).map(|entry| entry.datum)
    }

    pub fn eval_cached(&self, cache: &Cache) -> Calc<CachedValue> {
        self.eval_cached_with_file_writes(cache, false)
    }

    pub(crate) fn eval_cached_with_file_writes(
        &self,
        cache: &Cache,
        write_files: bool,
    ) -> Calc<CachedValue> {
        let context = Context {
            cache,
            params: &[],
            bindings: &[],
            locals: &[],
            budget: &Cell::new(1_000_000),
            call_depth: 0,
            write_files,
        };
        if let Self::SolveBlock(block) = self {
            context.spend(1)?;
            return eval_solve_block(block, &context);
        }
        if let Self::PdeBlock(block) = self {
            return block.evaluate(&context);
        }
        if let Self::OdeBlock(block) = self {
            return block.evaluate(&context);
        }
        self.evaluate(&context).map(CachedValue::from)
    }

    fn evaluate(&self, ctx: &Context<'_>) -> Calc<Datum> {
        ctx.spend(1)?;
        match self {
            Self::Literal(value) => Ok((*value).into()),
            Self::Text(text) => Ok(Datum::Text(text.clone())),
            Self::ReadTable(format, path, directory) => {
                format.read(path.evaluate(ctx)?, directory.as_deref(), ctx)
            }
            Self::WriteTable(output, directory) => {
                if !ctx.write_files {
                    return Err("для записи выполните пересчёт с записью файлов".into());
                }
                let (format, path, matrix) = output.as_ref();
                format.write(
                    path.evaluate(ctx)?,
                    matrix.evaluate(ctx)?,
                    directory.as_deref(),
                    ctx,
                )
            }
            Self::Ref(index) => ctx.get(*index),
            Self::Projected(index, slot) => {
                NameRef::Projected(*index, *slot).read(ctx.entry(*index)?)
            }
            Self::Unpack(body, count) => {
                let value = body.evaluate(ctx)?;
                if !matches!(&value, Datum::Matrix(m) if (m.rows == 1 || m.cols == 1) && m.values.len() == *count)
                {
                    return Err(format!("присваивание требует вектор из {count} элементов"));
                }
                Ok(value)
            }
            Self::PdeBlock(block) => Ok(block.evaluate(ctx)?.datum),
            Self::PdeSample(solution, slot) => solution.sample(*slot, ctx),
            Self::OdeBlock(block) => Ok(block.evaluate(ctx)?.datum),
            Self::OdeSample(table, slot, interpolation) => {
                let at = ctx
                    .params
                    .first()
                    .ok_or("Odesolve: нет аргумента функции")?
                    .scalar()?;
                interpolate_ode(table, *slot, at, interpolation, ctx).map(Datum::from)
            }
            Self::SolverError(index) => NameRef::SolverError(*index).read(ctx.entry(*index)?),
            Self::Param(index) => ctx
                .params
                .get(*index)
                .cloned()
                .ok_or_else(|| "нет аргумента функции".into()),
            Self::Local(name) => ctx
                .locals
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| format!("локальная переменная {name} ещё не задана")),
            Self::Function(function) => Ok(Datum::Function(function.clone())),
            Self::Call(reference, args) => {
                let value = match reference {
                    NameRef::Value(index) => ctx.get(*index)?,
                    other => other.read(ctx.entry(other.index())?)?,
                };
                invoke_function(value, args, ctx)
            }
            Self::Invoke(callee, args) => invoke_function(callee.evaluate(ctx)?, args, ctx),
            Self::Builtin(op, args) if args.len() == 1 => {
                builtin(op, &[args[0].evaluate(ctx)?], ctx)
            }
            Self::Builtin(op, args) if args.len() == 2 => {
                builtin(op, &[args[0].evaluate(ctx)?, args[1].evaluate(ctx)?], ctx)
            }
            Self::Builtin(op, args) => {
                let args = args
                    .iter()
                    .map(|arg| arg.evaluate(ctx))
                    .collect::<Calc<Vec<_>>>()?;
                builtin(op, &args, ctx)
            }
            Self::Conditional(test, yes, no) => {
                let branch = if test.evaluate(ctx)?.scalar()?.real_scalar()? != 0. {
                    yes
                } else {
                    no
                };
                branch.evaluate(ctx)
            }
            Self::Matrix(rows, cols, items) => {
                let values = items
                    .iter()
                    .map(|expr| expr.evaluate(ctx))
                    .collect::<Calc<_>>()?;
                Datum::array(*rows, *cols, values)
            }
            Self::Range(items) => {
                let values = items
                    .iter()
                    .map(|e| e.evaluate(ctx)?.scalar()?.real_scalar())
                    .collect::<Calc<Vec<_>>>()?;
                let span = match values.as_slice() {
                    [start, end] => Span::new(*start, None, *end)?,
                    [start, next, end] => Span::new(*start, Some(*next), *end)?,
                    _ => return Err("неверный синтаксис диапазона".into()),
                };
                Ok(Datum::Range(span))
            }
            Self::Index(array, indices, origin) => {
                let origin = origin.evaluate(ctx)?.scalar()?.real_scalar()?;
                if origin.fract() != 0. {
                    return Err("ORIGIN должен быть целым".into());
                }
                let datum = array.evaluate(ctx)?;
                let indices = indices
                    .iter()
                    .map(|e| index(e.evaluate(ctx)?.scalar()?, origin))
                    .collect::<Calc<Vec<_>>>()?;
                match datum {
                    Datum::Matrix(array) => {
                        let (row, col) = as_indices(array.rows, array.cols, &indices)?;
                        Ok(array.get(row, col)?.into())
                    }
                    Datum::NestedMatrix(array) => {
                        let (row, col) = as_indices(array.rows, array.cols, &indices)?;
                        if row >= array.rows || col >= array.cols {
                            return Err("индекс за пределами вложенного массива".into());
                        }
                        Ok(array.items[row * array.cols + col].clone())
                    }
                    _ => Err("индексируется только массив".into()),
                }
            }
            Self::Assign(assignment) => assignment.evaluate(ctx),
            Self::Program(stmts) => eval_program(stmts, ctx),
            Self::Symbolic {
                program,
                bindings,
                numeric,
            } => {
                let mut env = std::collections::HashMap::new();
                for (name, source) in bindings {
                    let expr = match source.evaluate(ctx)? {
                        Datum::Scalar(v) if v.dimensionless() && v.imaginary == 0. => crate::symbolic::SymExpr::num(v.number)?,
                        Datum::Symbolic(sr) if sr.domain.is_empty() && sr.column.is_none() =>
                            sr.expr.clone().ok_or_else(|| format!("{name}: нет символьного скаляра"))?,
                        _ => return Err(format!("{name}: нужен действительный безразмерный скаляр для символьной подстановки")),
                    };
                    env.insert(name.clone(), expr);
                }
                let result = program.evaluate(&env)?;
                if *numeric {
                    result.numeric(program.system_row())
                } else {
                    Ok(Datum::Symbolic(Arc::new(result)))
                }
            }
            Self::Calculus(calc) => Ok(calc.evaluate(ctx)?.into()),
            Self::IntegralCall(call) => {
                let Datum::Function(function) = call.function.evaluate(ctx)? else {
                    return Err("integ требует функцию одного аргумента".into());
                };
                let estimate =
                    evaluate_integral(&mut |x| call_unary(&function, x, ctx), &call.integral, ctx)?;
                if call.report_error {
                    estimate.into_pair()
                } else {
                    Ok(estimate.value.into())
                }
            }
            Self::RootInterval(root) => {
                let [a, b] = &root.bounds;
                let tolerance = root.tolerance.evaluate(ctx)?.scalar()?.real_scalar()?;
                if tolerance <= 0. {
                    return Err("root: TOL должен быть положительным числом".into());
                }
                let mut locals = ctx.locals.to_vec();
                let result = solve_root_bracket(
                    a.evaluate(ctx)?.scalar()?,
                    b.evaluate(ctx)?.scalar()?,
                    Some(tolerance.min(1e-5)),
                    ctx,
                    |sample| {
                        set_local(&mut locals, &root.variable, sample.into());
                        root.body
                            .evaluate(&Context {
                                locals: &locals,
                                ..*ctx
                            })?
                            .scalar()
                    },
                )?;
                Ok(result.into())
            }
            Self::SolveBlock(sb) => eval_solve_block(sb, ctx).map(|entry| entry.datum),
        }
    }
}

impl CalculusExpr {
    fn evaluate(&self, ctx: &Context<'_>) -> Calc<Value> {
        let mut locals = ctx.locals.to_vec();
        let sample_index = locals.len();
        locals.push((self.variable.clone(), Value::scalar(0.)?.into()));
        let mut sample = |value: Value| {
            locals[sample_index].1 = value.into();
            self.body
                .evaluate(&Context {
                    locals: &locals,
                    ..*ctx
                })?
                .scalar()
        };
        let scalar = |expr: &Expr| expr.evaluate(ctx)?.scalar();
        match &self.domain {
            CalculusDomain::Derivative { point, order } => {
                let order = order.as_ref().map(scalar).transpose()?;
                numeric_diff(&mut sample, scalar(point)?, order, ctx)
            }
            CalculusDomain::RangeFold { range, op } => {
                let Datum::Range(span) = range.evaluate(ctx)? else {
                    return Err(format!(
                        "«{}» должна быть переменной диапазона",
                        self.variable
                    ));
                };
                fold_range(&mut sample, span, op, ctx)
            }
            CalculusDomain::Integral(integral) => {
                Ok(evaluate_integral(&mut sample, integral, ctx)?.value)
            }
            CalculusDomain::Sum([start, end]) => {
                indexed_fold(&mut sample, scalar(start)?, scalar(end)?, "plus", ctx)
            }
            CalculusDomain::Product([start, end]) => {
                indexed_fold(&mut sample, scalar(start)?, scalar(end)?, "mult", ctx)
            }
        }
    }
}

fn invoke_function(value: Datum, args: &[Expr], ctx: &Context<'_>) -> Calc<Datum> {
    let Datum::Function(function) = value else {
        return Err("имя не является функцией".into());
    };
    if args.len() != function.params.len() || ctx.call_depth >= 32 {
        return Err("неверное число аргументов или слишком много вложенных вызовов".into());
    }
    let params = args
        .iter()
        .map(|arg| arg.evaluate(ctx))
        .collect::<Calc<Vec<_>>>()?;
    function.body.evaluate(&Context {
        params: &params,
        locals: &[],
        call_depth: ctx.call_depth + 1,
        ..*ctx
    })
}

fn call_unary(function: &Function, x: Value, ctx: &Context<'_>) -> Calc<Value> {
    if function.params.len() != 1 || ctx.call_depth >= 32 {
        return Err("требуется функция одного аргумента".into());
    }
    function
        .body
        .evaluate(&Context {
            params: &[x.into()],
            locals: &[],
            call_depth: ctx.call_depth + 1,
            ..*ctx
        })?
        .scalar()
}

// For orders 6..8, shrinking a single stencil quickly amplifies roundoff.
// Compare successive Richardson rows on a geometric grid and retain the
// estimate with the smallest combined truncation and rounding indicator.
fn high_derivative(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    x0: Value,
    weights: &[f64],
    ctx: &Context<'_>,
) -> Calc<Value> {
    let n = weights.len() - 1;
    // Even orders include the centre. Odd orders still require f(x0) to exist.
    ctx.spend(1)?;
    let centre = sample(x0)?;
    let mut previous: Vec<Value> = Vec::new();
    let mut best: Option<(Value, f64)> = None;
    // Cap the initial spacing: for large x, taking a fixed fraction of x
    // can make an oscillating function appear locally constant.
    let mut h = x0.number.abs().clamp(1., 4.) * 0.5;
    // A symmetric stencil alone can return an exact zero at a corner (e.g.
    // odd derivatives of abs at zero). Compare one-sided slopes near x0,
    // cancelling the quadratic term and allowing for subtraction roundoff.
    let delta = h * 1e-5;
    ctx.spend(4)?;
    let mut rise = |step: f64| -> Calc<Value> {
        let near = sample(x0.with_number(x0.number + step)?)?.binary("minus", centre)?;
        let far = sample(x0.with_number(x0.number + 2. * step)?)?.binary("minus", centre)?;
        near.multiply_number(4.)?.binary("minus", far)
    };
    let right = rise(delta)?;
    let left = rise(-delta)?;
    let noise = 64. * f64::EPSILON * centre.magnitude();
    if right.binary("plus", left)?.magnitude()
        > noise + 1e-3 * right.magnitude().max(left.magnitude()).max(delta * delta)
    {
        return Err("diff: не удалось подтвердить точность производной в точке излома".into());
    }
    for _ in 0..24 {
        ctx.spend(weights.len())?;
        let spacing = x0.with_number(h)?;
        let mut scale = 0.;
        let mut estimate = || -> Calc<Value> {
            let terms = weights.iter().enumerate().map(|(i, &weight)| {
                let offset = i as f64 - n as f64 * 0.5;
                let value = if offset == 0. {
                    centre
                } else {
                    sample(x0.with_number(x0.number + offset * h)?)?
                };
                if !value.compatible(centre) {
                    return Err("diff: меняется размерность функции".into());
                }
                let term = value.multiply_number(weight)?;
                scale += term.magnitude();
                Ok(term)
            });
            let mut raw = sum(terms)?;
            for _ in 0..n {
                raw = raw.binary("div", spacing)?;
            }
            Ok(raw)
        };
        let raw = match estimate() {
            Ok(raw) => raw,
            // A wide stencil can reach outside the function's domain.
            // Never extrapolate across a missing row.
            Err(_) => {
                previous.clear();
                h *= std::f64::consts::FRAC_1_SQRT_2;
                continue;
            }
        };
        let rounding = 8. * f64::EPSILON * scale / h.powi(n as i32);
        h *= std::f64::consts::FRAC_1_SQRT_2;
        let mut row = vec![raw];
        for (j, &coarser) in previous.iter().take(4).enumerate() {
            // h² halves at each refinement.
            let delta = row[j].binary("minus", coarser)?;
            row.push(row[j].binary("plus", delta.multiply_number(1. / ((2 << j) - 1) as f64)?)?);
        }
        if row.len() >= 4 {
            let value = row[row.len() - 1];
            let error = value
                .binary("minus", row[row.len() - 2])?
                .magnitude()
                .max(
                    value
                        .binary("minus", previous[previous.len() - 1])?
                        .magnitude(),
                )
                .max(rounding);
            if error.is_finite() && best.is_none_or(|(_, prior)| error < prior) {
                best = Some((value, error));
            }
            if best.is_some_and(|(_, prior)| rounding > 32. * prior) {
                break;
            }
        }
        previous = row;
    }
    match best {
        Some((value, error)) if error <= 1e-4 * value.magnitude().max(1.) => Ok(value),
        _ => Err("diff: не удалось подтвердить точность производной высокого порядка".into()),
    }
}

fn numeric_diff(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    x0: Value,
    order: Option<Value>,
    ctx: &Context<'_>,
) -> Calc<Value> {
    if x0.imaginary != 0. {
        return Err("diff требует действительную точку дифференцирования".into());
    }
    let order = order.map_or(Ok(1.), Value::real_scalar)?;
    let coefficients: &[f64] = match order {
        1. => {
            ctx.spend(4)?;
            return first_derivative(sample, x0);
        }
        2. => &[1., -2., 1.],
        3. => &[-1., 3., -3., 1.],
        4. => &[1., -4., 6., -4., 1.],
        5. => &[-1., 5., -10., 10., -5., 1.],
        6. => &[1., -6., 15., -20., 15., -6., 1.],
        7. => &[-1., 7., -21., 35., -35., 21., -7., 1.],
        8. => &[1., -8., 28., -56., 70., -56., 28., -8., 1.],
        _ => return Err("diff: порядок производной должен быть целым числом от 1 до 8".into()),
    };

    if order >= 5. {
        return high_derivative(sample, x0, coefficients, ctx);
    }

    // Centered differences have error O(h²). Two Richardson stages
    // remove the h² and h⁴ terms. The step balances truncation and rounding.
    ctx.spend(3 * coefficients.len())?;
    let h = x0.number.abs().max(1.) * f64::EPSILON.powf(1. / (order + 6.));
    let mut estimate = |step: f64| {
        let terms = coefficients.iter().enumerate().map(|(index, &weight)| {
            let offset = index as f64 - order * 0.5;
            sample(x0.with_number(x0.number + offset * step)?)?.multiply_number(weight)
        });
        let mut result = sum(terms)?;
        let spacing = x0.with_number(step)?;
        for _ in 0..order as usize {
            result = result.binary("div", spacing)?;
        }
        Ok::<Value, String>(result)
    };
    let coarse = estimate(h)?;
    let mid = estimate(h * 0.5)?;
    let fine = estimate(h * 0.25)?;
    let extrapolate = |small: Value, large: Value, factor| {
        small.binary(
            "plus",
            small.binary("minus", large)?.multiply_number(factor)?,
        )
    };
    extrapolate(
        extrapolate(fine, mid, 1. / 3.)?,
        extrapolate(mid, coarse, 1. / 3.)?,
        1. / 15.,
    )
}

fn first_derivative(sample: &mut impl FnMut(Value) -> Calc<Value>, x0: Value) -> Calc<Value> {
    let h = (x0.number.abs() * 1e-4).max(1e-5);
    let h_val = x0.with_number(h)?;
    let h2_val = x0.with_number(h * 0.5)?;
    let f_plus = sample(x0.with_number(x0.number + h)?)?;
    let f_minus = sample(x0.with_number(x0.number - h)?)?;
    let d1 = f_plus
        .binary("minus", f_minus)?
        .binary("div", h_val.multiply_number(2.)?)?;
    let f_plus2 = sample(x0.with_number(x0.number + h * 0.5)?)?;
    let f_minus2 = sample(x0.with_number(x0.number - h * 0.5)?)?;
    let d2 = f_plus2
        .binary("minus", f_minus2)?
        .binary("div", h2_val.multiply_number(2.)?)?;
    d2.multiply_number(4.)?
        .binary("minus", d1)?
        .multiply_number(1. / 3.)
}

#[derive(Clone, Copy)]
struct Quadrature {
    value: Value,
    // Indicator in the same base units as value. It is not a rigorous bound.
    error: f64,
}

impl Quadrature {
    fn refined(value: Value, prior: Value, scale: f64) -> Calc<Self> {
        let delta = value.binary("minus", prior)?.magnitude();
        Ok(Self {
            value,
            error: delta.max(8. * f64::EPSILON * scale),
        })
    }

    fn plus(self, other: Self) -> Calc<Self> {
        Ok(Self {
            value: self.value.binary("plus", other.value)?,
            // Independent panels may cancel in value, but not in uncertainty.
            error: self.error + other.error,
        })
    }

    fn reversed(self) -> Calc<Self> {
        Ok(Self {
            value: self.value.unary("neg")?,
            ..self
        })
    }

    fn sum(mut estimates: impl Iterator<Item = Calc<Self>>) -> Calc<Self> {
        let first = estimates.next().ok_or("integ: пустой интервал")??;
        estimates.try_fold(first, |acc, item| acc.plus(item?))
    }

    fn into_pair(self) -> Calc<Datum> {
        let values = vec![self.value, self.value.with_number(self.error)?];
        Ok(Datum::Matrix(Arc::new(Matrix::from_values(2, 1, values)?)))
    }
}

fn evaluate_integral(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    integral: &Integral,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    use IntegralBound::{Finite, Infinite};

    let tolerance = integral
        .tolerance
        .evaluate(ctx)?
        .scalar()?
        .real_scalar()
        .map_err(|_| "integ: TOL должен быть действительным безразмерным числом")?;
    if tolerance <= 0. {
        return Err("integ: TOL должен быть положительным числом".into());
    }
    let [start, end] = &integral.bounds;
    let start = start.evaluate(ctx)?;
    let end = end.evaluate(ctx)?;
    let from_finite = matches!(&start, Finite(_));
    if integral.breakpoints.is_some() && !(from_finite && matches!(&end, Finite(_))) {
        return Err("integ: для разбиения нужны два конечных предела".into());
    }
    match (start, end) {
        (Finite(a), Finite(b)) => {
            check_finite_bounds(a, b)?;
            if integral.method == IntegralMethod::Infinite {
                return Err("integ: метод infinite требует бесконечного предела".into());
            }
            if matches!(
                integral.method,
                IntegralMethod::Adaptive | IntegralMethod::Singular
            ) {
                let points = integration_cuts(sample, a, b, integral.breakpoints.as_ref(), ctx)?;
                if !points.is_empty() {
                    return split_integral(sample, a, b, points, tolerance, ctx);
                }
            }
            if a.number == b.number {
                return Ok(Quadrature {
                    value: sample(a)?.binary("mult", b.binary("minus", a)?)?,
                    error: 0.,
                });
            }
            match integral.method {
                IntegralMethod::Adaptive => numeric_integ(sample, a, b, tolerance, ctx),
                IntegralMethod::EqualInterval | IntegralMethod::Oscillating => uniform_integral(
                    sample,
                    a,
                    b,
                    tolerance,
                    integral.method == IntegralMethod::Oscillating,
                    ctx,
                ),
                IntegralMethod::Infinite => unreachable!(),
                IntegralMethod::Singular => singular_endpoints(sample, a, b, tolerance, ctx),
                IntegralMethod::Romberg => romberg_integral(sample, a, b, tolerance, ctx),
            }
        }
        (Finite(a), Infinite { negative }) | (Infinite { negative }, Finite(a)) => {
            let value = infinite_half(sample, a, negative, tolerance, integral.method, ctx)?;
            if from_finite == negative {
                value.reversed()
            } else {
                Ok(value)
            }
        }
        (Infinite { negative: left }, Infinite { negative: right }) if left != right => {
            let zero = Value::scalar(0.)?;
            let negative = infinite_half(sample, zero, true, tolerance, integral.method, ctx)?;
            let positive = infinite_half(sample, zero, false, tolerance, integral.method, ctx)?;
            let value = negative.plus(positive)?;
            if left {
                Ok(value)
            } else {
                value.reversed()
            }
        }
        _ => Err("integ: бесконечные пределы совпадают".into()),
    }
}

// Only isolated arithmetic failures are candidates for an open quadrature
// boundary. A type, domain or evaluation-budget error must stay visible.
fn integration_cuts(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    explicit: Option<&Expr>,
    ctx: &Context<'_>,
) -> Calc<Vec<Value>> {
    let lo = a.number.min(b.number);
    let hi = a.number.max(b.number);
    let mut points = Vec::new();
    if let Some(expr) = explicit {
        match expr.evaluate(ctx)? {
            Datum::Scalar(value) => points.push(value),
            Datum::Matrix(m) if m.rows == 1 || m.cols == 1 => {
                if m.values.len() > 64 {
                    return Err("integ: допускается до 64 точек разбиения".into());
                }
                points.extend_from_slice(&m.values);
            }
            _ => return Err("integ: для разбиения задайте число или вектор".into()),
        }
        for p in &points {
            if p.imaginary != 0. || !a.compatible(*p) || !(lo < p.number && p.number < hi) {
                return Err("integ: точки разбиения должны быть действительными, находиться строго между пределами и иметь их размерность".into());
            }
        }
    }

    // Probe the internal panel boundaries, which Gauss nodes never sample.
    // Include zero explicitly for asymmetric intervals spanning the origin.
    let mut candidates = Vec::with_capacity(8);
    for i in 1..8 {
        let t = i as f64 / 8.;
        candidates.push((1. - t) * lo + t * hi);
    }
    if lo < 0. && hi > 0. && !candidates.contains(&0.) {
        candidates.push(0.);
    }
    for x in candidates {
        if !(lo < x && x < hi) || points.iter().any(|p| p.number == x) {
            continue;
        }
        ctx.spend(1)?;
        let point = a.with_number(x)?;
        if let Err(error) = sample(point) {
            match error.as_str() {
                crate::value::DIVISION_BY_ZERO | crate::value::NONFINITE_RESULT => {
                    points.push(point)
                }
                _ => return Err(error),
            }
        }
    }
    points.sort_by(|x, y| x.number.total_cmp(&y.number));
    points.dedup_by(|x, y| x.number == y.number);
    if b.number < a.number {
        points.reverse();
    }
    Ok(points)
}

fn split_integral(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    points: Vec<Value>,
    tolerance: f64,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    let mut start = a;
    // Do not cancel opposite infinities across a pole. Require convergence
    // on every open segment even when the caller supplied a very loose TOL.
    Quadrature::sum(points.into_iter().chain([b]).map(|end| {
        let result = singular_endpoints(sample, start, end, tolerance.min(1e-3), ctx);
        start = end;
        result
    }))
}

fn singular_endpoints(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    tolerance: f64,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    let half = (b.number - a.number) * 0.5;
    let left = transformed_integral(
        &mut |t| {
            let x = a.with_number(a.number + half * t * t)?;
            sample(x)?.binary("mult", a.with_number(2. * half * t)?)
        },
        tolerance,
        ctx,
    )?;
    let right = transformed_integral(
        &mut |t| {
            let x = b.with_number(b.number - half * t * t)?;
            sample(x)?.binary("mult", b.with_number(2. * half * t)?)
        },
        tolerance,
        ctx,
    )?;
    left.plus(right)
}

fn infinite_half(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    lower: Value,
    negative: bool,
    tolerance: f64,
    method: IntegralMethod,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    if lower.imaginary != 0. {
        return Err("integ: конечная граница должна быть действительной".into());
    }
    let direction = if negative { -1. } else { 1. };
    if method == IntegralMethod::Oscillating {
        return oscillating_tail(sample, lower, direction, tolerance, ctx);
    }
    // Rational map from (0, 1) to a half-line. The Jacobian uses the
    // dimensions of the integration variable even when the anchor is zero.
    let result = transformed_integral(
        &mut |t| {
            let tail = 1. - t;
            let x = lower.with_number(lower.number + direction * t / tail)?;
            let value = sample(x)?;
            if value.imaginary != 0. {
                return Err(
                    "integ: на бесконечном интервале требуется действительная функция".into(),
                );
            }
            value.binary("mult", lower.with_number(1. / (tail * tail))?)
        },
        tolerance,
        ctx,
    );
    match result {
        Err(err) if err == IMPROPER_DIVERGENCE && method == IntegralMethod::Adaptive => {
            oscillating_tail(sample, lower, direction, tolerance, ctx)
        }
        other => other,
    }
}

const IMPROPER_DIVERGENCE: &str = "integ: несобственный интеграл не сошёлся";

/// Fallback for alternating lobes with stable zero spacing and a decaying
/// envelope. All decisions use samples, never the spelling of the function.
fn oscillating_tail(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    lower: Value,
    direction: f64,
    tolerance: f64,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    let mut at = |distance: Value| {
        let v = sample(lower.with_number(lower.number + direction * distance.number)?)?;
        if v.imaginary != 0. {
            return Err("integ: на бесконечном интервале требуется действительная функция".into());
        }
        Ok(v)
    };
    let mut probe = |t| -> Calc<f64> {
        ctx.spend(1)?;
        Ok(at(lower.with_number(t)?)?.number)
    };
    // Bracket and bisect the first two changes of sign away from the endpoint.
    let mut roots = Vec::new();
    let mut last = 0.125;
    let mut previous = probe(last)?;
    for i in 1..=512 {
        let t = 0.125 + i as f64 * 0.25;
        let y = probe(t)?;
        if y == 0. {
            continue;
        }
        if previous != 0. && y.is_sign_positive() != previous.is_sign_positive() {
            let (mut lo, mut hi) = (last, t);
            for _ in 0..48 {
                let mid = 0.5 * (lo + hi);
                if probe(mid)?.is_sign_positive() == previous.is_sign_positive() {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            roots.push(0.5 * (lo + hi));
            if roots.len() == 2 {
                break;
            }
        }
        last = t;
        previous = y;
    }
    let [first, second] = roots.as_slice() else {
        return Err(IMPROPER_DIVERGENCE.into());
    };
    let width = second - first;
    if width < 0.5 || *first > 1.01 * width {
        return Err(IMPROPER_DIVERGENCE.into());
    }
    let mut partial = Vec::new();
    let mut prior_lobe = 0_f64;
    let mut reference = 0.;
    let mut scale = 0.;
    let mut local_error = 0.;
    let mut start = lower.with_number(0.)?;
    for k in 0..64 {
        ctx.spend(2)?;
        let end = lower.with_number(first + k as f64 * width)?;
        let mid = at(lower.with_number(0.5 * (start.number + end.number))?)?;
        let edge = at(end)?;
        if !edge.compatible(mid) || mid.number == 0. || edge.magnitude() > mid.magnitude() * 1e-8 {
            return Err(IMPROPER_DIVERGENCE.into());
        }
        let (coarse, _) = gauss_integral(&mut at, start, end, 8, ctx)?;
        let (lobe, magnitude) = gauss_integral(&mut at, start, end, 16, ctx)?;
        if lobe.number == 0.
            || (k > 0 && lobe.number.is_sign_positive() == prior_lobe.is_sign_positive())
            || (k > 1 && lobe.magnitude() >= prior_lobe.abs())
        {
            return Err(IMPROPER_DIVERGENCE.into());
        }
        if k == 7 {
            reference = lobe.magnitude();
        }
        if k == 31 && lobe.magnitude() > 0.8 * reference {
            return Err(IMPROPER_DIVERGENCE.into());
        }
        scale += magnitude;
        local_error += lobe.binary("minus", coarse)?.magnitude();
        let total = match partial.last() {
            Some(&prior) => lobe.binary("plus", prior)?,
            None => lobe,
        };
        partial.push(total);
        prior_lobe = lobe.number;
        start = end;
    }
    // A small persistent oscillation superimposed on a decaying one can
    // fool the averaging test. Check the envelope far beyond the last sum,
    // at the same phase on geometrically separated lobes.
    ctx.spend(9)?;
    let mut envelope = at(lower.with_number(first + 62.5 * width)?)?;
    for power in 1..=8 {
        let k = 64. * 4_f64.powi(power);
        let remote = at(lower.with_number(first + (k - 1.5) * width)?)?;
        if !remote.compatible(envelope) || remote.magnitude() > 0.8 * envelope.magnitude() {
            return Err(IMPROPER_DIVERGENCE.into());
        }
        envelope = remote;
    }
    // Euler averaging of consecutive partial sums damps the alternating
    // remainder. Compare three disjoint windows before accepting the tail.
    let mut estimates = Vec::new();
    for window in partial[16..].chunks_exact_mut(16) {
        for size in (1..window.len()).rev() {
            for j in 0..size {
                window[j] = window[j]
                    .binary("plus", window[j + 1])?
                    .multiply_number(0.5)?;
            }
        }
        estimates.push(window[0]);
    }
    let value = estimates[2];
    let delta = value
        .binary("minus", estimates[1])?
        .magnitude()
        .max(estimates[1].binary("minus", estimates[0])?.magnitude());
    let error = delta + local_error + 64. * f64::EPSILON * scale;
    if !error.is_finite() || error > tolerance.min(1e-6) * scale {
        return Err(IMPROPER_DIVERGENCE.into());
    }
    Ok(Quadrature { value, error })
}

fn transformed_integral(
    sample: &mut impl FnMut(f64) -> Calc<Value>,
    tolerance: f64,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    let a = Value::scalar(0.)?;
    let b = Value::scalar(1.)?;
    let mut previous: Option<Value> = None;
    let mut stable = 0;
    for level in 0..=9 {
        let (estimate, scale) = gauss_integral(&mut |t| sample(t.number), a, b, 4 << level, ctx)?;
        if let Some(prior) = previous {
            if integral_converges(estimate, prior, scale, tolerance)? {
                stable += 1;
                if stable == 2 {
                    return Quadrature::refined(estimate, prior, scale);
                }
            } else {
                stable = 0;
            }
        }
        previous = Some(estimate);
    }
    Err(IMPROPER_DIVERGENCE.into())
}

fn integral_converges(answer: Value, prior: Value, scale: f64, tolerance: f64) -> Calc<bool> {
    if !scale.is_finite() {
        return Err("integ: численная оценка интеграла вышла за пределы представления".into());
    }
    let delta = answer.binary("minus", prior)?;
    Ok(delta.number.hypot(delta.imaginary) <= tolerance * scale)
}

// Explicit equal intervals use global mesh refinement. For oscillating
// functions confirm the result on a non-nested grid to detect aliasing.
fn uniform_integral(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    tolerance: f64,
    oscillating: bool,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    let (mut previous, _) = gauss_integral(sample, a, b, 4, ctx)?;
    let mut stable = false;
    for level in 0..=9 {
        let panels = 8 << level;
        let (estimate, scale) = gauss_integral(sample, a, b, panels, ctx)?;
        let converged = integral_converges(estimate, previous, scale, tolerance)?;
        if stable && converged {
            if !oscillating {
                return Quadrature::refined(estimate, previous, scale);
            }
            let (check, weight) = gauss_integral(sample, a, b, panels + 1, ctx)?;
            if integral_converges(check, estimate, weight, tolerance)? {
                return Quadrature::refined(check, estimate, weight);
            }
        }
        stable = converged;
        previous = estimate;
    }
    Err("integ: на равномерной сетке интеграл не сошёлся".into())
}

fn numeric_integ(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    tolerance: f64,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    check_finite_bounds(a, b)?;
    if a.number == b.number {
        return Ok(Quadrature {
            value: sample(a)?.binary("mult", b.binary("minus", a)?)?,
            error: 0.,
        });
    }
    // Start from several intervals to avoid basing the global estimate on
    // a single set of samples, then refine only the intervals that need it.
    const PANELS: usize = 8;
    let step = (b.number - a.number) / PANELS as f64;
    Quadrature::sum((0..PANELS).map(|i| {
        let start = a.with_number(a.number + i as f64 * step)?;
        let end = if i + 1 == PANELS {
            b
        } else {
            a.with_number(a.number + (i + 1) as f64 * step)?
        };
        let (coarse, _) = gauss_integral(sample, start, end, 1, ctx)?;
        refine_integral(sample, [start, end], coarse, tolerance, 0, ctx)
    }))
}

fn refine_integral(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    [a, b]: [Value; 2],
    coarse: Value,
    tolerance: f64,
    depth: usize,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    let middle = a.with_number(a.number + (b.number - a.number) * 0.5)?;
    if middle.number == a.number || middle.number == b.number {
        return Err("integ: недостаточно точности для разбиения интервала".into());
    }
    let (left, lscale) = gauss_integral(sample, a, middle, 1, ctx)?;
    let (right, rscale) = gauss_integral(sample, middle, b, 1, ctx)?;
    let estimate = left.binary("plus", right)?;
    if integral_converges(estimate, coarse, lscale + rscale, tolerance)? {
        return Quadrature::refined(estimate, coarse, lscale + rscale);
    }
    if depth >= 18 {
        return Err("integ: адаптивное интегрирование не достигло TOL".into());
    }
    let left = refine_integral(sample, [a, middle], left, tolerance, depth + 1, ctx)?;
    let right = refine_integral(sample, [middle, b], right, tolerance, depth + 1, ctx)?;
    left.plus(right)
}

fn romberg_integral(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    tolerance: f64,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    // Uneven split reduces accidental aliasing on periodic functions.
    let middle = a.with_number(a.number + (b.number - a.number) * 0.3819660112501051)?;
    let left = romberg_segment(sample, a, middle, tolerance, ctx)?;
    let right = romberg_segment(sample, middle, b, tolerance, ctx)?;
    left.plus(right)
}

fn romberg_segment(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    tolerance: f64,
    ctx: &Context<'_>,
) -> Calc<Quadrature> {
    let span = b.number - a.number;
    ctx.spend(2)?;
    let edge_width = a.with_number(span * 0.5)?;
    let left = sample(a)?.binary("mult", edge_width)?;
    let right = sample(b)?.binary("mult", edge_width)?;
    let magnitude = |v: Value| v.number.hypot(v.imaginary);
    let mut scale = magnitude(left) + magnitude(right);
    let mut previous = vec![left.binary("plus", right)?];
    let mut stable = 0;
    for level in 1..=13 {
        let count = 1 << (level - 1);
        ctx.spend(count)?;
        let step = span / ((count * 2) as f64);
        let width = a.with_number(step)?;
        scale *= 0.5;
        let mut trapezoid = previous[0].multiply_number(0.5)?;
        for index in 0..count {
            let x = a.with_number(a.number + (2 * index + 1) as f64 * step)?;
            let term = sample(x)?.binary("mult", width)?;
            scale += magnitude(term);
            trapezoid = trapezoid.binary("plus", term)?;
        }
        let mut row = vec![trapezoid];
        let mut factor = 4.;
        for &prior in &previous {
            let current = *row.last().unwrap();
            let correction = current
                .binary("minus", prior)?
                .multiply_number(1. / (factor - 1.))?;
            row.push(current.binary("plus", correction)?);
            factor *= 4.;
        }
        let estimate = *row.last().unwrap();
        if integral_converges(estimate, *previous.last().unwrap(), scale, tolerance)? {
            stable += 1;
            if stable == 3 {
                return Quadrature::refined(estimate, *previous.last().unwrap(), scale);
            }
        } else {
            stable = 0;
        }
        previous = row;
    }
    Err("integ: метод Ромберга не достиг TOL".into())
}

fn check_finite_bounds(a: Value, b: Value) -> Calc<()> {
    if a.imaginary != 0. || b.imaginary != 0. || !a.compatible(b) {
        return Err(
            "integ: пределы должны быть действительными величинами одной размерности".into(),
        );
    }
    Ok(())
}

fn gauss_integral(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    a: Value,
    b: Value,
    panels: usize,
    ctx: &Context<'_>,
) -> Calc<(Value, f64)> {
    // Composite four-point Gauss–Legendre quadrature.
    const NODES: [f64; 4] = [
        -0.8611363115940526,
        -0.33998104358485626,
        0.33998104358485626,
        0.8611363115940526,
    ];
    const WEIGHTS: [f64; 4] = [
        0.34785484513745385,
        0.6521451548625461,
        0.6521451548625461,
        0.34785484513745385,
    ];
    ctx.spend(panels * NODES.len())?;
    let step = (b.number - a.number) / panels as f64;
    let half = 0.5 * step;
    let mut acc: Option<Value> = None;
    let mut scale = 0.;
    for panel in 0..panels {
        let mid = a.number + (panel as f64 + 0.5) * step;
        for (&node, &weight) in NODES.iter().zip(&WEIGHTS) {
            let x = a.with_number(mid + half * node)?;
            let fx = sample(x)?;
            let term = fx.binary("mult", a.with_number(half * weight)?)?;
            scale += term.number.hypot(term.imaginary);
            acc = Some(match acc {
                Some(sum) => sum.binary("plus", term)?,
                None => term,
            });
        }
    }
    let integral = acc.ok_or("integ: пустой интервал")?;
    Ok((integral, scale))
}

fn indexed_fold(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    start: Value,
    end: Value,
    op: &str,
    ctx: &Context<'_>,
) -> Calc<Value> {
    let s = start.real_scalar()?;
    let e = end.real_scalar()?;
    if s.fract() != 0. || e.fract() != 0. || s > e {
        return Err("пределы суммы или произведения должны быть целыми числами (от <= до)".into());
    }
    let count = (e - s) + 1.;
    if !count.is_finite() || count > MAX_CELLS as f64 {
        return Err("слишком много шагов в сумме или произведении".into());
    }
    fold_range(
        sample,
        Span {
            start: s,
            step: 1.,
            count: count as usize,
        },
        op,
        ctx,
    )
}

fn fold_range(
    sample: &mut impl FnMut(Value) -> Calc<Value>,
    span: Span,
    op: &str,
    ctx: &Context<'_>,
) -> Calc<Value> {
    ctx.spend(span.count)?;
    let mut terms = span.values().map(|x| sample(x?));
    let first = terms.next().ok_or("пустой диапазон")??;
    terms.try_fold(first, |acc, term| acc.binary(op, term?))
}

fn solve_root_guess(function: &Function, guess: Value, ctx: &Context<'_>) -> Calc<Value> {
    if guess.imaginary != 0. {
        return Err("root: начальное приближение должно быть действительным".into());
    }
    let mut x = guess.number;
    let mut fx = call_unary(function, guess, ctx)?;
    if fx.imaginary != 0. {
        return Err("root: функция должна возвращать действительное значение".into());
    }
    let scale = fx.number.abs().max(1.);
    for _ in 0..80 {
        ctx.spend(4)?;
        if fx.number.abs() <= 1e-10 * scale {
            return guess.with_number(x);
        }
        let h = (x.abs() * 1e-6).max(1e-7);
        let fp = call_unary(function, guess.with_number(x + h)?, ctx)?;
        let fm = call_unary(function, guess.with_number(x - h)?, ctx)?;
        if fp.imaginary != 0. || fm.imaginary != 0. {
            return Err("root: функция вернула комплексное значение".into());
        }
        let df = (fp.number - fm.number) / (2. * h);
        if !df.is_finite() || df.abs() < 1e-15 {
            return Err("root: производная близка к нулю, уточните начальное приближение".into());
        }
        let step = fx.number / df;
        let mut factor = 1.0;
        let mut accepted = false;
        for _ in 0..8 {
            let next_x = x - factor * step;
            if next_x.is_finite() {
                if let Ok(next_fx) = call_unary(function, guess.with_number(next_x)?, ctx) {
                    if next_fx.imaginary == 0.
                        && (next_fx.number.abs() < fx.number.abs() || factor < 0.02)
                    {
                        x = next_x;
                        fx = next_fx;
                        accepted = true;
                        break;
                    }
                }
            }
            factor *= 0.5;
        }
        if !accepted {
            x -= step;
            fx = call_unary(function, guess.with_number(x)?, ctx)?;
        }
    }
    if fx.number.abs() <= 1e-7 * scale {
        guess.with_number(x)
    } else {
        Err("root: метод не сошёлся за 80 итераций (проверьте начальное приближение)".into())
    }
}

fn solve_root_bracket(
    a: Value,
    b: Value,
    tolerance: Option<f64>,
    ctx: &Context<'_>,
    mut evaluate: impl FnMut(Value) -> Calc<Value>,
) -> Calc<Value> {
    if a.imaginary != 0. || b.imaginary != 0. || !a.compatible(b) {
        return Err(
            "root: границы интервала должны быть действительными величинами одной размерности"
                .into(),
        );
    }
    let mut left = a.number;
    let mut right = b.number;
    let mut fl = evaluate(a)?;
    let fr = evaluate(b)?;
    if fl.imaginary != 0. || fr.imaginary != 0. || !fl.compatible(fr) {
        return Err(
            "root: функция на границах должна быть действительной одной размерности".into(),
        );
    }
    let residual_tolerance = if tolerance.is_some() { 0. } else { 1e-12 };
    if fl.number.abs() <= residual_tolerance {
        return Ok(a);
    }
    if fr.number.abs() <= residual_tolerance {
        return Ok(b);
    }
    if fl.number.signum() == fr.number.signum() {
        return Err("root: значения функции на концах интервала должны иметь разные знаки".into());
    }
    for _ in 0..100 {
        ctx.spend(2)?;
        let mid = left.midpoint(right);
        let fm = evaluate(a.with_number(mid)?)?;
        if fm.imaginary != 0. || !fm.compatible(fl) {
            return Err(
                "root: функция должна возвращать действительные величины одной размерности".into(),
            );
        }
        let max_width = tolerance.unwrap_or_else(|| 1e-12 * (1. + left.abs() + right.abs()));
        if fm.number.abs() <= residual_tolerance
            || (right - left).abs() <= max_width
            || mid == left
            || mid == right
        {
            return a.with_number(mid);
        }
        if fl.number.signum() == fm.number.signum() {
            left = mid;
            fl = fm;
        } else {
            right = mid;
        }
    }
    if tolerance.is_some() {
        return Err("root: заданный допуск не достигнут за 100 итераций".into());
    }
    a.with_number(left.midpoint(right))
}

fn solve_polyroots(matrix: &Matrix) -> Calc<Datum> {
    if matrix.rows != 1 && matrix.cols != 1 {
        return Err("polyroots требует вектор коэффициентов [c0; c1; ...; cn]".into());
    }
    if matrix.values.iter().any(|v| !v.dimensionless()) {
        return Err("polyroots требует безразмерные коэффициенты".into());
    }
    let mut coeffs: Vec<Complex64> = matrix
        .values
        .iter()
        .map(|v| Complex64::new(v.number, v.imaginary))
        .collect();
    while coeffs.len() > 1 && coeffs.last().is_some_and(|c| c.norm() == 0.) {
        coeffs.pop();
    }
    let degree = coeffs.len().saturating_sub(1);
    if degree == 0 {
        return Err("polyroots: степень полинома должна быть не меньше 1".into());
    }
    if degree > 64 {
        return Err("polyroots поддерживает полиномы степени не выше 64".into());
    }
    let lead = coeffs[degree];
    let monic: Vec<Complex64> = coeffs.into_iter().map(|c| c / lead).collect();
    let radius = 1.0
        + monic[..degree]
            .iter()
            .map(|value| value.norm())
            .fold(0.0f64, f64::max);
    let seed = Complex64::new(0.4, 0.9);
    let mut roots: Vec<Complex64> = (0..degree)
        .map(|k| {
            let mut p = Complex64::new(radius, 0.);
            for _ in 0..k {
                p *= seed;
            }
            p
        })
        .collect();
    let eval_poly = |z: Complex64| -> Complex64 {
        let mut acc = monic[degree];
        for &c in monic[..degree].iter().rev() {
            acc = acc * z + c;
        }
        acc
    };
    let mut converged = false;
    for _ in 0..500 {
        let mut max_delta = 0.0f64;
        for i in 0..degree {
            let zi = roots[i];
            let mut denom = Complex64::new(1., 0.);
            for (j, &zj) in roots.iter().enumerate() {
                if i != j {
                    let diff = zi - zj;
                    if diff.norm() == 0. {
                        denom *= Complex64::new(1e-9, 1e-9);
                    } else {
                        denom *= diff;
                    }
                }
            }
            let delta = eval_poly(zi) / denom;
            roots[i] -= delta;
            max_delta = max_delta.max(delta.norm());
        }
        if max_delta <= 1e-13 {
            converged = true;
            break;
        }
    }
    if !converged {
        let worst = roots
            .iter()
            .map(|&r| eval_poly(r).norm())
            .fold(0.0f64, f64::max);
        if worst > 1e-6 {
            return Err("polyroots: метод не сошёлся к корням с требуемой точностью".into());
        }
    }
    for r in &mut roots {
        if r.im.abs() < 1e-11 * r.re.abs().max(1.) {
            r.im = 0.;
        }
        if r.re.abs() < 1e-13 && r.im == 0. {
            r.re = 0.;
        }
    }
    roots.sort_by(|a, b| a.re.total_cmp(&b.re).then(a.im.total_cmp(&b.im)));
    let values = roots
        .into_iter()
        .map(|z| Value::complex(z.re, z.im))
        .collect::<Calc<Vec<_>>>()?;
    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
        degree, 1, values,
    )?)))
}

fn real_slice_same_dim(values: &[Value], name: &str) -> Calc<Value> {
    let first = *values
        .first()
        .ok_or_else(|| format!("{name}: пустой массив"))?;
    if values
        .iter()
        .any(|v| v.imaginary != 0. || !first.compatible(*v))
    {
        return Err(format!(
            "{name} требует действительные значения одной размерности"
        ));
    }
    Ok(first)
}

fn stat_extremum(values: &[Value], is_max: bool) -> Calc<Value> {
    let first = real_slice_same_dim(values, if is_max { "max" } else { "min" })?;
    let mut best = first.number;
    for v in &values[1..] {
        if is_max {
            best = best.max(v.number);
        } else {
            best = best.min(v.number);
        }
    }
    first.with_number(best)
}

fn stat_median(values: &[Value]) -> Calc<Value> {
    let first = real_slice_same_dim(values, "median")?;
    let mut nums: Vec<f64> = values.iter().map(|v| v.number).collect();
    nums.sort_by(f64::total_cmp);
    let n = nums.len();
    let med = if n % 2 == 1 {
        nums[n / 2]
    } else {
        0.5 * (nums[n / 2 - 1] + nums[n / 2])
    };
    first.with_number(med)
}

fn statistical_groups<'a>(name: &str, args: &'a [Datum]) -> Calc<Vec<&'a [Value]>> {
    args.iter()
        .map(|arg| match arg {
            Datum::Scalar(value) => Ok(std::slice::from_ref(value)),
            Datum::Matrix(matrix) => Ok(matrix.values.as_slice()),
            _ => Err(format!("{name} требует скаляры или массивы")),
        })
        .collect()
}

fn arithmetic_mean(args: &[Datum]) -> Calc<Value> {
    if let [Datum::Range(span)] = args {
        return sum(span.values())?.multiply_number(1. / span.count as f64);
    }
    let groups = statistical_groups("mean", args)?;
    let n: usize = groups.iter().map(|group| group.len()).sum();
    if n == 0 {
        return Err("mean: нет значений".into());
    }
    let values = groups.into_iter().flatten();
    let is_zero = |value: &Value| value.number == 0. && value.imaginary == 0.;
    let Some(unit_anchor) = values.clone().find(|value| !is_zero(value)) else {
        return Value::scalar(0.);
    };
    let weight = 1. / n as f64;
    sum(values.map(|value| {
        if is_zero(value) {
            return unit_anchor.with_number(0.);
        }
        value.multiply_number(weight)
    }))
}

fn stat_dispersion(name: &str, args: &[Datum]) -> Calc<Value> {
    let groups = statistical_groups(name, args)?;
    let values = groups.iter().flat_map(|group| group.iter());
    let first = *values
        .clone()
        .next()
        .ok_or_else(|| format!("{name}: недостаточно элементов для вычисления разброса"))?;
    let origin = Complex64::new(first.number, first.imaginary);
    let offset = |value: &Value| Complex64::new(value.number, value.imaginary) - origin;
    let sample = matches!(name, "Var" | "Stdev");
    let n: usize = groups.iter().map(|group| group.len()).sum();
    let mut offset_mean = Complex64::default();
    for value in values.clone() {
        if !first.compatible(*value) {
            return Err(format!("{name} требует значения одной размерности"));
        }
        offset_mean += offset(value) / n as f64;
    }
    // Mathcad returns zero for a singleton in both population and sample functions.
    let denom = (n - usize::from(sample)).max(1) as f64;
    let variance = values
        .map(|value| (offset(value) - offset_mean).norm_sqr() / denom)
        .sum::<f64>();
    if matches!(name, "stdev" | "Stdev") {
        first.with_number(variance.sqrt())
    } else {
        let unit_sq = first.with_number(1.)?.binary("pow", Value::scalar(2.)?)?;
        unit_sq.with_number(variance)
    }
}

fn scalar_or_column<'a>(name: &str, argument: &'a Datum) -> Calc<(&'a [Value], bool)> {
    match argument {
        Datum::Scalar(value) => Ok((std::slice::from_ref(value), false)),
        Datum::Matrix(vector) if vector.cols == 1 => Ok((&vector.values, true)),
        _ => Err(format!("{name} требует скаляр или вектор-столбец")),
    }
}

fn apply_to_scalars_or_columns(
    name: &str,
    left: &Datum,
    right: &Datum,
    operation: impl Fn(Value, Value) -> Calc<Value>,
) -> Calc<Datum> {
    let (left, left_column) = scalar_or_column(name, left)?;
    let (right, right_column) = scalar_or_column(name, right)?;
    if !left_column && !right_column {
        return Ok(operation(left[0], right[0])?.into());
    }
    if left_column && right_column && left.len() != right.len() {
        return Err(format!("{name} требует векторы одинаковой длины"));
    }
    let rows = left.len().max(right.len());
    let values = (0..rows)
        .map(|i| {
            operation(
                left[if left_column { i } else { 0 }],
                right[if right_column { i } else { 0 }],
            )
        })
        .collect::<Calc<_>>()?;
    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
        rows, 1, values,
    )?)))
}

fn real_matrix_values(matrix: &Matrix) -> Calc<Vec<f64>> {
    matrix
        .values
        .iter()
        .map(|value| value.real_scalar())
        .collect()
}

fn regression_degree(value: Value) -> Calc<usize> {
    let value = value.real_scalar()?;
    let rounded = value.round();
    if value < 1. || value >= MAX_CELLS as f64 || (value - rounded).abs() > 1e-11 * rounded {
        return Err("regress: степень должна быть положительным целым числом".into());
    }
    // Match Mathcad's integer eligibility check followed by truncation.
    Ok(value as usize)
}

fn regression_shape(name: &str, x: &Matrix, y: &Matrix, degree: usize) -> Calc<()> {
    if y.cols != 1 || x.rows != y.rows || x.rows <= degree {
        return Err(format!(
            "{name}: число строк X и вектора-столбца Y должно совпадать и превышать степень"
        ));
    }
    Ok(())
}

fn interpolate(vs: &Matrix, vx: &Matrix, vy: &Matrix, query: &Datum) -> Calc<Value> {
    let coeffs = real_matrix_values(vs)?;
    if coeffs.starts_with(&[3., 3.]) {
        if vs.cols != 1 || coeffs.len() < 4 {
            return Err("interp: неверный вектор коэффициентов regress".into());
        }
        let degree = regression_degree(Value::scalar(coeffs[2])?)?;
        regression_shape("interp", vx, vy, degree)?;
        if vx.rows < coeffs.len() - 3 {
            return Err("interp: число наблюдений меньше числа коэффициентов".into());
        }
        let point = match query {
            Datum::Scalar(x) if vx.cols == 1 => vec![x.real_scalar()?],
            Datum::Matrix(x) if x.cols == 1 && x.rows == vx.cols => real_matrix_values(x)?,
            _ => return Err("interp: ожидается одна координата для каждого столбца X".into()),
        };
        return Value::scalar(crate::engineering::eval_polynomial(
            &coeffs[3..],
            &point,
            degree,
        )?);
    }

    let xs = real_matrix_values(vx)?;
    let ys = real_matrix_values(vy)?;
    let x = query.scalar()?.real_scalar()?;
    Value::scalar(crate::engineering::eval_cspline(&coeffs, &xs, &ys, x)?)
}

fn matrix_norm(values: &[Value]) -> Calc<Value> {
    let first = *values.first().ok_or("norm: пустой массив")?;
    if values.iter().any(|v| !first.compatible(*v)) {
        return Err("norm требует элементы одной размерности".into());
    }
    let sum_sq: f64 = values.iter().map(|v| v.magnitude().powi(2)).sum();
    first.with_number(sum_sq.sqrt())
}

fn linear_interp(vx: &[Value], vy: &[Value], x: Value) -> Calc<Value> {
    if vx.len() < 2 || vx.len() != vy.len() {
        return Err("linterp требует два вектора одинаковой длины (не менее 2 точек)".into());
    }
    let x0 = real_slice_same_dim(vx, "linterp")?;
    let y0 = real_slice_same_dim(vy, "linterp")?;
    if x.imaginary != 0. || !x0.compatible(x) {
        return Err("linterp: размерность аргумента должна совпадать с вектором X".into());
    }
    for pair in vx.windows(2) {
        if pair[1].number <= pair[0].number {
            return Err("linterp: вектор X должен строго возрастать".into());
        }
    }
    let target = x.number;
    let seg = if target <= vx[0].number {
        0
    } else if target >= vx[vx.len() - 1].number {
        vx.len() - 2
    } else {
        let mut idx = 0;
        for i in 0..vx.len() - 1 {
            if target >= vx[i].number && target <= vx[i + 1].number {
                idx = i;
                break;
            }
        }
        idx
    };
    let t = (target - vx[seg].number) / (vx[seg + 1].number - vx[seg].number);
    let y = vy[seg].number + t * (vy[seg + 1].number - vy[seg].number);
    y0.with_number(y)
}

enum Flow {
    Next(Option<Datum>),
    Return(Datum),
    Break,
    Continue,
}

fn set_local(locals: &mut Vec<(String, Datum)>, name: &str, value: Datum) {
    if let Some((_, slot)) = locals.iter_mut().rev().find(|(n, _)| n == name) {
        *slot = value;
    } else {
        locals.push((name.to_owned(), value));
    }
}

fn eval_program(stmts: &[Stmt], ctx: &Context<'_>) -> Calc<Datum> {
    let mut locals = ctx.locals.to_vec();
    match eval_block(stmts, &mut locals, ctx)? {
        Flow::Return(val) | Flow::Next(Some(val)) => Ok(val),
        Flow::Next(None) | Flow::Break | Flow::Continue => {
            Err("программа не вернула значение".into())
        }
    }
}

fn eval_block(stmts: &[Stmt], locals: &mut Vec<(String, Datum)>, ctx: &Context<'_>) -> Calc<Flow> {
    let mut last = None;
    for stmt in stmts {
        ctx.spend(1)?;
        match stmt {
            Stmt::Expr(expr) => {
                let val = expr.evaluate(&Context { locals, ..*ctx })?;
                last = Some(val);
            }
            Stmt::LocalAssign(name, expr) => {
                let val = expr.evaluate(&Context { locals, ..*ctx })?;
                set_local(locals, name, val.clone());
                last = Some(val);
            }
            Stmt::LocalIndexedAssign {
                name,
                indices,
                origin,
                value,
            } => {
                let sub_ctx = Context { locals, ..*ctx };
                let orig = origin.evaluate(&sub_ctx)?.scalar()?.real_scalar()?;
                if orig.fract() != 0. {
                    return Err("ORIGIN должен быть целым".into());
                }
                let idxs = indices
                    .iter()
                    .map(|e| index(e.evaluate(&sub_ctx)?.scalar()?, orig))
                    .collect::<Calc<Vec<_>>>()?;
                let val = value.evaluate(&sub_ctx)?.scalar()?;
                let mut array = match locals
                    .iter()
                    .rev()
                    .find(|(n, _)| n == name)
                    .map(|(_, d)| d.clone())
                {
                    Some(Datum::Matrix(m)) => (*m).clone(),
                    None => Matrix {
                        rows: 0,
                        cols: 0,
                        values: Vec::new(),
                    },
                    _ => {
                        return Err(
                            "индексированное присваивание в программе требует массива".into()
                        )
                    }
                };
                let (row, col) = match idxs.as_slice() {
                    [r, c] => (*r, *c),
                    [i] if array.rows == 1 && array.cols > 1 => (0, *i),
                    [i] if array.cols <= 1 => (*i, 0),
                    [_] => return Err("у матрицы требуются два индекса".into()),
                    _ => return Err("у массива не более двух индексов".into()),
                };
                array.write(row, col, val)?;
                let updated = Datum::Matrix(Arc::new(array));
                set_local(locals, name, updated.clone());
                last = Some(updated);
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let take_then = cond
                    .evaluate(&Context { locals, ..*ctx })?
                    .scalar()?
                    .real_scalar()?
                    != 0.;
                let branch = if take_then { then_branch } else { else_branch };
                match eval_block(branch, locals, ctx)? {
                    Flow::Next(Some(v)) => last = Some(v),
                    Flow::Next(None) => {}
                    flow => return Ok(flow),
                }
            }
            Stmt::For { var, iter, body } => {
                let iterable = iter.evaluate(&Context { locals, ..*ctx })?;
                let items: Vec<Datum> = match iterable {
                    Datum::Range(span) => span
                        .values()
                        .map(|v| v.map(Datum::from))
                        .collect::<Calc<_>>()?,
                    Datum::Matrix(m) => m.values.iter().copied().map(Datum::from).collect(),
                    Datum::NestedMatrix(m) => m.items.clone(),
                    Datum::Scalar(v) => vec![v.into()],
                    Datum::Function(_) | Datum::Symbolic(_) | Datum::Text(_) => {
                        return Err("for требует диапазон, вектор или скаляр".into())
                    }
                };
                for item in items {
                    ctx.spend(1)?;
                    set_local(locals, var, item);
                    match eval_block(body, locals, ctx)? {
                        Flow::Next(Some(v)) => last = Some(v),
                        Flow::Next(None) | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
            }
            Stmt::While { cond, body } => {
                while cond
                    .evaluate(&Context { locals, ..*ctx })?
                    .scalar()?
                    .real_scalar()?
                    != 0.
                {
                    ctx.spend(1)?;
                    match eval_block(body, locals, ctx)? {
                        Flow::Next(Some(v)) => last = Some(v),
                        Flow::Next(None) | Flow::Continue => {}
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                    }
                }
            }
            Stmt::Return(expr) => {
                let val = expr.evaluate(&Context { locals, ..*ctx })?;
                return Ok(Flow::Return(val));
            }
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
        }
    }
    Ok(Flow::Next(last))
}

// XML identifiers cannot contain NUL. Only an internal Odesolve RHS can
// capture the enclosing call's parameters after time and state.
pub(crate) const ODE_STATE_ARG: &str = "\0ode";

fn call_binary(function: &Function, x: Datum, y: Datum, ctx: &Context<'_>) -> Calc<Datum> {
    if function.params.len() > 2
        && function.params[1] == ODE_STATE_ARG
        && function.params.len() == 2 + ctx.params.len()
        && ctx.call_depth < 32
    {
        let mut args = Vec::with_capacity(function.params.len());
        args.extend([x, y]);
        args.extend_from_slice(ctx.params);
        return function.body.evaluate(&Context {
            params: &args,
            locals: &[],
            call_depth: ctx.call_depth + 1,
            ..*ctx
        });
    }
    if function.params.len() != 2 || ctx.call_depth >= 32 {
        return Err("odesolve требует функцию двух аргументов f(x, y)".into());
    }
    function.body.evaluate(&Context {
        params: &[x, y],
        locals: &[],
        call_depth: ctx.call_depth + 1,
        ..*ctx
    })
}

fn ode_add_scaled(y: &Datum, k: &Datum, scale: Value) -> Calc<Datum> {
    let combine = |yv: Value, kv: Value| yv.binary("plus", kv.binary("mult", scale)?);
    match (y, k) {
        (Datum::Scalar(yv), Datum::Scalar(kv)) => Ok(combine(*yv, *kv)?.into()),
        (Datum::Matrix(ym), Datum::Matrix(km)) if ym.rows == km.rows && ym.cols == km.cols => {
            let values = ym
                .values
                .iter()
                .zip(&km.values)
                .map(|(&yv, &kv)| combine(yv, kv))
                .collect::<Calc<_>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                ym.rows, ym.cols, values,
            )?)))
        }
        _ => Err("решатель ОДУ: тип и форма производной должны совпадать с состоянием".into()),
    }
}

fn ode_rk4_step(
    sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
    x: Value,
    y: &Datum,
    h: Value,
) -> Calc<Datum> {
    let k1 = sample(x, y)?;
    let half = h.multiply_number(0.5)?;
    let x_mid = x.binary("plus", half)?;
    let y2 = ode_add_scaled(y, &k1, half)?;
    let k2 = sample(x_mid, &y2)?;
    let y3 = ode_add_scaled(y, &k2, half)?;
    let k3 = sample(x_mid, &y3)?;
    let x_end = x.binary("plus", h)?;
    let y4 = ode_add_scaled(y, &k3, h)?;
    let k4 = sample(x_end, &y4)?;

    let two = Value::scalar(2.)?;
    let combined = ode_add_scaled(&k1, &k2, two)?;
    let combined = ode_add_scaled(&combined, &k3, two)?;
    let combined = ode_add_scaled(&combined, &k4, Value::scalar(1.)?)?;
    ode_add_scaled(y, &combined, h.multiply_number(1. / 6.)?)
}

#[derive(Clone, Copy)]
struct OdeStop {
    component: usize,
    level: Value,
    direction: f64,
}

impl OdeStop {
    fn selected(&self, state: &Datum) -> Calc<Value> {
        ode_components(state)?
            .get(self.component)
            .copied()
            .ok_or_else(|| "odesolve_until: индекс компоненты вне вектора состояния".into())
    }

    fn check(&self, state: Value) -> Calc<()> {
        if !matches!(self.direction, -1. | 0. | 1.) {
            return Err("odesolve_until: направление должно быть −1, 0 или 1".into());
        }
        if !state.compatible(self.level)
            || state.imaginary != 0.
            || self.level.imaginary != 0.
            || !state.number.is_finite()
            || !self.level.number.is_finite()
        {
            return Err(
                "odesolve_until: нужны действительные значения одной размерности с уровнем".into(),
            );
        }
        Ok(())
    }

    fn crossing(&self, a: f64, b: f64) -> bool {
        (self.direction == 0. || (self.direction > 0. && b > a) || (self.direction < 0. && b < a))
            && self.level.number >= a.min(b)
            && self.level.number <= a.max(b)
    }

    // Reintegrate from the last accepted node, never from an interpolated state.
    fn locate(
        &self,
        sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
        start: Value,
        state: &Datum,
        end: Value,
        end_state: &Datum,
    ) -> Calc<Option<(Value, Datum)>> {
        let final_value = self.selected(end_state)?;
        self.check(final_value)?;
        let a = self.selected(state)?.number;
        let b = final_value.number;
        if !self.crossing(a, b) {
            return Ok(None);
        }
        if a == self.level.number {
            return Ok(Some((start, state.clone())));
        }
        if b == self.level.number {
            return Ok(Some((end, end_state.clone())));
        }
        let (mut lo, mut hi) = (start, end);
        let mut hi_state = end_state.clone();
        for _ in 0..64 {
            let mid = lo.with_number(0.5 * lo.number + 0.5 * hi.number)?;
            if mid.number == lo.number || mid.number == hi.number {
                break;
            }
            let mid_state = ode_rk4_step(sample, start, state, mid.binary("minus", start)?)?;
            let point = self.selected(&mid_state)?;
            self.check(point)?;
            if point.number == self.level.number {
                return Ok(Some((mid, mid_state)));
            }
            if (point.number < self.level.number) == (a < b) {
                lo = mid;
            } else {
                hi = mid;
                hi_state = mid_state;
            }
        }
        Ok(Some((hi, hi_state)))
    }
}

enum OdeOutput {
    Until(OdeStop),
    Final,
    Table,
    MathcadTable(OdeMethod<f64, RadauOptions>),
}

fn ode_components(y: &Datum) -> Calc<&[Value]> {
    match y {
        Datum::Scalar(value) => Ok(std::slice::from_ref(value)),
        Datum::Matrix(m) if m.rows == 1 || m.cols == 1 => Ok(&m.values),
        _ => Err("таблица решения ОДУ требует скаляр или вектор состояния".into()),
    }
}

fn ode_column(y: Datum) -> Calc<Datum> {
    if matches!(&y, Datum::Matrix(matrix) if matrix.cols == 1) {
        return Ok(y);
    }
    let values = ode_components(&y)?.to_vec();
    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
        values.len(),
        1,
        values,
    )?)))
}

fn advance_adaptive_ode(
    sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
    mut x: Value,
    target: Value,
    mut y: Datum,
    next_step: &mut f64,
    tolerance: f64,
) -> Calc<Datum> {
    while x.number != target.number {
        let remaining = target.number - x.number;
        let distance = next_step.min(remaining.abs());
        let next = if distance == remaining.abs() {
            target
        } else {
            x.with_number(x.number + distance.copysign(remaining))?
        };
        let h = next.binary("minus", x)?;
        let mid = x.binary("plus", h.multiply_number(0.5)?)?;
        if mid.number == x.number || mid.number == next.number {
            return Err("Rkadapt: невозможно уменьшить шаг до требуемого TOL".into());
        }

        // Two half steps estimate the error of one full RK4 step.
        let coarse = ode_rk4_step(sample, x, &y, h)?;
        let first = ode_rk4_step(sample, x, &y, mid.binary("minus", x)?)?;
        let fine = ode_rk4_step(sample, mid, &first, next.binary("minus", mid)?)?;
        let delta = ode_add_scaled(&fine, &coarse, Value::scalar(-1.)?)?;
        let error = ode_components(&delta)?
            .iter()
            .zip(ode_components(&fine)?)
            .map(|(difference, state)| {
                let magnitude = |v: &Value| v.number.abs().max(v.imaginary.abs());
                magnitude(difference) / magnitude(state).max(1.) / 15.
            })
            .fold(0., f64::max);
        let factor = (0.9 * (tolerance / error).powf(0.2)).clamp(0.2, 4.);
        *next_step = h.number.abs() * factor;
        if error <= tolerance {
            y = ode_add_scaled(&fine, &delta, Value::scalar(1. / 15.)?)?;
            x = next;
        }
    }
    Ok(y)
}

const RADAU_SQRT_6: f64 = 2.449_489_742_783_178;
const RADAU_NODES: [f64; 3] = [(4. - RADAU_SQRT_6) / 10., (4. + RADAU_SQRT_6) / 10., 1.];
const RADAU_TABLE: [[f64; 3]; 3] = [
    [
        (88. - 7. * RADAU_SQRT_6) / 360.,
        (296. - 169. * RADAU_SQRT_6) / 1800.,
        (-2. + 3. * RADAU_SQRT_6) / 225.,
    ],
    [
        (296. + 169. * RADAU_SQRT_6) / 1800.,
        (88. + 7. * RADAU_SQRT_6) / 360.,
        (-2. - 3. * RADAU_SQRT_6) / 225.,
    ],
    [
        (16. - RADAU_SQRT_6) / 36.,
        (16. + RADAU_SQRT_6) / 36.,
        1. / 9.,
    ],
];

#[derive(Clone)]
struct RadauMass {
    rows: Vec<Vec<f64>>,
    null_rows: Vec<Vec<f64>>,
}

#[derive(Clone)]
struct RadauOptions {
    tolerance: f64,
    shooting: bool,
    jacobian: Option<Arc<Function>>,
    mass: Option<RadauMass>,
    constraints: Option<Arc<OdeBlock>>,
}

impl RadauMass {
    fn new(matrix: &Matrix, y: &Datum) -> Calc<Self> {
        let state = ode_components(y)?;
        let n = state.len();
        if matrix.rows != n || matrix.cols != n || n > 32 {
            return Err(
                "Radau: размер матрицы масс должен совпадать с числом компонент состояния".into(),
            );
        }
        let rows = matrix
            .values
            .chunks_exact(n)
            .map(|row| {
                row.iter()
                    .map(|value| value.real_scalar())
                    .collect::<Calc<Vec<_>>>()
            })
            .collect::<Calc<Vec<_>>>()?;
        for (i, row) in rows.iter().enumerate() {
            if row
                .iter()
                .enumerate()
                .any(|(j, &m)| m != 0. && !state[i].compatible(state[j]))
            {
                return Err("Radau: матрица масс связывает компоненты разных размерностей".into());
            }
        }

        // Track the row operations to obtain left-null vectors without
        // inverting the mass matrix or requiring diagonal storage.
        let mut echelon = rows.clone();
        let mut transform: Vec<Vec<f64>> = (0..n)
            .map(|row| {
                (0..n)
                    .map(|column| if row == column { 1. } else { 0. })
                    .collect()
            })
            .collect();
        let scale = rows.iter().flatten().map(|m| m.abs()).fold(0., f64::max);
        let mut rank = 0;
        for column in 0..n {
            let Some(pivot) = (rank..n).max_by(|&a, &b| {
                echelon[a][column]
                    .abs()
                    .total_cmp(&echelon[b][column].abs())
            }) else {
                break;
            };
            if echelon[pivot][column].abs() <= scale * 1e-12 {
                continue;
            }
            echelon.swap(rank, pivot);
            transform.swap(rank, pivot);
            for row in rank + 1..n {
                let factor = echelon[row][column] / echelon[rank][column];
                for j in column..n {
                    echelon[row][j] -= factor * echelon[rank][j];
                }
                for j in 0..n {
                    transform[row][j] -= factor * transform[rank][j];
                }
            }
            rank += 1;
        }
        Ok(Self {
            rows,
            null_rows: transform.split_off(rank),
        })
    }

    fn satisfies_constraints(&self, rhs: &[f64], tolerance: f64) -> bool {
        self.null_rows.iter().all(|row| {
            let residual = row.iter().zip(rhs).map(|(&m, &f)| m * f).sum::<f64>();
            let scale = row
                .iter()
                .zip(rhs)
                .map(|(&m, &f)| (m * f).abs())
                .sum::<f64>();
            residual.is_finite() && scale.is_finite() && residual.abs() <= tolerance * scale.max(1.)
        })
    }

    fn check_initial(&self, x: Value, rhs: &Datum) -> Calc<()> {
        if self.null_rows.is_empty() {
            return Ok(());
        }
        if !x.dimensionless() {
            return Err("Radau: для вырожденной матрицы масс требуется безразмерная задача".into());
        }
        let rhs = ode_components(rhs)?;
        if rhs.len() != self.rows.len() {
            return Err("Radau: число производных не совпадает с размером матрицы масс".into());
        }
        let rhs = rhs
            .iter()
            .map(|value| value.real_scalar())
            .collect::<Calc<Vec<_>>>()?;
        if !self.satisfies_constraints(&rhs, 1e-10) {
            return Err(
                "Radau: начальные данные не удовлетворяют алгебраическим ограничениям".into(),
            );
        }
        Ok(())
    }
}

fn ode_scaled_column(base: &[Value], scale: &[f64], increment: &[f64]) -> Calc<Datum> {
    let values = base
        .iter()
        .zip(scale)
        .zip(increment)
        .map(|((&value, &scale), &delta)| value.with_number(value.number + scale * delta))
        .collect::<Calc<Vec<_>>>()?;
    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
        base.len(),
        1,
        values,
    )?)))
}

fn radau_step(
    sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
    x: Value,
    y: &Datum,
    h: Value,
    options: &RadauOptions,
    ctx: &Context<'_>,
) -> Calc<Option<(Datum, f64)>> {
    let base = ode_components(y)?;
    if base.iter().any(|value| value.imaginary != 0.) || base.len() > 32 {
        return Err("Radau: требуется от 1 до 32 действительных компонент состояния".into());
    }
    let count = base.len();
    let tolerance = options.tolerance;
    let scale: Vec<_> = base
        .iter()
        .map(|value| value.number.abs().max(1.))
        .collect();
    let mass = options.mass.as_ref().map(|mass| {
        mass.rows
            .iter()
            .zip(&scale)
            .map(|(row, &row_scale)| {
                row.iter()
                    .zip(&scale)
                    .map(|(&value, &col_scale)| value * (col_scale / row_scale))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    });
    // Work in dimensionless increments relative to each component, while
    // callbacks receive and return the original physical quantities.
    let mut rates = |at, change: &[f64]| -> Calc<Vec<f64>> {
        let state = ode_scaled_column(base, &scale, change)?;
        let derivative = sample(at, &state)?;
        let values = ode_components(&derivative)?;
        if values.len() != count {
            return Err(
                "Radau: число производных не совпадает с числом компонент состояния".into(),
            );
        }
        values.iter().zip(base).zip(&scale).map(|((&value, &template), &scale)| {
            let increment = value.binary("mult", h)?;
            if increment.imaginary != 0. || !increment.compatible(template) {
                return Err("Radau: производная должна быть действительной и иметь согласованную размерность".into());
            }
            Ok(increment.number / scale)
        }).collect()
    };
    let zero = vec![0.; count];
    let start_rates = rates(x, &zero)?;
    let times = RADAU_NODES.map(|node| x.binary("plus", h.multiply_number(node)?));
    let [t0, t1, t2] = times;
    let times = [t0?, t1?, t2?];
    let mut stages = [zero.clone(), zero.clone(), zero];
    let mut jacobian: Option<(Vec<Vec<f64>>, Vec<Vec<f64>>)> = None;
    // A small starting slope in a boundary shot can grow exponentially.
    // Do not accept zero stages just because this step is locally tiny.
    let convergence = if options.shooting {
        64. * f64::EPSILON
    } else {
        (tolerance * 0.02).clamp(64. * f64::EPSILON, 1e-8)
    };
    for iteration in 0..8 {
        let slopes = [
            rates(times[0], &stages[0])?,
            rates(times[1], &stages[1])?,
            rates(times[2], &stages[2])?,
        ];
        let residual: Vec<_> = (0..3)
            .flat_map(|stage| {
                let slopes = &slopes;
                let guess = &stages[stage];
                let mass = &mass;
                (0..count).map(move |component| {
                    let lhs = mass.as_ref().map_or(guess[component], |matrix| {
                        matrix[component]
                            .iter()
                            .zip(guess)
                            .map(|(&m, &delta)| m * delta)
                            .sum()
                    });
                    (0..3)
                        .map(|other| RADAU_TABLE[stage][other] * slopes[other][component])
                        .sum::<f64>()
                        - lhs
                })
            })
            .collect();
        let constraints_met = options.mass.as_ref().is_none_or(|mass| {
            if mass.null_rows.is_empty() {
                return true;
            }
            slopes.iter().all(|rates| {
                let rhs: Vec<_> = rates
                    .iter()
                    .zip(&scale)
                    .map(|(&rate, &scale)| (rate / h.number) * scale)
                    .collect();
                mass.satisfies_constraints(&rhs, convergence)
            })
        });
        if constraints_met
            && residual.iter().all(|value| {
                *value == 0. || ((!options.shooting || iteration > 0) && value.abs() <= convergence)
            })
        {
            // The embedded rule adds a starting-rate term and preserves
            // quadrature moments through degree two.
            let at_start = RADAU_NODES.map(|node| {
                RADAU_NODES
                    .into_iter()
                    .filter(|&other| other != node)
                    .map(|other| -other / (node - other))
                    .product::<f64>()
            });
            let defect: Vec<_> = (0..count)
                .map(|component| {
                    let extrapolated = (0..3)
                        .map(|stage| at_start[stage] * slopes[stage][component])
                        .sum::<f64>();
                    0.1 * (start_rates[component] - extrapolated)
                })
                .collect();
            let norm = |values: &[f64]| {
                values
                    .iter()
                    .map(|value| {
                        if value.is_finite() {
                            value.abs()
                        } else {
                            f64::INFINITY
                        }
                    })
                    .fold(0., f64::max)
            };
            let error = if let (Some(mass), Some((_, j))) = (&mass, &jacobian) {
                // Convert the embedded residual to a state increment
                // with a shifted mass matrix. This works even if M
                // has no inverse in an index-one system.
                const GAMMA: f64 = 0.274_888_829_595_677;
                let shift = mass
                    .iter()
                    .zip(j)
                    .map(|(mass_row, jac_row)| {
                        mass_row
                            .iter()
                            .zip(jac_row)
                            .map(|(&m, &j)| m - GAMMA * j)
                            .collect()
                    })
                    .collect();
                let Some(error) = solve_linear_f64(shift, defect) else {
                    return Ok(None);
                };
                norm(&error)
            } else {
                norm(&defect)
            };
            if error <= tolerance {
                if let Some(block) = &options.constraints {
                    if !block.consistent_stages(x, base, times, &stages, &scale, ctx)? {
                        return Ok(None);
                    }
                }
            }
            return Ok(Some((ode_scaled_column(base, &scale, &stages[2])?, error)));
        }
        if jacobian.is_none() {
            let mut j = vec![vec![0.; count]; count];
            if let Some(function) = &options.jacobian {
                let Datum::Matrix(jacobian) = call_binary(function, x.into(), y.clone(), ctx)?
                else {
                    return Err("Radau: функция J должна возвращать матрицу Якоби".into());
                };
                if jacobian.rows != count || jacobian.cols != count {
                    return Err(
                        "Radau: размер матрицы Якоби должен совпадать с числом компонент".into(),
                    );
                }
                for row in 0..count {
                    for col in 0..count {
                        let entry = jacobian.get(row, col)?.binary("mult", h)?;
                        let expected = base[row]
                            .with_number(1.)?
                            .binary("div", base[col].with_number(1.)?)?;
                        if entry.imaginary != 0.
                            || (entry.number != 0. && !entry.compatible(expected))
                        {
                            return Err(
                                "Radau: неверная размерность или комплексный элемент матрицы Якоби"
                                    .into(),
                            );
                        }
                        j[row][col] = entry.number * (scale[col] / scale[row]);
                    }
                }
            } else {
                let mut perturbation = vec![0.; count];
                const EPS: f64 = 1e-7;
                for column in 0..count {
                    perturbation[column] = EPS;
                    let shifted = rates(x, &perturbation)?;
                    perturbation[column] = 0.;
                    for row in 0..count {
                        j[row][column] = (shifted[row] - start_rates[row]) / EPS;
                    }
                }
            }
            // Block Newton matrix: diagonal mass blocks minus the
            // Kronecker product of the Radau tableau and the scaled RHS Jacobian.
            let size = 3 * count;
            let matrix = (0..size)
                .map(|row| {
                    (0..size)
                        .map(|col| {
                            let diagonal = if row / count == col / count {
                                mass.as_ref().map_or(if row == col { 1. } else { 0. }, |m| {
                                    m[row % count][col % count]
                                })
                            } else {
                                0.
                            };
                            diagonal
                                - RADAU_TABLE[row / count][col / count]
                                    * j[row % count][col % count]
                        })
                        .collect()
                })
                .collect::<Vec<Vec<f64>>>();
            jacobian = Some((matrix, j));
        }
        ctx.spend((3 * count).pow(3) / 128)?;
        let Some(update) = solve_linear_f64(jacobian.as_ref().unwrap().0.clone(), residual) else {
            return Ok(None);
        };
        for (stage, delta) in stages.iter_mut().zip(update.chunks_exact(count)) {
            for (value, delta) in stage.iter_mut().zip(delta) {
                *value += delta;
                if !value.is_finite() {
                    return Ok(None);
                }
            }
        }
    }
    Ok(None)
}

fn advance_radau(
    sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
    mut x: Value,
    target: Value,
    mut y: Datum,
    next_step: &mut f64,
    options: &RadauOptions,
    ctx: &Context<'_>,
) -> Calc<Datum> {
    while x.number != target.number {
        let remaining = target.number - x.number;
        let distance = next_step.min(remaining.abs());
        let next = if distance == remaining.abs() {
            target
        } else {
            x.with_number(x.number + distance.copysign(remaining))?
        };
        let h = next.binary("minus", x)?;
        if h.number == 0. {
            return Err("Radau: невозможно уменьшить шаг до требуемого допуска".into());
        }
        let estimate = match radau_step(sample, x, &y, h, options, ctx) {
            Err(error) if error == crate::value::NONFINITE_RESULT => None,
            result => result?,
        };
        if let Some((estimate, error)) = estimate {
            let factor = (0.9 * (options.tolerance / error).powf(0.25)).clamp(0.2, 4.);
            *next_step = h.number.abs() * factor;
            if error <= options.tolerance {
                x = next;
                y = estimate;
            }
        } else {
            *next_step = h.number.abs() * 0.25;
        }
    }
    Ok(y)
}

/// Real, dimensionless h*f for the implicit step and stiffness estimate.
fn multistep_rates(derivative: &Datum, h: Value, base: &[Value], scale: &[f64]) -> Calc<Vec<f64>> {
    let values = ode_components(derivative)?;
    if values.len() != base.len() {
        return Err("Adams/BDF: число производных не совпадает с размером состояния".into());
    }
    values
        .iter()
        .zip(base)
        .zip(scale)
        .map(|((&slope, &state), &unit)| {
            let delta = slope.binary("mult", h)?;
            if delta.imaginary != 0. || !delta.compatible(state) {
                return Err(
                    "Adams/BDF: требуется действительная производная согласованной размерности"
                        .into(),
                );
            }
            Ok(delta.number / unit)
        })
        .collect()
}

fn step_jacobian(
    mut rates: impl FnMut(&[f64]) -> Calc<Vec<f64>>,
    at: &[f64],
    current: &[f64],
) -> Calc<Vec<Vec<f64>>> {
    let n = at.len();
    let mut jac = vec![vec![0.; n]; n];
    let mut point = at.to_vec();
    for col in 0..n {
        let eps = 1e-7 * at[col].abs().max(1.);
        point[col] += eps;
        let shifted = rates(&point)?;
        point[col] = at[col];
        for row in 0..n {
            jac[row][col] = (shifted[row] - current[row]) / eps;
        }
    }
    Ok(jac)
}

fn prefer_bdf(
    sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
    t: Value,
    y: &Datum,
    h: Value,
    slope: &Datum,
    implicit: bool,
) -> Calc<bool> {
    let base = ode_components(y)?;
    let scale: Vec<_> = base.iter().map(|v| v.number.abs().max(1.)).collect();
    let current = multistep_rates(slope, h, base, &scale)?;
    let jac = step_jacobian(
        |delta| {
            let state = ode_scaled_column(base, &scale, delta)?;
            multistep_rates(&sample(t, &state)?, h, base, &scale)
        },
        &vec![0.; base.len()],
        &current,
    )?;
    // Hysteresis avoids repeatedly throwing away Adams history near the boundary.
    let norm = jac
        .iter()
        .map(|row| row.iter().map(|x| x.abs()).sum::<f64>())
        .fold(0., f64::max);
    Ok(norm > if implicit { 0.25 } else { 0.65 })
}

/// Backward Euler for the first step, then constant-step BDF2.
/// Solve z = a*h*f(t_next,y+z) + (y-y_prev)/3 in scaled coordinates.
fn bdf_step(
    sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
    next: Value,
    y: &Datum,
    prior: Option<&Datum>,
    h: Value,
    tol: f64,
) -> Calc<Option<Datum>> {
    let base = ode_components(y)?;
    let scale: Vec<_> = base.iter().map(|v| v.number.abs().max(1.)).collect();
    let mut offset = vec![0.; base.len()];
    let weight = if let Some(prior) = prior {
        for (i, old) in ode_components(prior)?.iter().enumerate() {
            offset[i] = (base[i].number - old.number) / scale[i] / 3.;
        }
        2. / 3.
    } else {
        1.
    };
    let mut rates = |delta: &[f64]| {
        let state = ode_scaled_column(base, &scale, delta)?;
        multistep_rates(&sample(next, &state)?, h, base, &scale)
    };
    let mut delta = vec![0.; base.len()];
    let threshold = (tol * 0.01).clamp(64. * f64::EPSILON, 1e-8);
    for iteration in 0..10 {
        let current = rates(&delta)?;
        let residual: Vec<_> = (0..base.len())
            .map(|i| offset[i] + weight * current[i] - delta[i])
            .collect();
        // A small nonzero rate at every node can accumulate over a long grid.
        // Never accept the initial zero increment on tolerance alone.
        if residual
            .iter()
            .all(|v| *v == 0. || (iteration > 0 && v.abs() <= threshold))
        {
            return ode_scaled_column(base, &scale, &delta).map(Some);
        }
        let mut matrix = step_jacobian(&mut rates, &delta, &current)?;
        for (i, row) in matrix.iter_mut().enumerate() {
            for entry in row.iter_mut() {
                *entry *= -weight;
            }
            row[i] += 1.;
        }
        let Some(correction) = solve_linear_f64(matrix, residual) else {
            return Ok(None);
        };
        for (value, change) in delta.iter_mut().zip(correction) {
            *value += change;
        }
    }
    Ok(None)
}

#[derive(Clone, Copy, PartialEq)]
enum Multistep {
    Adams,
    Bdf,
    Auto,
    AutoShot,
}

// Add one weighted increment to the state. Updating y four times can lose
// the last bit of an otherwise exact endpoint, even for a constant slope.
fn adams_advance(y: &Datum, h: Value, slopes: [&Datum; 4], weights: [f64; 4]) -> Calc<Datum> {
    let [a, b, c, d] = slopes.map(ode_components);
    let [a, b, c, d] = [a?, b?, c?, d?];
    let base = ode_components(y)?;
    if [a, b, c, d].iter().any(|v| v.len() != base.len()) {
        return Err("Adams: число производных не совпадает с размером состояния".into());
    }
    let factor = h.multiply_number(1. / 24.)?;
    let values = base
        .iter()
        .enumerate()
        .map(|(i, &state)| {
            let mut sum = a[i].multiply_number(weights[0])?;
            for (slope, weight) in [b, c, d].iter().zip(&weights[1..]) {
                sum = sum.binary("plus", slope[i].multiply_number(*weight)?)?;
            }
            state.binary("plus", sum.binary("mult", factor)?)
        })
        .collect::<Calc<Vec<_>>>()?;
    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
        base.len(),
        1,
        values,
    )?)))
}

/// Each trial uses a uniform internal step. A rejected span can be split
/// without carrying multistep history across a change of step size.
#[derive(Clone, Copy)]
struct OdeSpan<'a> {
    start: Value,
    end: Value,
    // Empty for an internal span ending between two requested output times.
    outputs: &'a [Value],
}

impl<'a> OdeSpan<'a> {
    fn split(self) -> Calc<(Self, Self)> {
        let half = self.outputs.len() / 2;
        let (left, right) = self.outputs.split_at(half);
        let mid = if let Some(&time) = left.last() {
            time
        } else {
            self.start
                .with_number(0.5 * self.start.number + 0.5 * self.end.number)?
        };
        if mid.number == self.start.number || mid.number == self.end.number {
            return Err("Adams/BDF: шаг неразличим при заданной точности".into());
        }
        Ok((
            Self {
                start: self.start,
                end: mid,
                outputs: left,
            },
            Self {
                start: mid,
                end: self.end,
                outputs: right,
            },
        ))
    }
}

struct MultistepTrial {
    states: Vec<Datum>,
    order: i32,
}

impl MultistepTrial {
    // For forced BDF2 the leading error is quadratic in the uniform step.
    // Cancel it before comparing successive estimates on a difficult span.
    fn extrapolate_bdf(&self, coarse: &Self) -> Calc<Self> {
        let states = self
            .states
            .iter()
            .zip(&coarse.states)
            .map(|(fine, coarse)| {
                let diff = ode_add_scaled(fine, coarse, Value::scalar(-1.)?)?;
                ode_add_scaled(fine, &diff, Value::scalar(1. / 3.)?)
            })
            .collect::<Calc<Vec<_>>>()?;
        Ok(Self { states, order: 3 })
    }

    fn error_against(&self, coarse: &Self) -> Calc<f64> {
        // A change of family between grids invalidates the Richardson factor.
        let divisor = if self.order == coarse.order {
            2_f64.powi(self.order) - 1.
        } else {
            1.
        };
        let mut error = 0_f64;
        for (fine, coarse) in self.states.iter().zip(&coarse.states) {
            for (&fine, &coarse) in ode_components(fine)?.iter().zip(ode_components(coarse)?) {
                let delta = fine.binary("minus", coarse)?.magnitude();
                error = error.max(delta / fine.magnitude().max(1.) / divisor);
            }
        }
        Ok(error)
    }
}

fn multistep_trial(
    sample: &mut impl FnMut(Value, &Datum) -> Calc<Datum>,
    span: OdeSpan<'_>,
    initial: &Datum,
    subdivisions: usize,
    tolerance: f64,
    mode: Multistep,
) -> Calc<Option<MultistepTrial>> {
    let OdeSpan {
        start,
        end,
        outputs,
    } = span;
    let steps = outputs.len().max(1);
    let mut states = Vec::with_capacity(steps);
    let count = steps * subdivisions;
    let h = start.with_number((end.number - start.number) / count as f64)?;
    let mut y = initial.clone();
    let mut t = start;
    let mut history = std::collections::VecDeque::with_capacity(4);
    let mut implicit = false;
    let mut used_implicit = false;
    let mut prior = None;
    for i in 1..=count {
        let next = if i == count {
            end
        } else if i % subdivisions == 0 {
            outputs[i / subdivisions - 1]
        } else {
            start.with_number(start.number + i as f64 * h.number)?
        };
        if start.number != end.number && next.number == t.number {
            return Err("Adams/BDF: шаг неразличим при заданной точности".into());
        }
        let before = y.clone();
        if mode != Multistep::Bdf {
            let slope = sample(t, &y)?;
            if matches!(mode, Multistep::Auto | Multistep::AutoShot) {
                implicit = prefer_bdf(sample, t, &y, h, &slope, implicit)?;
            }
            history.push_front(slope);
        } else {
            implicit = true;
        }
        if implicit {
            used_implicit = true;
            history.clear();
            let Some(state) = bdf_step(sample, next, &y, prior.as_ref(), h, tolerance)? else {
                return Ok(None);
            };
            y = state;
        } else if history.len() < 4 {
            y = ode_rk4_step(sample, t, &y, h)?;
        } else {
            let predicted = adams_advance(
                &y,
                h,
                [&history[0], &history[1], &history[2], &history[3]],
                [55., -59., 37., -9.],
            )?;
            let future = sample(next, &predicted)?;
            y = adams_advance(
                &y,
                h,
                [&future, &history[0], &history[1], &history[2]],
                [9., 19., -5., 1.],
            )?;
            history.pop_back();
        }
        prior = Some(before);
        t = next;
        if i % subdivisions == 0 {
            states.push(y.clone());
        }
    }
    Ok(Some(MultistepTrial {
        states,
        order: if used_implicit { 2 } else { 4 },
    }))
}

/// Integrate in order on nested grids. Only accepted spans contribute
/// rows to the result. A rejected span leaves the last accepted state intact.
fn multistep_table(
    function: &Function,
    start: Value,
    initial: &Datum,
    end: Value,
    steps: usize,
    tolerance: f64,
    mode: Multistep,
    ctx: &Context<'_>,
) -> Calc<Datum> {
    if start.imaginary != 0. || end.imaginary != 0. || !start.compatible(end) {
        return Err("Adams/BDF: пределы должны быть действительными и одной размерности".into());
    }
    if !(1..=20_000).contains(&steps) {
        return Err("Adams/BDF: число интервалов должно быть от 1 до 20000".into());
    }
    if tolerance <= 0. {
        return Err("Adams/BDF: TOL должен быть положительным числом".into());
    }
    let initial = ode_column(initial.clone())?;
    let cols = 1 + ode_components(&initial)?.len();
    let rows = steps + 1;
    if rows * cols > MAX_CELLS {
        return Err("Adams/BDF: слишком большая результирующая таблица".into());
    }
    let mut sample = |t: Value, y: &Datum| {
        ctx.spend(cols)?;
        ode_column(call_binary(function, t.into(), y.clone(), ctx)?)
    };
    if mode != Multistep::Adams
        && (cols > 33 || ode_components(&initial)?.iter().any(|v| v.imaginary != 0.))
    {
        return Err("Adams/BDF: требуется от 1 до 32 действительных компонент состояния".into());
    }
    // Compute the requested times once so a local retry cannot shift a node.
    let spacing = (end.number - start.number) / steps as f64;
    let mut outputs = Vec::with_capacity(steps);
    for i in 1..steps {
        outputs.push(start.with_number(start.number + i as f64 * spacing)?);
    }
    outputs.push(end);
    let mut table = Vec::with_capacity(rows * cols);
    table.push(start);
    table.extend_from_slice(ode_components(&initial)?);
    let mut state = initial;
    let mut pending = vec![OdeSpan {
        start,
        end,
        outputs: &outputs,
    }];
    while let Some(span) = pending.pop() {
        let count = span.outputs.len().max(1);
        // Growing modes can invalidate a long trial near its far end.
        // Bound repeated work without changing the user grid or error test.
        if mode == Multistep::AutoShot && count > 32 {
            let (left, right) = span.split()?;
            pending.push(right);
            pending.push(left);
            continue;
        }
        // Share the error allowance between segments. Reserve a small floor
        // for short initial layers where proportional scaling hits roundoff.
        let local_tol = match mode {
            Multistep::Auto | Multistep::AutoShot if start.number != end.number => {
                let fraction = (span.end.number - span.start.number) / (end.number - start.number);
                tolerance * fraction.clamp(1. / 64., 0.25)
            }
            Multistep::Bdf => tolerance * 0.1,
            _ => tolerance,
        };
        let mut subdivisions = 4_usize.div_ceil(count);
        let mut previous = None;
        let mut extrapolated = None;
        loop {
            let trial = multistep_trial(&mut sample, span, &state, subdivisions, local_tol, mode)?;
            if let (Some(fine), Some(coarse)) = (&trial, &previous) {
                let mut accepted = (fine.error_against(coarse)? <= local_tol).then_some(fine);
                if mode == Multistep::Bdf && accepted.is_none() {
                    let estimate = fine.extrapolate_bdf(coarse)?;
                    let converged = match &extrapolated {
                        Some(old) => estimate.error_against(old)? <= local_tol,
                        None => false,
                    };
                    extrapolated = Some(estimate);
                    // The Euler startup can dominate the estimate on short
                    // grids. Require at least 8, 16 and 32 BDF steps before
                    // trusting the third-order comparison.
                    if converged && subdivisions * count >= 32 {
                        accepted = extrapolated.as_ref();
                    }
                }
                if let Some(fine) = accepted {
                    for (&t, y) in span.outputs.iter().zip(&fine.states) {
                        table.push(t);
                        table.extend_from_slice(ode_components(y)?);
                    }
                    state = fine
                        .states
                        .last()
                        .ok_or("Adams/BDF: пустой результат шага")?
                        .clone();
                    break;
                }
            }
            // Isolate rapid changes instead of repeatedly integrating the
            // smooth tail on the smallest step. BDF needs an extra grid
            // comparison before its first extrapolated error is available.
            let split = match mode {
                Multistep::Auto | Multistep::AutoShot => {
                    previous.is_some() && subdivisions * count >= 16
                }
                Multistep::Bdf => subdivisions >= 4 && subdivisions * count >= 64,
                Multistep::Adams => false,
            };
            if trial.is_none() || split {
                let (left, right) = span.split()?;
                pending.push(right);
                pending.push(left);
                break;
            }
            previous = trial;
            subdivisions *= 2;
            if subdivisions * count > 200_000 {
                return Err("Adams/BDF: не удалось достичь TOL на внутренней сетке".into());
            }
        }
    }
    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
        rows, cols, table,
    )?)))
}

fn solve_ode(
    function: &Function,
    x0: Value,
    y0: &Datum,
    x1: Value,
    steps: usize,
    output: OdeOutput,
    ctx: &Context<'_>,
) -> Calc<Datum> {
    if x0.imaginary != 0. || x1.imaginary != 0. || !x0.compatible(x1) {
        return Err("решатель ОДУ: границы должны быть действительными одной размерности".into());
    }
    if steps == 0 || steps > 20_000 {
        return Err("решатель ОДУ: число интервалов должно быть от 1 до 20000".into());
    }
    let mathcad = matches!(output, OdeOutput::MathcadTable(_));
    let final_value = matches!(output, OdeOutput::Final);
    let stop = match output {
        OdeOutput::Until(event) => {
            event.check(event.selected(y0)?)?;
            Some(event)
        }
        _ => None,
    };
    let method = match output {
        OdeOutput::MathcadTable(method) => method,
        _ => OdeMethod::Fixed,
    };
    let mut sample = |x: Value, y: &Datum| {
        ctx.spend(1)?;
        let derivative = call_binary(function, x.into(), y.clone(), ctx)?;
        if mathcad {
            ode_column(derivative)
        } else {
            Ok(derivative)
        }
    };
    let mut y = if mathcad {
        ode_column(y0.clone())?
    } else {
        y0.clone()
    };
    if let OdeMethod::Radau(RadauOptions {
        mass: Some(mass), ..
    }) = &method
    {
        if !mass.null_rows.is_empty() {
            if ode_components(&y)?
                .iter()
                .any(|value| !value.dimensionless() || value.imaginary != 0.)
            {
                return Err("Radau: для вырожденной матрицы масс требуется действительная безразмерная задача".into());
            }
            mass.check_initial(x0, &sample(x0, &y)?)?;
        }
    }
    let step = (x1.number - x0.number) / steps as f64;
    let mut next_step = step.abs();
    let mut table = Vec::new();
    let rows = steps + 1;
    let cols = if final_value {
        0
    } else {
        ode_components(&y)?.len() + 1
    };
    if rows.checked_mul(cols).is_none_or(|n| n > MAX_CELLS) {
        return Err("решатель ОДУ: слишком большая результирующая таблица".into());
    }
    if cols != 0 {
        table.reserve_exact(rows * cols);
        table.push(x0);
        table.extend_from_slice(ode_components(&y)?);
    }
    let mut x = x0;
    if let Some(event) = stop {
        if event.direction == 0. && event.level.number == event.selected(&y)?.number {
            return Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                1, cols, table,
            )?)));
        }
    }
    for index in 1..=steps {
        let next = if index == steps {
            x1
        } else {
            x0.with_number(x0.number + index as f64 * step)?
        };
        y = match &method {
            OdeMethod::Auto(tol) => {
                return multistep_table(function, x0, y0, x1, steps, *tol, Multistep::Auto, ctx)
            }
            OdeMethod::Fixed => {
                let value = ode_rk4_step(&mut sample, x, &y, next.binary("minus", x)?)?;
                if let Some(event) = stop {
                    if let Some((time, hit)) = event.locate(&mut sample, x, &y, next, &value)? {
                        if time.number != x.number {
                            table.push(time);
                            let row = table.len();
                            table.extend_from_slice(ode_components(&hit)?);
                            table[row + event.component] = event.level;
                        }
                        return Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                            table.len() / cols,
                            cols,
                            table,
                        )?)));
                    }
                }
                value
            }
            OdeMethod::Adaptive(tol) => {
                advance_adaptive_ode(&mut sample, x, next, y, &mut next_step, *tol)?
            }
            OdeMethod::Radau(options) => {
                advance_radau(&mut sample, x, next, y, &mut next_step, options, ctx)?
            }
        };
        x = next;
        if cols != 0 {
            table.push(x);
            table.extend_from_slice(ode_components(&y)?);
        }
    }
    if stop.is_some() {
        return Err("odesolve_until: уровень не достигнут в заданном направлении".into());
    }
    if cols == 0 {
        Ok(y)
    } else {
        Ok(Datum::Matrix(Arc::new(Matrix::from_values(
            rows, cols, table,
        )?)))
    }
}

/// Scalar second-order shooting. The two entries in the state are y and y'.
/// The unknown at the start need not be the quantity prescribed at the end.
struct BoundaryShot {
    unknown: usize,
    target_slot: usize,
    target: Value,
}

/// Integrating an unstable trajectory across the entire interval amplifies
/// roundoff. For two prescribed values, shoot toward a common interior node
/// and match both y and y'. Each side uses the requested integration method.
fn match_boundary_shots(
    left: Value,
    right: Value,
    start: Value,
    end: Value,
    steps: usize,
    tol: f64,
    integrate: impl Fn(Vec<Value>, Value, Value, usize, bool) -> Calc<Arc<Matrix>>,
) -> Calc<Arc<Matrix>> {
    let split = steps / 2;
    let span = end.binary("minus", start)?;
    let middle = start.binary("plus", span.multiply_number(split as f64 / steps as f64)?)?;
    let secant = right.binary("minus", left)?.binary("div", span)?;
    let scale = left.number.abs().max(right.number.abs()).max(1.);
    let rate = scale / span.number.abs();
    let shoot = |side: usize, slope: f64, pilot: bool| -> Calc<([f64; 2], Arc<Matrix>)> {
        let (from, y, count) = if side == 0 {
            (start, left, split)
        } else {
            (end, right, steps - split)
        };
        let table = integrate(
            vec![y, secant.with_number(slope * rate)?],
            from,
            middle,
            count,
            pilot,
        )?;
        let value = table.get(table.rows - 1, 1)?;
        let speed = table.get(table.rows - 1, 2)?;
        if value.imaginary != 0.
            || speed.imaginary != 0.
            || !value.compatible(left)
            || !speed.compatible(secant)
        {
            return Err(
                "Odesolve: неверная размерность или комплексное значение в точке стыковки".into(),
            );
        }
        Ok(([value.number / scale, speed.number / rate], table))
    };
    let mut slopes = [secant.number / rate; 2];
    // Estimate both slopes before asking the adaptive solvers to
    // integrate growing modes with very poor initial guesses.
    let mut pilot = true;
    let mut shots = [shoot(0, slopes[0], pilot)?, shoot(1, slopes[1], pilot)?];
    let mut jac = None;
    for _ in 0..10 {
        let gap = [shots[0].0[0] - shots[1].0[0], shots[0].0[1] - shots[1].0[1]];
        if pilot && gap[0].abs().max(gap[1].abs()) <= 1e-5 {
            pilot = false;
            shots = [shoot(0, slopes[0], false)?, shoot(1, slopes[1], false)?];
            continue;
        }
        if !pilot
            && gap[0].abs() <= tol
            && gap[1].abs() <= tol * slopes[0].abs().max(slopes[1].abs()).max(1.)
        {
            let mut rows = Vec::with_capacity((steps + 1) * 3);
            rows.extend_from_slice(&shots[0].1.values);
            // The right shot runs backward. The matching node occurs once.
            for row in shots[1].1.values.chunks_exact(3).rev().skip(1) {
                rows.extend_from_slice(row);
            }
            return Ok(Arc::new(Matrix::from_values(steps + 1, 3, rows)?));
        }
        // Keep the Jacobian for successive corrections unless the local
        // linear approximation stops improving the matching residual.
        if jac.is_none() {
            let mut matrix = vec![vec![0.; 2]; 2];
            for side in 0..2 {
                let delta = 1e-4 * slopes[side].abs().max(1.);
                let (shifted, _) = shoot(side, slopes[side] + delta, pilot)?;
                let sign = if side == 0 { 1. } else { -1. };
                for row in 0..2 {
                    matrix[row][side] = sign * (shifted[row] - shots[side].0[row]) / delta;
                }
            }
            jac = Some(matrix);
        }
        let update = solve_linear_f64(jac.as_ref().unwrap().clone(), gap.to_vec())
            .ok_or("Odesolve: не удалось однозначно определить производные на границах")?;
        for side in 0..2 {
            slopes[side] -= update[side];
            shots[side] = shoot(side, slopes[side], pilot)?;
        }
        let after = (shots[0].0[0] - shots[1].0[0]).hypot(shots[0].0[1] - shots[1].0[1]);
        if after >= 0.5 * gap[0].hypot(gap[1]) {
            jac = None;
        }
    }
    Err("Odesolve: не удалось согласовать значение и производную в точке стыковки".into())
}

impl BoundaryShot {
    fn solve(
        &self,
        initial: &[Value],
        start: Value,
        end: Value,
        steps: usize,
        tol: Option<f64>,
        integrate: impl Fn(Vec<Value>, Value, Value, usize, bool) -> Calc<Arc<Matrix>>,
    ) -> Calc<Arc<Matrix>> {
        let span = end.binary("minus", start)?;
        let guess = initial[self.unknown];
        let scale = self
            .target
            .number
            .abs()
            .max(initial[self.target_slot].number.abs())
            .max(1.);
        let limit = tol.unwrap_or(1e-10).min(1e-8) * scale;
        let trial = |v: f64, pilot: bool| -> Calc<(f64, Arc<Matrix>)> {
            let mut state = initial.to_vec();
            state[self.unknown] = guess.with_number(v)?;
            let table = integrate(state, start, end, steps, pilot)?;
            let actual = table.get(table.rows - 1, 1 + self.target_slot)?;
            if actual.imaginary != 0. || !actual.compatible(self.target) {
                return Err(
                    "Odesolve: неверная размерность или комплексное значение на границе".into(),
                );
            }
            Ok((actual.number - self.target.number, table))
        };
        // Normalize the sensitivity so the test works for either missing
        // value or missing derivative, including dimensional data.
        let unit = if self.unknown == self.target_slot {
            1.
        } else {
            1. / span.number.abs()
        };
        let width = guess.number.abs().max(scale * unit);
        let mut a = guess.number;
        let (mut fa, _) = trial(a, true)?;
        let mut b = a - width * 1e-4_f64.copysign(fa);
        let (mut fb, _) = trial(b, true)?;
        let sensitivity = |a: f64, fa: f64, b: f64, fb: f64| -> Calc<f64> {
            let slope = (fb - fa) / (b - a);
            if !slope.is_finite() || slope.abs() / unit < 1e-7 {
                return Err("Odesolve: граничное условие слабо зависит от начальных данных. Проверьте единственность решения и сетку".into());
            }
            Ok(slope)
        };
        let mut slope = sensitivity(a, fa, b, fb)?;
        if self.target_slot == 0 && self.unknown == 1 && slope.abs() / unit > 1000. && steps >= 2 {
            return match_boundary_shots(
                initial[0],
                self.target,
                start,
                end,
                steps,
                tol.unwrap_or(1e-8).min(1e-7),
                integrate,
            );
        }
        // Trial trajectories do not need the display grid. Avoid repeating
        // thousands of intervals on every Newton/secant iteration.
        for _ in 0..20 {
            if fa.abs() < fb.abs() {
                std::mem::swap(&mut a, &mut b);
                std::mem::swap(&mut fa, &mut fb);
            }
            if fb.abs() <= limit * 0.1 {
                break;
            }
            let step = fb / slope;
            let mut accepted = None;
            for k in 0..10 {
                let v = b - step * 0.5_f64.powi(k);
                if v == b {
                    break;
                }
                let (error, _) = trial(v, true)?;
                if error.abs() < fb.abs() {
                    accepted = Some((v, error));
                    break;
                }
            }
            let Some((v, error)) = accepted else {
                break;
            };
            a = b;
            fa = fb;
            b = v;
            fb = error;
            slope = sensitivity(a, fa, b, fb)?;
        }
        // Only a trajectory computed with the requested solver and grid
        // may be published. Correct any pilot discretization error there.
        let (mut error, mut table) = trial(b, false)?;
        for _ in 0..8 {
            if error.abs() <= limit {
                return Ok(table);
            }
            let next = b - error / slope;
            if next == b {
                break;
            }
            let (new_error, next_table) = trial(next, false)?;
            if new_error.abs() <= limit {
                return Ok(next_table);
            }
            slope = sensitivity(b, error, next, new_error)?;
            b = next;
            error = new_error;
            table = next_table;
        }
        Err("Odesolve: метод стрельбы не согласовал граничные условия. Проверьте сетку и значения на концах".into())
    }
}

impl OdeBlock {
    fn dae_mass(
        &self,
        x: Value,
        state: &mut [Value],
        ctx: &Context<'_>,
    ) -> Calc<Option<RadauMass>> {
        if self.algebraic_slots.is_empty() {
            return Ok(None);
        }
        if !x.dimensionless() || state.iter().any(|value| value.real_scalar().is_err()) {
            return Err("Odesolve: для алгебраических ограничений требуется действительная безразмерная задача".into());
        }
        if let Some(path) = &self.prescribed {
            path.set_state(self, x, state, true, ctx)?;
            let z = self.algebraic_slots[0];
            let specified = state[z].number;
            if path.solve_affine(self, x, state, ctx)? {
                if self.initials[z].is_some()
                    && (specified - state[z].number).abs() > 1e-10 * state[z].number.abs().max(1.)
                {
                    return Err(format!("Odesolve: начальное значение алгебраической переменной не согласовано с производной траектории. Ожидалось {}, задано {specified}", state[z].number));
                }
            } else {
                self.constrain(x, state, None, ctx)?;
            }
            return Ok(None);
        }
        let n = state.len();
        let algebraic = |slot: usize| self.algebraic_slots.contains(&slot);
        let rows = (0..n)
            .map(|row| {
                (0..n)
                    .map(|col| {
                        if row == col && !algebraic(row) {
                            1.
                        } else {
                            0.
                        }
                    })
                    .collect()
            })
            .collect();
        let null_rows = self
            .algebraic_slots
            .iter()
            .map(|&row| (0..n).map(|col| if row == col { 1. } else { 0. }).collect())
            .collect();
        let mass = RadauMass { rows, null_rows };
        self.constrain(x, state, None, ctx)?;
        Ok(Some(mass))
    }

    fn constraint_values(&self, x: Value, state: &[Value], ctx: &Context<'_>) -> Calc<Vec<f64>> {
        let input = Datum::Matrix(Arc::new(Matrix::from_values(
            state.len(),
            1,
            state.to_vec(),
        )?));
        // The compiled RHS is a column of differential and algebraic
        // expressions. Only the latter are needed for branch checks.
        let Expr::Matrix(_, 1, rows) = &self.rhs.body else {
            return Err("Odesolve: неверная форма системы ограничений".into());
        };
        if ctx.call_depth >= 32 {
            return Err("Odesolve: слишком много вложенных вызовов".into());
        }
        let scope = Context {
            params: &[x.into(), input],
            locals: &[],
            call_depth: ctx.call_depth + 1,
            ..*ctx
        };
        if let Some(path) = &self.prescribed {
            return path.residual(self, x, rows, &scope);
        }
        self.algebraic_slots
            .iter()
            .map(|&slot| rows[slot].evaluate(&scope)?.scalar()?.real_scalar())
            .collect()
    }

    fn constraint_jacobian(
        &self,
        x: Value,
        state: &[Value],
        ctx: &Context<'_>,
    ) -> Calc<Vec<Vec<f64>>> {
        let m = self.algebraic_slots.len();
        let mut jacobian = vec![vec![0.; m]; m];
        let mut perturbed = state.to_vec();
        for (col, &slot) in self.algebraic_slots.iter().enumerate() {
            let value = state[slot].number;
            let step = f64::EPSILON.sqrt() * value.abs().max(1.);
            perturbed[slot] = state[slot].with_number(value + step)?;
            // A one-sided difference invents a nonzero slope at a double
            // root, e.g. z² = x² at the origin.
            let plus = self.constraint_values(x, &perturbed, ctx)?;
            perturbed[slot] = state[slot].with_number(value - step)?;
            let minus = self.constraint_values(x, &perturbed, ctx)?;
            perturbed[slot] = state[slot];
            for row in 0..m {
                jacobian[row][col] = (plus[row] - minus[row]) / (2. * step);
            }
        }
        Ok(jacobian)
    }

    // Reject a Newton iterate if its algebraic Jacobian changes too much
    // relative to the last accepted point. A sign test on z itself would
    // reject perfectly regular branches that pass through zero.
    fn local_jacobian(
        reference: &[Vec<f64>],
        current: &[Vec<f64>],
        ctx: &Context<'_>,
    ) -> Calc<bool> {
        let m = reference.len();
        let mut row_norms = vec![0.; m];
        ctx.spend(m.pow(4) / 128)?;
        for j in 0..m {
            let change = (0..m).map(|i| current[i][j] - reference[i][j]).collect();
            let relative = solve_linear_f64(reference.to_vec(), change)
                .ok_or("Odesolve: вырожденная матрица ограничений на выбранной ветви")?;
            for (norm, entry) in row_norms.iter_mut().zip(relative) {
                *norm += entry.abs();
                if *norm >= 0.9 {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    // With no reference we are solving the initial conditions. Explicit
    // coordinates stay fixed there. Later all algebraic coordinates may move.
    fn constrain(
        &self,
        x: Value,
        state: &mut [Value],
        reference: Option<&[Vec<f64>]>,
        ctx: &Context<'_>,
    ) -> Calc<Option<Vec<Vec<f64>>>> {
        let initial = reference.is_none();
        let residual = |values: &[Value]| self.constraint_values(x, values, ctx);
        let norm = |r: &[f64]| r.iter().map(|v| v.abs()).fold(0., f64::max);
        let missing = !initial
            || self
                .algebraic_slots
                .iter()
                .any(|&slot| self.initials[slot].is_none());
        let mut r = residual(state)?;
        if !missing && norm(&r) > 1e-10 {
            return Err(
                "Odesolve: начальные данные не удовлетворяют алгебраическим ограничениям".into(),
            );
        }
        for _ in 0..32 {
            let jacobian = self.constraint_jacobian(x, state, ctx)?;
            if let Some(previous) = reference {
                if !Self::local_jacobian(previous, &jacobian, ctx)? {
                    return Ok(None);
                }
            }
            let delta = solve_linear_f64(jacobian.clone(), r.iter().map(|v| -v).collect())
                .ok_or_else(|| if self.prescribed.is_some() {
                    "Odesolve: после дифференцирования траектории не удалось однозначно определить алгебраическую переменную. Проверьте уравнение и начальное значение"
                } else if self.hidden_constraint() {
                    "Odesolve: ограничение не содержит независимой алгебраической переменной. Возможен высокий индекс ДАУ. Поддерживаются системы индекса 1 или одна заданная траектория x(t) = h(t) с одной алгебраической переменной"
                } else {
                    "Odesolve: вырожденная матрица ограничений. Для системы индекса 1 проверьте начальное приближение и разделение корней"
                })?;
            // A small residual alone can hide a large coordinate error
            // near a multiple root of a differentiated constraint.
            let accurate = self.prescribed.is_none()
                || delta[0].abs() <= 1e-11 * state[self.algebraic_slots[0]].number.abs().max(1.);
            if (!missing || norm(&r) <= 1e-11) && accurate {
                if self.prescribed.is_some() && jacobian[0][0].abs() < 1e-6 {
                    let slot = self.algebraic_slots[0];
                    let mut probe = state.to_vec();
                    let value = state[slot].number;
                    let h = f64::EPSILON.sqrt() * value.abs().max(1.);
                    probe[slot] = Value::scalar(value + h)?;
                    let right = residual(&probe)?[0] - r[0];
                    probe[slot] = Value::scalar(value - h)?;
                    let left = r[0] - residual(&probe)?[0];
                    if right.signum() != left.signum() || right == 0. || left == 0. {
                        return Err("Odesolve: вырожденная производная ограничения на заданной траектории. Проверьте разделение корней".into());
                    }
                }
                return Ok(Some(jacobian));
            }
            // Damped Newton step on omitted coordinates only. Explicit values
            // are fixed, including in trial evaluations.
            let mut accepted = false;
            for k in 0..16 {
                let mut trial = state.to_vec();
                for (&slot, &step) in self.algebraic_slots.iter().zip(&delta) {
                    if !initial || self.initials[slot].is_none() {
                        trial[slot] =
                            state[slot].with_number(state[slot].number + step * 0.5_f64.powi(k))?;
                    }
                }
                if let Ok(next) = residual(&trial) {
                    if norm(&next) < norm(&r) {
                        state.copy_from_slice(&trial);
                        r = next;
                        accepted = true;
                        break;
                    }
                }
            }
            if !accepted {
                break;
            }
        }
        if !initial {
            return Ok(None);
        }
        Err("Odesolve: не удалось согласовать начальные данные. Задайте начальные значения алгебраических переменных явно".into())
    }

    // Two distinct roots of a cubic can have the same derivative. Check
    // the chord as well as the endpoint to detect a skipped middle root.
    fn local_chord(
        &self,
        x: Value,
        state: &[Value],
        next_time: Value,
        next: &[Value],
        reference: &[Vec<f64>],
        ctx: &Context<'_>,
    ) -> Calc<bool> {
        let mid = x.with_number(0.5 * x.number + 0.5 * next_time.number)?;
        let mut center = state
            .iter()
            .zip(next)
            .map(|(&a, b)| a.with_number(0.5 * a.number + 0.5 * b.number))
            .collect::<Calc<Vec<_>>>()?;
        if let Some(path) = &self.prescribed {
            path.set_state(self, mid, &mut center, false, ctx)?;
        }
        let jac = self.constraint_jacobian(mid, &center, ctx)?;
        Self::local_jacobian(reference, &jac, ctx)
    }

    fn consistent_stages(
        &self,
        x: Value,
        base: &[Value],
        times: [Value; 3],
        stages: &[Vec<f64>; 3],
        scale: &[f64],
        ctx: &Context<'_>,
    ) -> Calc<bool> {
        let mut state = base.to_vec();
        let mut time = x;
        for (next_time, delta) in times.into_iter().zip(stages) {
            let next = ode_scaled_column(base, scale, delta)?;
            let next = ode_components(&next)?;
            // A short chord close to the constraint needs only a residual
            // probe. Use one third: the midpoint can itself be a cubic root.
            let small = state
                .iter()
                .zip(next)
                .zip(scale)
                .all(|((a, b), s)| (a.number - b.number).abs() <= 0.05 * s);
            let near = if small {
                let t = time.with_number(time.number + (next_time.number - time.number) / 3.)?;
                let probe = state
                    .iter()
                    .zip(next)
                    .map(|(&a, b)| a.with_number(a.number + (b.number - a.number) / 3.))
                    .collect::<Calc<Vec<_>>>()?;
                self.constraint_values(t, &probe, ctx)?
                    .iter()
                    .all(|v| v.abs() <= 1e-5)
            } else {
                false
            };
            if !near {
                let jac = self.constraint_jacobian(time, &state, ctx)?;
                if !self.local_chord(time, &state, next_time, next, &jac, ctx)? {
                    return Ok(false);
                }
                let next_jac = self.constraint_jacobian(next_time, next, ctx)?;
                if !Self::local_jacobian(&jac, &next_jac, ctx)? {
                    return Ok(false);
                }
            }
            time = next_time;
            state.copy_from_slice(next);
        }
        Ok(true)
    }

    // Continue a regular algebraic root along the same linear differential
    // interpolation that is visible to the other solution functions.
    fn project_branch(
        &self,
        start: Value,
        initial: &[Value],
        at: Value,
        target: &mut [Value],
        ctx: &Context<'_>,
    ) -> Calc<()> {
        if let Some(path) = &self.prescribed {
            if path.solve_affine(self, at, target, ctx)? {
                return Ok(());
            }
        }
        let mut state = initial.to_vec();
        let mut time = start;
        let mut residual = self.constraint_values(time, &state, ctx)?;
        let mut jac = self.constraint_jacobian(time, &state, ctx)?;
        let mut step = 1_f64;
        let mut position = 0_f64;
        while position < 1. {
            let remaining = 1. - position;
            let along = |fraction: f64| -> Calc<(Value, Vec<Value>)> {
                let t = if fraction == 1. {
                    at
                } else {
                    time.with_number(time.number + (at.number - time.number) * fraction)?
                };
                let mut next = state.clone();
                if let Some(path) = &self.prescribed {
                    path.set_state(self, t, &mut next, false, ctx)?;
                    return Ok((t, next));
                }
                for (i, value) in next.iter_mut().enumerate() {
                    if !self.algebraic_slots.contains(&i) {
                        *value = if fraction == 1. {
                            target[i]
                        } else {
                            value.with_number(
                                value.number + (target[i].number - value.number) * fraction,
                            )?
                        };
                    }
                }
                Ok((t, next))
            };
            // Differentiate the constraint along the prescribed path with
            // algebraic coordinates held fixed: J_z * dz/ds = -dF/ds.
            let eps = f64::EPSILON.sqrt();
            let (probe_time, probe) = along(eps)?;
            let changed = self.constraint_values(probe_time, &probe, ctx)?;
            let rhs = residual
                .iter()
                .zip(changed)
                .map(|(r, p)| (r - p) / eps)
                .collect();
            let tangent = solve_linear_f64(jac.clone(), rhs)
                .ok_or("Odesolve: вырожденная матрица ограничений на выбранной ветви")?;
            loop {
                step = step.min(remaining);
                let fraction = step / remaining;
                let (next_time, mut next) = along(fraction)?;
                if next_time.number == time.number || position + step == position {
                    if self.prescribed.is_some() {
                        return Err(format!("Odesolve: не удалось продолжить ветвь заданной траектории около t = {}. Проверьте разделение корней и ограничения", time.number));
                    }
                    return Err("Odesolve: не удалось продолжить ветвь между узлами. Уточните сетку и проверьте ограничения".into());
                }
                for (&slot, slope) in self.algebraic_slots.iter().zip(&tangent) {
                    next[slot] = state[slot].with_number(state[slot].number + fraction * slope)?;
                }
                if !self.local_chord(time, &state, next_time, &next, &jac, ctx)? {
                    step *= 0.5;
                    continue;
                }
                if let Some(new_jac) = self.constrain(next_time, &mut next, Some(&jac), ctx)? {
                    if step == remaining {
                        target.copy_from_slice(&next);
                        return Ok(());
                    }
                    time = next_time;
                    state = next;
                    jac = new_jac;
                    residual = self.constraint_values(time, &state, ctx)?;
                    position += step;
                    step *= 2.;
                    break;
                }
                step *= 0.5;
            }
        }
        Err("Odesolve: не удалось согласовать ограничения между узлами".into())
    }

    fn evaluate(self: &Arc<Self>, ctx: &Context<'_>) -> Calc<CachedValue> {
        let scalar = |expr: &Expr| expr.evaluate(ctx)?.scalar();
        let end = scalar(&self.end)?;
        let mut initial_values = Vec::with_capacity(self.initials.len());
        let mut points = Vec::with_capacity(self.initials.len());
        for initial in &self.initials {
            if let Some((x, y)) = initial {
                points.push(Some(scalar(x)?));
                initial_values.push(scalar(y)?);
            } else {
                points.push(None);
                initial_values.push(Value::scalar(1.)?);
            }
        }
        let count = initial_values.len();
        let mut x0 = points
            .iter()
            .flatten()
            .copied()
            .next()
            .ok_or("Odesolve: нет начальной точки")?;
        let mut boundary = None;
        if count == 2 && self.result_slots.len() == 1 && self.algebraic_slots.is_empty() {
            let (other, other_value, other_slot) = if let Some((x, y)) = &self.boundary_value {
                (scalar(x)?, scalar(y)?, 0)
            } else {
                (
                    points[1].ok_or("Odesolve: нет начальной производной")?,
                    initial_values[1],
                    1,
                )
            };
            if self.boundary_value.is_some() || other.number != x0.number {
                if [x0, other, end]
                    .iter()
                    .any(|t| t.imaginary != 0. || !t.compatible(end))
                {
                    return Err("Odesolve: точки краевой задачи должны быть действительными и одной размерности".into());
                }
                if x0.number == other.number {
                    return Err("Odesolve: повтор начального условия. Для краевой задачи нужны две разные точки".into());
                }
                let (known_slot, known, target_slot, target) = if other.number == end.number {
                    (0, initial_values[0], other_slot, other_value)
                } else if x0.number == end.number {
                    x0 = other;
                    (other_slot, other_value, 0, initial_values[0])
                } else {
                    return Err("Odesolve: начальные условия должны иметь общую действительную точку либо одно условие должно совпадать с концом интервала".into());
                };
                if known.imaginary != 0. || target.imaginary != 0. {
                    return Err("Odesolve: требуются действительные граничные значения".into());
                }
                let span = end.binary("minus", x0)?;
                let unknown = 1 - known_slot;
                initial_values[known_slot] = known;
                initial_values[unknown] = match (known_slot, target_slot) {
                    (0, 0) => target.binary("minus", known)?.binary("div", span)?,
                    (0, 1) => target,
                    (1, 0) => target.binary("minus", known.binary("mult", span)?)?,
                    _ => {
                        return Err("Odesolve: нужны значения функции хотя бы на одном конце".into())
                    }
                };
                boundary = Some(BoundaryShot {
                    unknown,
                    target_slot,
                    target,
                });
            }
        }
        if boundary.is_none()
            && points
                .iter()
                .flatten()
                .any(|at| at.imaginary != 0. || !x0.compatible(*at) || x0.number != at.number)
        {
            return Err(
                "Odesolve: начальные условия должны иметь общую действительную точку".into(),
            );
        }
        let tolerance = |value: &Expr| -> Calc<f64> {
            let tol = scalar(value)?.real_scalar()?;
            if tol <= 0. {
                return Err("Odesolve: TOL должен быть положительным числом".into());
            }
            Ok(tol)
        };
        let circle = if let OdeMethod::Radau(tol) = &self.method {
            circle::Circle::detect(self, &initial_values, tolerance(tol)?, ctx)?.map(Arc::new)
        } else {
            None
        };
        let method = match &self.method {
            OdeMethod::Fixed => OdeMethod::Fixed,
            OdeMethod::Auto(tol) => OdeMethod::Auto(tolerance(tol)?),
            OdeMethod::Adaptive(tol) => OdeMethod::Adaptive(tolerance(tol)?),
            OdeMethod::Radau(tol) => OdeMethod::Radau(RadauOptions {
                tolerance: tolerance(tol)?,
                jacobian: None,
                shooting: boundary.is_some(),
                mass: if circle.is_some() {
                    None
                } else {
                    self.dae_mass(x0, &mut initial_values, ctx)?
                },
                constraints: (!self.algebraic_slots.is_empty()).then(|| self.clone()),
            }),
        };
        let steps = index(scalar(&self.intervals)?, 0.)?;
        if !(1..=20_000).contains(&steps) {
            return Err("Odesolve: число интервалов должно быть от 1 до 20000".into());
        }
        let integrate = |state: Vec<Value>, x0: Value, end: Value, steps: usize, pilot: bool| {
            let (steps, solver) = if pilot {
                (128, OdeMethod::Fixed)
            } else {
                (steps, method.clone())
            };
            let init = Datum::Matrix(Arc::new(Matrix::from_values(count, 1, state)?));
            let result = match (&solver, boundary.is_some()) {
                (OdeMethod::Auto(tol), true) => multistep_table(
                    &self.rhs,
                    x0,
                    &init,
                    end,
                    steps,
                    *tol,
                    Multistep::AutoShot,
                    ctx,
                ),
                _ => solve_ode(
                    &self.rhs,
                    x0,
                    &init,
                    end,
                    steps,
                    OdeOutput::MathcadTable(solver),
                    ctx,
                ),
            };
            let Datum::Matrix(table) = result? else {
                return Err("Odesolve: не получена таблица решения".into());
            };
            Ok(table)
        };
        let table = if let Some(model) = &circle {
            model.table(x0, end, &initial_values, steps, ctx)?
        } else if self.prescribed.is_some() {
            self.prescribed_table(x0, end, initial_values, steps, ctx)?
        } else if let Some(problem) = &boundary {
            let tol = match &method {
                OdeMethod::Fixed => None,
                OdeMethod::Auto(tol) | OdeMethod::Adaptive(tol) => Some(*tol),
                OdeMethod::Radau(options) => Some(options.tolerance),
            };
            problem.solve(&initial_values, x0, end, steps, tol, integrate)?
        } else {
            integrate(initial_values, x0, end, steps, false)?
        };
        let outputs: Vec<_> = self
            .result_slots
            .iter()
            .map(|&slot| {
                Datum::Function(Arc::new(Function {
                    params: vec![self.variable.clone()],
                    body: Expr::OdeSample(
                        table.clone(),
                        slot + 1,
                        if let Some(model) = &circle {
                            OdeInterpolation::Circle(model.clone())
                        } else if boundary.is_some() {
                            OdeInterpolation::Hermite
                        } else if self.prescribed.is_some() || self.algebraic_slots.contains(&slot)
                        {
                            OdeInterpolation::Algebraic(self.clone())
                        } else {
                            OdeInterpolation::Linear
                        },
                    ),
                }))
            })
            .collect();
        let datum = if outputs.len() == 1 {
            outputs[0].clone()
        } else if outputs.len() == count {
            Datum::Matrix(table)
        } else {
            let cols = outputs.len() + 1;
            let mut rows = Vec::with_capacity(table.rows * cols);
            for row in table.values.chunks_exact(table.cols) {
                rows.push(row[0]);
                rows.extend(self.result_slots.iter().map(|&slot| row[slot + 1]));
            }
            Datum::Matrix(Arc::new(Matrix::from_values(table.rows, cols, rows)?))
        };
        Ok(CachedValue {
            datum,
            solver_error: None,
            outputs,
        })
    }
}

// Bracket in integration order and refine with the same interpolant as f(t).
fn ode_event(source: &Datum, level: Value, direction: f64, ctx: &Context<'_>) -> Calc<Value> {
    let (table, column, interpolation) = match source {
        Datum::Function(f) => match &f.body {
            Expr::OdeSample(table, slot, interpolation) => (table, *slot, interpolation),
            _ => return Err("ode_event: требуется функция из блока Odesolve".into()),
        },
        Datum::Matrix(table) if table.cols == 2 && table.rows >= 2 => {
            (table, 1, &OdeInterpolation::Linear)
        }
        _ => {
            return Err("ode_event: требуется решение Odesolve или таблица из двух столбцов".into())
        }
    };
    if !matches!(direction, -1.0 | 0.0 | 1.0) {
        return Err("ode_event: направление должно быть −1, 0 или 1".into());
    }
    let start = table.get(0, 0)?;
    let mut previous = start.number;
    let ascending = start.number < table.get(table.rows - 1, 0)?.number;
    // Validate the entire input, including rows beyond the first crossing.
    for i in 0..table.rows {
        let t = table.get(i, 0)?;
        let y = table.get(i, column)?;
        if !t.compatible(start)
            || t.imaginary != 0.
            || !t.number.is_finite()
            || (i > 0
                && if ascending {
                    t.number <= previous
                } else {
                    t.number >= previous
                })
        {
            return Err("ode_event: время должно быть действительным и строго монотонным".into());
        }
        if !y.compatible(level)
            || y.imaginary != 0.
            || level.imaginary != 0.
            || !y.number.is_finite()
            || !level.number.is_finite()
        {
            return Err(
                "ode_event: нужны действительные значения одной размерности с уровнем".into(),
            );
        }
        previous = t.number;
    }
    let event = OdeStop {
        level,
        direction,
        component: 0,
    };
    for i in 1..table.rows {
        let a = table.get(i - 1, column)?.number;
        let b = table.get(i, column)?.number;
        if !event.crossing(a, b) {
            continue;
        }
        let left = table.get(i - 1, 0)?;
        let right = table.get(i, 0)?;
        if a == level.number {
            return Ok(left);
        }
        if b == level.number {
            return Ok(right);
        }
        if !matches!(interpolation, OdeInterpolation::Linear) {
            let (mut lo, mut hi) = (left, right);
            for _ in 0..64 {
                let mid = lo.with_number(0.5 * lo.number + 0.5 * hi.number)?;
                if mid.number == lo.number || mid.number == hi.number {
                    return Ok(mid);
                }
                let y = interpolate_ode(table, column, mid, interpolation, ctx)?.number;
                if y == level.number {
                    return Ok(mid);
                }
                if (y < level.number) == (a < b) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return Ok(lo);
        }
        // Opposite signs can overflow b-a even for finite endpoints.
        let scale = if (b - a).is_finite() { 1. } else { 0.5 };
        let w = (scale * level.number - scale * a) / (scale * b - scale * a);
        return left
            .multiply_number(1. - w)?
            .binary("plus", right.multiply_number(w)?);
    }
    Err("ode_event: уровень не достигнут в заданном направлении".into())
}

fn interpolate_ode(
    table: &Matrix,
    column: usize,
    at: Value,
    interpolation: &OdeInterpolation,
    ctx: &Context<'_>,
) -> Calc<Value> {
    let first = table.get(0, 0)?;
    let last = table.get(table.rows - 1, 0)?;
    if at.imaginary != 0.
        || !at.compatible(first)
        || at.number < first.number.min(last.number)
        || at.number > first.number.max(last.number)
    {
        return Err("Odesolve: аргумент вне интервала или неверной размерности".into());
    }
    if at.number == last.number {
        return table.get(table.rows - 1, column);
    }
    let ascending = first.number < last.number;
    let (mut lo, mut hi) = (0, table.rows - 1);
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if (table.get(mid, 0)?.number <= at.number) == ascending {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let x0 = table.get(lo, 0)?.number;
    let x1 = table.get(hi, 0)?.number;
    let weight = (at.number - x0) / (x1 - x0);
    if at.number == x0 {
        return table.get(lo, column);
    }
    if at.number == x1 {
        return table.get(hi, column);
    }
    let linear = |col| {
        let a = table.get(lo, col)?;
        let b = table.get(hi, col)?;
        a.binary("plus", b.binary("minus", a)?.multiply_number(weight)?)
    };
    let block = match interpolation {
        OdeInterpolation::Linear => return linear(column),
        OdeInterpolation::Hermite => {
            // A scalar second-order trajectory stores [t, y, y'].
            let dt = table.get(hi, 0)?.binary("minus", table.get(lo, 0)?)?;
            let a = table.get(lo, column)?;
            let b = table.get(hi, column)?;
            let left = table.get(lo, column + 1)?.binary("mult", dt)?;
            let right = table.get(hi, column + 1)?.binary("mult", dt)?;
            let u = weight;
            let v = 1. - u;
            return a
                .multiply_number(v * v * (1. + 2. * u))?
                .binary("plus", b.multiply_number(u * u * (1. + 2. * v))?)?
                .binary("plus", left.multiply_number(u * v * v)?)?
                .binary("minus", right.multiply_number(u * u * v)?);
        }
        OdeInterpolation::Circle(model) => {
            let from = &table.values[lo * table.cols + 1..(lo + 1) * table.cols];
            return Ok(model.advance(from, at.number - x0, ctx)?[column - 1]);
        }
        OdeInterpolation::Algebraic(block) => block,
    };
    let mut state = (1..table.cols).map(linear).collect::<Calc<Vec<_>>>()?;
    let initial = &table.values[lo * table.cols + 1..(lo + 1) * table.cols];
    block.project_branch(table.get(lo, 0)?, initial, at, &mut state, ctx)?;
    Ok(state[column - 1])
}

fn solve_linear_f64(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    if n == 0 || a.len() != n || a.iter().any(|row| row.len() != n) {
        return None;
    }
    for j in 0..n {
        let mut pivot = j;
        let mut best = a[j][j].abs();
        for i in (j + 1)..n {
            if a[i][j].abs() > best {
                best = a[i][j].abs();
                pivot = i;
            }
        }
        if !best.is_finite() || best < 1e-14 {
            return None;
        }
        if pivot != j {
            a.swap(j, pivot);
            b.swap(j, pivot);
        }
        let diag = a[j][j];
        for i in (j + 1)..n {
            let factor = a[i][j] / diag;
            if factor == 0.0 {
                continue;
            }
            for k in (j + 1)..n {
                a[i][k] -= factor * a[j][k];
            }
            b[i] -= factor * b[j];
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for k in (i + 1)..n {
            s -= a[i][k] * x[k];
        }
        let v = s / a[i][i];
        if !v.is_finite() {
            return None;
        }
        x[i] = v;
    }
    Some(x)
}

fn datum_to_f64_vec(datum: &Datum, name: &str) -> Calc<(Vec<f64>, bool)> {
    match datum {
        Datum::Scalar(v) => Ok((vec![v.real_scalar()?], true)),
        Datum::Matrix(m) if m.rows == 1 || m.cols == 1 => {
            if m.values.is_empty() || m.values.len() > 32 {
                return Err(format!("{name}: поддерживается от 1 до 32 переменных"));
            }
            let vals = m
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            Ok((vals, false))
        }
        _ => Err(format!(
            "{name} требует скалярное или векторное приближение"
        )),
    }
}

fn f64_vec_to_datum(vals: &[f64], scalar_output: bool) -> Calc<Datum> {
    if scalar_output && vals.len() == 1 {
        return Ok(Value::scalar(vals[0])?.into());
    }
    let items = vals
        .iter()
        .map(|&v| Value::scalar(v))
        .collect::<Calc<Vec<_>>>()?;
    Ok(Datum::Matrix(Arc::new(Matrix::from_values(
        vals.len(),
        1,
        items,
    )?)))
}

fn call_vec_fn(function: &Function, x: &[f64], ctx: &Context<'_>) -> Calc<Datum> {
    if ctx.call_depth >= 32 {
        return Err("превышена глубина вложенных вызовов".into());
    }
    let params: Vec<Datum> = if function.params.len() == x.len() {
        x.iter()
            .map(|&v| Value::scalar(v).map(Datum::from))
            .collect::<Calc<_>>()?
    } else if function.params.len() == 1 {
        let vals = x
            .iter()
            .map(|&v| Value::scalar(v))
            .collect::<Calc<Vec<_>>>()?;
        vec![Datum::Matrix(Arc::new(Matrix::from_values(
            x.len(),
            1,
            vals,
        )?))]
    } else {
        return Err(format!(
            "функция принимает {} аргум., а вектор приближения имеет длину {}",
            function.params.len(),
            x.len()
        ));
    };
    function.body.evaluate(&Context {
        params: &params,
        locals: &[],
        call_depth: ctx.call_depth + 1,
        ..*ctx
    })
}

fn eval_residuals(
    eval_fn: &mut impl FnMut(&[f64]) -> Calc<Vec<f64>>,
    x: &[f64],
) -> Calc<(Vec<f64>, f64)> {
    let r = eval_fn(x)?;
    if r.is_empty() || r.iter().any(|v| !v.is_finite()) {
        return Err("решатель получил неконечное значение невязки".into());
    }
    let cost = 0.5 * r.iter().map(|v| v * v).sum::<f64>();
    Ok((r, cost))
}

/// Damped Levenberg-Marquardt solver for F(x) = 0 or nonlinear least squares min 0.5*||F(x)||^2.
fn solve_lm(
    mut eval_fn: impl FnMut(&[f64]) -> Calc<Vec<f64>>,
    x0: &[f64],
    require_exact: bool,
    ctx: &Context<'_>,
) -> Calc<Vec<f64>> {
    let n = x0.len();
    if n == 0 || n > 32 {
        return Err("решатель поддерживает от 1 до 32 неизвестных".into());
    }
    let mut x = x0.to_vec();
    let (mut r, mut cost) = eval_residuals(&mut eval_fn, &x)?;
    let m = r.len();
    let mut lambda = 1e-3f64;

    for _ in 0..120 {
        ctx.spend(n * 4 + m)?;
        let max_r = r.iter().map(|v| v.abs()).fold(0.0f64, f64::max);
        if max_r <= 1e-10 {
            return Ok(x);
        }
        // Central-difference Jacobian (m x n)
        let mut jac = vec![vec![0.0; n]; m];
        for j in 0..n {
            let h = (x[j].abs() * 1e-6).max(1e-7);
            let mut xp = x.clone();
            let mut xm = x.clone();
            xp[j] += h;
            xm[j] -= h;
            let rp = eval_fn(&xp)?;
            let rm = eval_fn(&xm)?;
            if rp.len() != m || rm.len() != m {
                return Err("размерность вектора уравнений изменилась во время решения".into());
            }
            for i in 0..m {
                jac[i][j] = (rp[i] - rm[i]) / (2.0 * h);
            }
        }
        // Normal equations: (J^T J + lambda * diag) dx = -J^T r
        let mut jtj = vec![vec![0.0; n]; n];
        let mut g = vec![0.0; n];
        for i in 0..m {
            for j in 0..n {
                g[j] += jac[i][j] * r[i];
                for k in j..n {
                    jtj[j][k] += jac[i][j] * jac[i][k];
                }
            }
        }
        for j in 0..n {
            for k in 0..j {
                jtj[j][k] = jtj[k][j];
            }
        }
        let grad_norm = g.iter().map(|v| v * v).sum::<f64>().sqrt();
        if grad_norm <= 1e-11 && (!require_exact || max_r <= 1e-7) {
            return Ok(x);
        }

        let mut accepted = false;
        for _ in 0..12 {
            let mut a = jtj.clone();
            for j in 0..n {
                let diag = a[j][j].abs().max(1.0);
                a[j][j] += lambda * diag;
            }
            let rhs: Vec<f64> = g.iter().map(|v| -v).collect();
            if let Some(dx) = solve_linear_f64(a, rhs) {
                let step_norm = dx.iter().map(|v| v * v).sum::<f64>().sqrt();
                let x_try: Vec<f64> = x.iter().zip(&dx).map(|(a, b)| a + b).collect();
                if let Ok((r_try, cost_try)) = eval_residuals(&mut eval_fn, &x_try) {
                    if cost_try < cost {
                        x = x_try;
                        r = r_try;
                        let rel_improv = (cost - cost_try) / cost.max(1e-15);
                        cost = cost_try;
                        lambda = (lambda * 0.3).max(1e-12);
                        accepted = true;
                        if step_norm <= 1e-12 * (1.0 + x.iter().map(|v| v.abs()).sum::<f64>())
                            && rel_improv < 1e-12
                        {
                            let final_r = r.iter().map(|v| v.abs()).fold(0.0f64, f64::max);
                            if !require_exact || final_r <= 1e-6 {
                                return Ok(x);
                            }
                        }
                        break;
                    }
                }
            }
            lambda = (lambda * 5.0).min(1e12);
        }
        if !accepted {
            break;
        }
    }

    let final_r = r.iter().map(|v| v.abs()).fold(0.0f64, f64::max);
    if !require_exact || final_r <= 1e-6 {
        Ok(x)
    } else {
        Err(format!(
            "решатель не сошёлся (макс. невязка {final_r:.2e}); уточните начальное приближение или используйте minerr"
        ))
    }
}

fn clamp_box(x: &mut [f64], bounds: Option<(&[f64], &[f64])>) {
    if let Some((lo, hi)) = bounds {
        for i in 0..x.len() {
            x[i] = x[i].clamp(lo[i], hi[i]);
        }
    }
}

#[derive(Clone, Copy)]
enum GradientStencil {
    Smooth,
    Penalty,
}

/// Damped BFGS optimizer with backtracking Armijo line search and optional box constraints.
fn solve_bfgs(
    eval_obj: impl FnMut(&[f64]) -> Calc<f64>,
    x0: &[f64],
    bounds: Option<(&[f64], &[f64])>,
    stencil: GradientStencil,
    ctx: &Context<'_>,
) -> Calc<Vec<f64>> {
    solve_projected(eval_obj, x0, bounds, stencil, false, ctx)
}

fn solve_projected(
    mut eval_obj: impl FnMut(&[f64]) -> Calc<f64>,
    x0: &[f64],
    bounds: Option<(&[f64], &[f64])>,
    stencil: GradientStencil,
    conjugate: bool,
    ctx: &Context<'_>,
) -> Calc<Vec<f64>> {
    let n = x0.len();
    if n == 0 || n > 32 {
        return Err("оптимизатор поддерживает от 1 до 32 переменных".into());
    }
    let mut x = x0.to_vec();
    clamp_box(&mut x, bounds);
    let mut fx = eval_obj(&x)?;
    if !fx.is_finite() {
        return Err("целевая функция не определена в начальной точке".into());
    }

    let grad = |pt: &[f64], fx: f64, f: &mut dyn FnMut(&[f64]) -> Calc<f64>| -> Calc<Vec<f64>> {
        let mut g = vec![0.0; n];
        let mut trial = pt.to_vec();
        for j in 0..n {
            let x = pt[j];
            let (lo, hi) = bounds.map_or((f64::NEG_INFINITY, f64::INFINITY), |(a, b)| (a[j], b[j]));
            if lo == hi {
                continue;
            }
            let mut probe = |h: f64| -> Calc<(f64, f64)> {
                // A clipped central difference is only first order at the edge.
                // Fit a quadratic through x and two feasible neighbours instead.
                let (first, second) = if x - h >= lo && x + h <= hi {
                    (x - h, x + h)
                } else {
                    let step = if hi - x > x - lo {
                        h.min((hi - x) * 0.5)
                    } else {
                        -h.min((x - lo) * 0.5)
                    };
                    ((x + step).clamp(lo, hi), (x + 2. * step).clamp(lo, hi))
                };
                let d1 = first - x;
                let d2 = second - x;
                if d2 == 0. {
                    return Err("Оптимизация: интервал слишком узок для оценки градиента".into());
                }
                trial[j] = second;
                let delta2 = f(&trial)? - fx;
                let u2 = delta2 / d2;
                if d1 == 0. || first == second {
                    return Ok((u2, delta2.abs()));
                }
                trial[j] = first;
                let delta1 = f(&trial)? - fx;
                let u1 = delta1 / d1;
                let slope = u1 + (u1 - u2) * (d1 / (d2 - d1));
                Ok((slope, delta1.abs().max(delta2.abs())))
            };
            let mut h = x.abs().max(1.)
                * match stencil {
                    GradientStencil::Smooth => f64::EPSILON.cbrt(),
                    GradientStencil::Penalty => f64::EPSILON.sqrt(),
                };
            let (mut slope, mut variation) = probe(h)?;
            // A large additive constant can round both sampled values to fx.
            // Increase spacing only for smooth objectives; a penalty may have
            // a kink just outside the original stencil.
            if matches!(stencil, GradientStencil::Smooth) {
                let max_step = (0.25 * x.abs().clamp(1., 4.)).min(hi - lo);
                while variation < fx.abs() * f64::EPSILON.sqrt() && h < max_step {
                    h = (h * 8.).min(max_step);
                    let Ok(next) = probe(h) else {
                        break;
                    };
                    (slope, variation) = next;
                }
            }
            g[j] = slope;
            trial[j] = x;
        }
        Ok(g)
    };

    let mut g = grad(&x, fx, &mut eval_obj)?;
    let mut h_inv = vec![vec![0.0; n]; n];
    let mut active = Vec::new();
    let mut gradient_scale = 1.;

    let mut previous: Option<(Vec<f64>, Vec<f64>)> = None;
    for iteration in 0..160 {
        ctx.spend(n * 4 + 4)?;
        // A steep outward slope at an active bound must not mask descent
        // along a free axis, either in H*g or in the line search.
        let mut projected = g.clone();
        let mut blocked = vec![false; n];
        if let Some((lo, hi)) = bounds {
            for i in 0..n {
                if (x[i] <= lo[i] && g[i] > 0.) || (x[i] >= hi[i] && g[i] < 0.) || lo[i] == hi[i] {
                    projected[i] = 0.;
                    blocked[i] = true;
                }
            }
        }
        let norm = projected.iter().copied().fold(0., f64::hypot);
        if !norm.is_finite() {
            return Err("Оптимизация: не удалось вычислить конечный градиент".into());
        }
        if norm == 0. {
            return Ok(x);
        }
        // Normalize the objective by the first feasible gradient on this
        // face. A change of active constraints invalidates that scale and
        // the inverse Hessian built in its units.
        if active != blocked {
            gradient_scale = norm;
            previous = None;
            active.clone_from(&blocked);
            for (i, row) in h_inv.iter_mut().enumerate() {
                row.fill(0.);
                row[i] = 1.;
            }
        }
        if norm / gradient_scale <= 1e-8 {
            return Ok(x);
        }
        for component in &mut projected {
            *component /= gradient_scale;
        }

        let mut d = vec![0.; n];
        if conjugate {
            // Polak–Ribière+ with periodic restart and reset on active face changes.
            for i in 0..n {
                d[i] = -projected[i];
            }
            if iteration % n != 0 {
                if let Some((old, dir)) = &previous {
                    let beta = (projected
                        .iter()
                        .zip(old)
                        .map(|(g, p)| g * (g - p))
                        .sum::<f64>()
                        / old.iter().map(|p| p * p).sum::<f64>())
                    .max(0.);
                    if beta.is_finite() {
                        for i in 0..n {
                            d[i] += beta * dir[i];
                        }
                    }
                }
            }
        } else {
            for i in 0..n {
                if !blocked[i] {
                    for j in 0..n {
                        d[i] -= h_inv[i][j] * projected[j];
                    }
                }
            }
        }
        let mut x_next = x.clone();
        let mut accepted = None;
        // Retry with steepest feasible descent if projection spoiled the
        // quasi-Newton direction. Test Armijo against the actual displacement.
        for retry in [false, true] {
            if retry {
                for i in 0..n {
                    h_inv[i].fill(0.);
                    h_inv[i][i] = 1.;
                    d[i] = -projected[i];
                }
            }
            let mut alpha = 1.;
            for _ in 0..48 {
                for i in 0..n {
                    x_next[i] = x[i] + alpha * d[i];
                }
                clamp_box(&mut x_next, bounds);
                if x_next == x {
                    break;
                }
                let slope: f64 = (0..n).map(|i| g[i] * (x_next[i] - x[i])).sum();
                if slope < 0. && slope.is_finite() {
                    if let Ok(val) = eval_obj(&x_next) {
                        if val.is_finite() && val <= fx + 1e-4 * slope {
                            // Refine a conjugate step along the feasible segment.
                            // The slope at zero and the trial value define a parabola.
                            if conjugate {
                                let fraction = -0.5 * slope / (val - fx - slope);
                                if (0.0..1.0).contains(&fraction) {
                                    let mut refined: Vec<_> = (0..n)
                                        .map(|i| x[i] + fraction * (x_next[i] - x[i]))
                                        .collect();
                                    clamp_box(&mut refined, bounds);
                                    if let Ok(best) = eval_obj(&refined) {
                                        if best.is_finite() && best < val {
                                            x_next = refined;
                                            accepted = Some(best);
                                            break;
                                        }
                                    }
                                }
                            }
                            accepted = Some(val);
                            break;
                        }
                    }
                }
                alpha *= 0.5;
            }
            if accepted.is_some() {
                break;
            }
        }
        let f_next = accepted.ok_or("Оптимизация: не удалось подобрать шаг спуска")?;

        let s: Vec<f64> = x_next.iter().zip(&x).map(|(a, b)| a - b).collect();
        let small_step = s
            .iter()
            .zip(&x_next)
            .all(|(step, value)| step.abs() <= 1e-11 * (1. + value.abs()));
        x = x_next;
        fx = f_next;
        if small_step
            && s.iter()
                .zip(&g)
                .all(|(step, grad)| (step * grad).abs() <= 1e-12 * (gradient_scale + fx.abs()))
        {
            return Ok(x);
        }
        let g_next = grad(&x, fx, &mut eval_obj)?;
        if conjugate {
            previous = Some((projected, d));
            g = g_next;
            continue;
        }
        let y: Vec<f64> = (0..n)
            .map(|i| {
                if blocked[i] {
                    0.
                } else {
                    (g_next[i] - g[i]) / gradient_scale
                }
            })
            .collect();
        let sy: f64 = s.iter().zip(&y).map(|(a, b)| a * b).sum();
        if sy > 1e-12 {
            let rho = 1.0 / sy;
            // H <- (I - rho s y^T) H (I - rho y s^T) + rho s s^T
            let mut hy = vec![0.0; n];
            for i in 0..n {
                for j in 0..n {
                    hy[i] += h_inv[i][j] * y[j];
                }
            }
            let yhy: f64 = y.iter().zip(&hy).map(|(a, b)| a * b).sum();
            let factor = (1.0 + rho * yhy) * rho;
            for i in 0..n {
                for j in 0..n {
                    h_inv[i][j] += factor * s[i] * s[j] - rho * (s[i] * hy[j] + hy[i] * s[j]);
                }
            }
        }
        g = g_next;
    }
    Err("Оптимизация: достигнут предел итераций без сходимости".into())
}

fn solve_system_builtin(
    function: &Function,
    guess: &Datum,
    require_exact: bool,
    ctx: &Context<'_>,
) -> Calc<Datum> {
    let name = if require_exact { "nsolve" } else { "minerr" };
    let (x0, scalar_out) = datum_to_f64_vec(guess, name)?;
    let sol = solve_lm(
        |x| {
            let res = call_vec_fn(function, x, ctx)?;
            match res {
                Datum::Scalar(v) => Ok(vec![v.real_scalar()?]),
                Datum::Matrix(m) => m
                    .values
                    .iter()
                    .map(|v| v.real_scalar())
                    .collect::<Calc<Vec<_>>>(),
                _ => Err(format!(
                    "{name}: функция должна возвращать скаляр или вектор невязок"
                )),
            }
        },
        &x0,
        require_exact,
        ctx,
    )?;
    f64_vec_to_datum(&sol, scalar_out)
}

fn optimize_builtin(
    function: &Function,
    guess: &Datum,
    bounds: Option<(&Datum, &Datum)>,
    maximize: bool,
    ctx: &Context<'_>,
) -> Calc<Datum> {
    let name = if maximize { "maximize" } else { "minimize" };
    let (x0, scalar_out) = datum_to_f64_vec(guess, name)?;
    let box_vecs = if let Some((lo_d, hi_d)) = bounds {
        let (lo, _) = datum_to_f64_vec(lo_d, name)?;
        let (hi, _) = datum_to_f64_vec(hi_d, name)?;
        if lo.len() != x0.len() || hi.len() != x0.len() {
            return Err(format!(
                "{name}: границы должны совпадать по длине с приближением"
            ));
        }
        for i in 0..lo.len() {
            if lo[i] > hi[i] {
                return Err(format!("{name}: нижняя граница больше верхней"));
            }
        }
        Some((lo, hi))
    } else {
        None
    };
    let bounds_ref = box_vecs
        .as_ref()
        .map(|(lo, hi)| (lo.as_slice(), hi.as_slice()));
    let sign = if maximize { -1.0 } else { 1.0 };
    let sol = solve_bfgs(
        |x| {
            let v = call_vec_fn(function, x, ctx)?.scalar()?.real_scalar()?;
            Ok(sign * v)
        },
        &x0,
        bounds_ref,
        GradientStencil::Smooth,
        ctx,
    )?;
    f64_vec_to_datum(&sol, scalar_out)
}

impl SolveBlockExpr {
    fn guess(&self, index: usize, ctx: &Context<'_>) -> Calc<Datum> {
        self.vars[index].1.evaluate(ctx)
    }
}

mod solve_unknowns;

fn eval_solve_block(sb: &SolveBlockExpr, ctx: &Context<'_>) -> Calc<CachedValue> {
    if sb.vars.is_empty() {
        return Err("блок решения требует хотя бы одну искомую переменную".into());
    }
    let tolerance = sb
        .constraint_tolerance
        .as_ref()
        .map(|expr| -> Calc<f64> {
            let value = expr.evaluate(ctx)?.scalar()?.real_scalar()?;
            if value < 0. {
                return Err("CTOL должен быть неотрицательным".into());
            }
            Ok(value)
        })
        .transpose()?;
    match sb.mode {
        SolveMode::Find | SolveMode::Minerr => solve_unknowns::solve(sb, ctx, tolerance),
        SolveMode::Minimize | SolveMode::Maximize => {
            let mut x0 = Vec::with_capacity(sb.vars.len());
            for i in 0..sb.vars.len() {
                let v = sb.guess(i, ctx)?.scalar()?.real_scalar()?;
                x0.push(v);
            }
            let scalar_out = x0.len() == 1;

            let eval_with_vars = |expr: &Expr, x: &[f64]| -> Calc<f64> {
                let mut locals = ctx.locals.to_vec();
                for ((name, _), &val) in sb.vars.iter().zip(x) {
                    set_local(&mut locals, name, Value::scalar(val)?.into());
                }
                expr.evaluate(&Context {
                    locals: &locals,
                    ..*ctx
                })?
                .scalar()?
                .real_scalar()
            };

            let obj = sb
                .objective
                .as_ref()
                .ok_or("Minimize / Maximize требует целевую функцию")?;
            let sign = if sb.mode == SolveMode::Maximize {
                -1.0
            } else {
                1.0
            };
            // Recognise only a single variable against a constant. Coupled
            // equations must still be evaluated at every trial point.
            let mut lower = vec![f64::NEG_INFINITY; x0.len()];
            let mut upper = vec![f64::INFINITY; x0.len()];
            let mut simple = true;
            for (kind, expr) in &sb.constraints {
                let Expr::Builtin(op, args) = expr else {
                    unreachable!()
                };
                debug_assert_eq!(op, "minus");
                let (name, limit, reverse) = match args.as_slice() {
                    [Expr::Local(name), limit] => (name, limit, false),
                    [limit, Expr::Local(name)] => (name, limit, true),
                    _ => {
                        simple = false;
                        break;
                    }
                };
                if !matches!(limit, Expr::Ref(_) | Expr::Literal(_))
                    && !matches!(limit,Expr::Builtin(op, v) if op=="neg" && matches!(v.as_slice(), [Expr::Ref(_) | Expr::Literal(_)]))
                {
                    simple = false;
                    break;
                }
                let Some(i) = sb.vars.iter().position(|(key, _)| key == name) else {
                    simple = false;
                    break;
                };
                let bound = eval_with_vars(limit, &x0)?;
                match (kind, reverse) {
                    (ConstraintKind::Ge, false) | (ConstraintKind::Le, true) => {
                        lower[i] = lower[i].max(bound)
                    }
                    (ConstraintKind::Le, false) | (ConstraintKind::Ge, true) => {
                        upper[i] = upper[i].min(bound)
                    }
                    (ConstraintKind::Eq, _) => {
                        lower[i] = lower[i].max(bound);
                        upper[i] = upper[i].min(bound);
                    }
                }
                if lower[i] > upper[i] {
                    return Err("Оптимизация не нашла точку, удовлетворяющую ограничениям".into());
                }
            }
            if simple {
                let sol = solve_projected(
                    |x| Ok(sign * eval_with_vars(obj, x)?),
                    &x0,
                    Some((&lower, &upper)),
                    GradientStencil::Smooth,
                    sb.conjugate,
                    ctx,
                )?;
                return f64_vec_to_datum(&sol, scalar_out).map(CachedValue::from);
            }
            let violation = |kind: &ConstraintKind, expr: &Expr, pt: &[f64]| -> Calc<f64> {
                let value = eval_with_vars(expr, pt)?;
                Ok(match kind {
                    ConstraintKind::Eq => value.abs(),
                    ConstraintKind::Le => value.max(0.0),
                    ConstraintKind::Ge => (-value).max(0.0),
                })
            };
            let feasibility = tolerance.unwrap_or(1e-6).min(1e-6);
            let mut x = x0;
            for mu in [10.0, 1e3, 1e5, 1e7] {
                x = solve_projected(
                    |pt| {
                        let mut val = sign * eval_with_vars(obj, pt)?;
                        let mut pen = 0.0;
                        for (kind, expr) in &sb.constraints {
                            pen += violation(kind, expr, pt)?.powi(2);
                        }
                        val += mu * pen;
                        Ok(val)
                    },
                    &x,
                    None,
                    // The squared inequality penalty changes curvature abruptly
                    // at the boundary. Keep the stencil below the feasibility scale.
                    GradientStencil::Penalty,
                    sb.conjugate,
                    ctx,
                )?;
                let mut max_violation = 0.0_f64;
                for (kind, expr) in &sb.constraints {
                    max_violation = max_violation.max(violation(kind, expr, &x)?);
                }
                if max_violation <= feasibility {
                    return f64_vec_to_datum(&x, scalar_out).map(CachedValue::from);
                }
            }
            Err("Оптимизация не нашла точку, удовлетворяющую ограничениям".into())
        }
    }
}

fn builtin(op: &str, args: &[Datum], ctx: &Context<'_>) -> Calc<Datum> {
    match (op, args) {
        ("log", [argument]) => {
            apply_to_scalars_or_columns(op, argument, &Value::scalar(10.)?.into(), Value::logarithm)
        }
        ("log", [argument, base]) => {
            apply_to_scalars_or_columns(op, argument, base, Value::logarithm)
        }
        ("round", [argument]) => apply_to_scalars_or_columns(
            op,
            argument,
            &Value::scalar(0.)?.into(),
            Value::round_decimal,
        ),
        ("round", [argument, places]) => {
            apply_to_scalars_or_columns(op, argument, places, Value::round_decimal)
        }
        ("mean", args) => Ok(arithmetic_mean(args)?.into()),
        ("erf", [Datum::Scalar(x)]) => {
            Ok(Value::scalar(crate::engineering::erf_f64(x.real_scalar()?))?.into())
        }
        ("erfc", [Datum::Scalar(x)]) => {
            Ok(Value::scalar(crate::engineering::erfc_f64(x.real_scalar()?))?.into())
        }
        ("dnorm", [Datum::Scalar(x), Datum::Scalar(mu), Datum::Scalar(sigma)]) => {
            Ok(Value::scalar(crate::engineering::dnorm(
                x.real_scalar()?,
                mu.real_scalar()?,
                sigma.real_scalar()?,
            )?)?
            .into())
        }
        ("pnorm", [Datum::Scalar(x), Datum::Scalar(mu), Datum::Scalar(sigma)]) => {
            Ok(Value::scalar(crate::engineering::pnorm(
                x.real_scalar()?,
                mu.real_scalar()?,
                sigma.real_scalar()?,
            )?)?
            .into())
        }
        ("qnorm", [Datum::Scalar(p), Datum::Scalar(mu), Datum::Scalar(sigma)]) => {
            Ok(Value::scalar(crate::engineering::qnorm(
                p.real_scalar()?,
                mu.real_scalar()?,
                sigma.real_scalar()?,
            )?)?
            .into())
        }
        ("C" | "degC" | "°C", [Datum::Scalar(t)]) => {
            Ok(crate::engineering::celsius_to_kelvin(t.real_scalar()?)?.into())
        }
        ("F" | "degF" | "°F", [Datum::Scalar(t)]) => {
            Ok(crate::engineering::fahrenheit_to_kelvin(t.real_scalar()?)?.into())
        }
        ("toC", [Datum::Scalar(t)]) => Ok(crate::engineering::kelvin_to_celsius(*t)?.into()),
        ("toF", [Datum::Scalar(t)]) => Ok(crate::engineering::kelvin_to_fahrenheit(*t)?.into()),
        ("eigenvals", [Datum::Matrix(m)]) => {
            if m.rows != m.cols {
                return Err("eigenvals требует квадратную матрицу".into());
            }
            let nums = m
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            let eigs = crate::engineering::eigenvals_real(m.rows, &nums)?;
            let vals = eigs
                .into_iter()
                .map(|z| Value::complex(z.re, z.im))
                .collect::<Calc<Vec<_>>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                m.rows, 1, vals,
            )?)))
        }
        ("qr", [Datum::Matrix(m)]) => {
            let nums = m
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            let (q, r) = crate::engineering::qr_decompose(m.rows, m.cols, &nums)?;
            let q_vals = q.into_iter().map(Value::scalar).collect::<Calc<Vec<_>>>()?;
            let r_vals = r.into_iter().map(Value::scalar).collect::<Calc<Vec<_>>>()?;
            let qm = Matrix::from_values(m.rows, m.rows, q_vals)?;
            let rm = Matrix::from_values(m.rows, m.cols, r_vals)?;
            Ok(Datum::Matrix(Arc::new(qm.augment(&rm)?)))
        }
        ("rank", [Datum::Matrix(m)]) => {
            let nums = m
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            let rk = crate::engineering::matrix_rank(m.rows, m.cols, &nums);
            Ok(Value::scalar(rk as f64)?.into())
        }
        (
            "fft" | "FFT" | "ifft" | "IFFT" | "cfft" | "CFFT" | "icfft" | "ICFFT",
            [Datum::Matrix(v)],
        ) => {
            let mut nonzero = v
                .values
                .iter()
                .filter(|value| value.number != 0. || value.imaginary != 0.);
            let unit = nonzero
                .next()
                .map_or_else(|| Value::scalar(1.), |value| value.with_number(1.))?;
            if nonzero.any(|value| !value.compatible(unit)) {
                return Err(format!("{op} требует элементы одной размерности"));
            }
            let input: Vec<Complex64> = v
                .values
                .iter()
                .map(|x| Complex64::new(x.number, x.imaginary))
                .collect();
            let (rows, cols, out) = crate::engineering::worksheet_fft(op, &input, v.rows, v.cols)?;
            let vals = out
                .into_iter()
                .map(|z| Value::complex(z.re, z.im)?.binary("mult", unit))
                .collect::<Calc<Vec<_>>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                rows, cols, vals,
            )?)))
        }
        ("cspline", [Datum::Matrix(vx), Datum::Matrix(vy)]) => {
            let xs = vx
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            let ys = vy
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            let s = crate::engineering::cspline_second_derivs(&xs, &ys)?;
            let vals = s.into_iter().map(Value::scalar).collect::<Calc<Vec<_>>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                vals.len(),
                1,
                vals,
            )?)))
        }
        ("interp", [Datum::Matrix(vs), Datum::Matrix(vx), Datum::Matrix(vy), x]) => {
            Ok(interpolate(vs, vx, vy, x)?.into())
        }
        ("line", [Datum::Matrix(vx), Datum::Matrix(vy)]) => {
            let xs = vx
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            let ys = vy
                .values
                .iter()
                .map(|v| v.real_scalar())
                .collect::<Calc<Vec<_>>>()?;
            let c = crate::engineering::poly_regress(&xs, &ys, 1)?;
            let vals = c.into_iter().map(Value::scalar).collect::<Calc<Vec<_>>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(2, 1, vals)?)))
        }
        ("regress", [Datum::Matrix(vx), Datum::Matrix(vy), Datum::Scalar(k)]) => {
            let degree = regression_degree(*k)?;
            regression_shape(op, vx, vy, degree)?;
            let xs = real_matrix_values(vx)?;
            let ys = real_matrix_values(vy)?;
            let coefficients = crate::engineering::regress_surface(&xs, &ys, vx.cols, degree)?;
            let vals = [3., 3., degree as f64]
                .into_iter()
                .chain(coefficients)
                .map(Value::scalar)
                .collect::<Calc<Vec<_>>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                vals.len(),
                1,
                vals,
            )?)))
        }
        ("min", [Datum::Matrix(a)]) => Ok(stat_extremum(&a.values, false)?.into()),
        ("max", [Datum::Matrix(a)]) => Ok(stat_extremum(&a.values, true)?.into()),
        ("min", [Datum::Scalar(a), Datum::Scalar(b)]) => {
            Ok(stat_extremum(&[*a, *b], false)?.into())
        }
        ("max", [Datum::Scalar(a), Datum::Scalar(b)]) => Ok(stat_extremum(&[*a, *b], true)?.into()),
        ("median", [Datum::Matrix(a)]) => Ok(stat_median(&a.values)?.into()),
        ("var" | "Var" | "stdev" | "Stdev", args) => Ok(stat_dispersion(op, args)?.into()),
        ("norm", [Datum::Matrix(a)]) => Ok(matrix_norm(&a.values)?.into()),
        ("linterp", [Datum::Matrix(vx), Datum::Matrix(vy), Datum::Scalar(x)]) => {
            Ok(linear_interp(&vx.values, &vy.values, *x)?.into())
        }
        ("matcol", [Datum::Matrix(m), Datum::Scalar(j), Datum::Scalar(origin)]) => Ok(
            Datum::Matrix(Arc::new(m.column(index(*j, origin.real_scalar()?)?)?)),
        ),
        ("matrow", [Datum::Matrix(m), Datum::Scalar(i), Datum::Scalar(origin)]) => Ok(
            Datum::Matrix(Arc::new(m.row_vec(index(*i, origin.real_scalar()?)?)?)),
        ),
        ("col", [Datum::Matrix(m), Datum::Scalar(j)]) => {
            let col_idx = index(*j, 0.)?;
            Ok(Datum::Matrix(Arc::new(m.column(col_idx)?)))
        }
        ("row", [Datum::Matrix(m), Datum::Scalar(i)]) => {
            let row_idx = index(*i, 0.)?;
            Ok(Datum::Matrix(Arc::new(m.row_vec(row_idx)?)))
        }
        ("col" | "matcol", [Datum::NestedMatrix(m), Datum::Scalar(j), origin @ ..])
            if matches!((op, origin), ("col", []) | ("matcol", [Datum::Scalar(_)])) =>
        {
            let origin = origin
                .first()
                .map_or(Ok(0.), |value| value.scalar()?.real_scalar())?;
            let col = index(*j, origin)?;
            if col >= m.cols {
                return Err("номер столбца за пределами массива".into());
            }
            Datum::array(
                m.rows,
                1,
                m.items
                    .chunks_exact(m.cols)
                    .map(|row| row[col].clone())
                    .collect(),
            )
        }
        ("row" | "matrow", [Datum::NestedMatrix(m), Datum::Scalar(i), origin @ ..])
            if matches!((op, origin), ("row", []) | ("matrow", [Datum::Scalar(_)])) =>
        {
            let origin = origin
                .first()
                .map_or(Ok(0.), |value| value.scalar()?.real_scalar())?;
            let row = index(*i, origin)?;
            if row >= m.rows {
                return Err("номер строки за пределами массива".into());
            }
            Datum::array(
                1,
                m.cols,
                m.items[row * m.cols..(row + 1) * m.cols].to_vec(),
            )
        }
        ("augment", [Datum::Matrix(a), Datum::Matrix(b)]) => {
            Ok(Datum::Matrix(Arc::new(a.augment(b)?)))
        }
        ("stack", [Datum::Matrix(a), Datum::Matrix(b)]) => Ok(Datum::Matrix(Arc::new(a.stack(b)?))),
        ("diff", [Datum::Function(f), Datum::Scalar(x0)]) => {
            Ok(numeric_diff(&mut |x| call_unary(f, x, ctx), *x0, None, ctx)?.into())
        }
        ("diff", [Datum::Function(f), Datum::Scalar(x0), Datum::Scalar(order)]) => {
            Ok(numeric_diff(&mut |x| call_unary(f, x, ctx), *x0, Some(*order), ctx)?.into())
        }
        (op @ ("isum" | "iprod"), [Datum::Function(f), Datum::Range(span)]) => {
            let operation = if op == "isum" { "plus" } else { "mult" };
            Ok(fold_range(&mut |x| call_unary(f, x, ctx), *span, operation, ctx)?.into())
        }
        ("integ", [Datum::Function(f), Datum::Scalar(a), Datum::Scalar(b)]) => {
            Ok(
                numeric_integ(&mut |x| call_unary(f, x, ctx), *a, *b, 1e-8, ctx)?
                    .value
                    .into(),
            )
        }
        ("isum", [Datum::Function(f), Datum::Scalar(a), Datum::Scalar(b)]) => {
            Ok(indexed_fold(&mut |x| call_unary(f, x, ctx), *a, *b, "plus", ctx)?.into())
        }
        ("iprod", [Datum::Function(f), Datum::Scalar(a), Datum::Scalar(b)]) => {
            Ok(indexed_fold(&mut |x| call_unary(f, x, ctx), *a, *b, "mult", ctx)?.into())
        }
        ("root", [Datum::Function(f), Datum::Scalar(guess)]) => {
            Ok(solve_root_guess(f, *guess, ctx)?.into())
        }
        ("root", [Datum::Function(f), Datum::Scalar(a), Datum::Scalar(b)]) => {
            Ok(solve_root_bracket(*a, *b, None, ctx, |x| call_unary(f, x, ctx))?.into())
        }
        ("polyroots", [Datum::Matrix(v)]) => solve_polyroots(v),
        ("nsolve" | "find", [Datum::Function(f), guess]) => {
            solve_system_builtin(f, guess, true, ctx)
        }
        ("minerr", [Datum::Function(f), guess]) => solve_system_builtin(f, guess, false, ctx),
        ("minimize", [Datum::Function(f), guess]) => optimize_builtin(f, guess, None, false, ctx),
        ("minimize", [Datum::Function(f), guess, lo, hi]) => {
            optimize_builtin(f, guess, Some((lo, hi)), false, ctx)
        }
        ("maximize", [Datum::Function(f), guess]) => optimize_builtin(f, guess, None, true, ctx),
        ("maximize", [Datum::Function(f), guess, lo, hi]) => {
            optimize_builtin(f, guess, Some((lo, hi)), true, ctx)
        }
        (
            "rkfixed",
            [y0, Datum::Scalar(x0), Datum::Scalar(x1), Datum::Scalar(n), Datum::Function(f)],
        ) => solve_ode(
            f,
            *x0,
            y0,
            *x1,
            index(*n, 0.)?,
            OdeOutput::MathcadTable(OdeMethod::Fixed),
            ctx,
        ),
        (
            name @ ("Adams" | "BDF"),
            [y0, Datum::Scalar(x0), Datum::Scalar(x1), Datum::Scalar(n), Datum::Function(f), Datum::Scalar(tol)],
        ) => multistep_table(
            f,
            *x0,
            y0,
            *x1,
            index(*n, 0.)?,
            tol.real_scalar()?,
            if name == "Adams" {
                Multistep::Adams
            } else {
                Multistep::Bdf
            },
            ctx,
        ),
        (
            "Rkadapt" | "rkadapt",
            [y0, Datum::Scalar(x0), Datum::Scalar(x1), Datum::Scalar(n), Datum::Function(f), Datum::Scalar(tol)],
        ) => {
            let tolerance = tol
                .real_scalar()
                .map_err(|_| "Rkadapt: TOL должен быть действительным безразмерным числом")?;
            if tolerance <= 0. {
                return Err("Rkadapt: TOL должен быть положительным числом".into());
            }
            solve_ode(
                f,
                *x0,
                y0,
                *x1,
                index(*n, 0.)?,
                OdeOutput::MathcadTable(OdeMethod::Adaptive(tolerance)),
                ctx,
            )
        }
        (
            "Radau" | "radau",
            [y0, Datum::Scalar(x0), Datum::Scalar(x1), Datum::Scalar(n), Datum::Function(f), tail @ ..],
        ) => {
            let (jacobian, tail) = if let [Datum::Function(j), rest @ ..] = tail {
                (Some(j.clone()), rest)
            } else {
                (None, tail)
            };
            let (mass, tail) = if let [Datum::Matrix(m), rest @ ..] = tail {
                (Some(RadauMass::new(m, y0)?), rest)
            } else {
                (None, tail)
            };
            let tolerance = match tail {
                [] => 1e-5,
                [Datum::Scalar(tol)] => tol.real_scalar()?,
                _ => return Err("Radau: ожидаются необязательные аргументы J, M и скалярный допуск в этом порядке".into()),
            };
            if tolerance <= 0. {
                return Err("Radau: допуск должен быть положительным числом".into());
            }
            solve_ode(
                f,
                *x0,
                y0,
                *x1,
                index(*n, 0.)?,
                OdeOutput::MathcadTable(OdeMethod::Radau(RadauOptions {
                    tolerance,
                    jacobian,
                    mass,
                    constraints: None,
                    shooting: false,
                })),
                ctx,
            )
        }
        (
            "odesolve_until",
            [Datum::Function(f), Datum::Scalar(x0), y0, Datum::Scalar(x1), Datum::Scalar(n), Datum::Scalar(level), tail @ ..],
        ) => {
            let (direction, component) = match tail {
                [] => (0., 0),
                [Datum::Scalar(value)] => (value.real_scalar()?, 0),
                [Datum::Scalar(value), Datum::Scalar(slot), Datum::Scalar(origin)] => {
                    (value.real_scalar()?, index(*slot, origin.real_scalar()?)?)
                }
                _ => return Err("odesolve_until: ожидаются направление и индекс компоненты".into()),
            };
            solve_ode(
                f,
                *x0,
                y0,
                *x1,
                index(*n, 0.)?,
                OdeOutput::Until(OdeStop {
                    component,
                    level: *level,
                    direction,
                }),
                ctx,
            )
        }
        ("ode_event", [source, Datum::Scalar(level)]) => {
            ode_event(source, *level, 0., ctx).map(Datum::from)
        }
        ("ode_event", [source, Datum::Scalar(level), Datum::Scalar(direction)]) => {
            ode_event(source, *level, direction.real_scalar()?, ctx).map(Datum::from)
        }
        ("odesolve", [Datum::Function(f), Datum::Scalar(x0), y0, Datum::Scalar(x1)]) => {
            solve_ode(f, *x0, y0, *x1, 256, OdeOutput::Final, ctx)
        }
        (
            "odesolve",
            [Datum::Function(f), Datum::Scalar(x0), y0, Datum::Scalar(x1), Datum::Scalar(n)],
        ) => {
            let steps = index(*n, 0.)?;
            solve_ode(f, *x0, y0, *x1, steps, OdeOutput::Final, ctx)
        }
        ("odesolve_table", [Datum::Function(f), Datum::Scalar(x0), y0, Datum::Scalar(x1)]) => {
            solve_ode(f, *x0, y0, *x1, 100, OdeOutput::Table, ctx)
        }
        (
            "odesolve_table",
            [Datum::Function(f), Datum::Scalar(x0), y0, Datum::Scalar(x1), Datum::Scalar(n)],
        ) => {
            let steps = index(*n, 0.)?;
            solve_ode(f, *x0, y0, *x1, steps, OdeOutput::Table, ctx)
        }
        ("identity", [Datum::Scalar(n)]) => {
            let n = index(*n, 0.)?;
            Ok(Datum::Matrix(Arc::new(Matrix::identity(n)?)))
        }
        ("determinant" | "det", [Datum::Matrix(a)]) => a.eliminate(None),
        ("lsolve", [Datum::Matrix(a), Datum::Matrix(b)]) => a.eliminate(Some(b)),
        ("pow", [Datum::Matrix(a), Datum::Scalar(n)]) if n.real_scalar()? == -1. => {
            a.eliminate(Some(&Matrix::identity(a.rows)?))
        }
        ("tr", [Datum::Matrix(a)]) if a.rows == a.cols => {
            Ok(sum((0..a.rows).map(|i| a.get(i, i)))?.into())
        }
        ("atan2", [Datum::Scalar(x), Datum::Scalar(y)]) => {
            real_slice_same_dim(&[*x, *y], "atan2")?;
            if x.number == 0. && y.number == 0. {
                return Err("atan2 не определён в начале координат".into());
            }
            // Mathcad takes (x, y) and returns an angle in (-π, π].
            let angle = if y.number == 0. && x.number < 0. {
                std::f64::consts::PI
            } else {
                y.number.atan2(x.number)
            };
            Ok(Value::scalar(angle)?.into())
        }
        // Mathcad 15 reports zero dimensions for a scalar (including a
        // scalar coeffs result). length still requires a vector.
        ("rows" | "cols", [Datum::Scalar(_)]) => Ok(Value::scalar(0.)?.into()),
        ("length", [Datum::Scalar(_)]) => Err("length требует вектор".into()),
        ("rows" | "cols" | "length", [Datum::NestedMatrix(a)]) => Value::scalar(match op {
            "rows" => a.rows,
            "cols" => a.cols,
            _ => a.rows.max(a.cols),
        } as f64)
        .map(Datum::from),
        ("rows" | "cols" | "length", [Datum::Matrix(a)]) => {
            let size = match op {
                "rows" => a.rows,
                "cols" => a.cols,
                _ => a.values.len(),
            };
            Ok(Value::scalar(size as f64)?.into())
        }
        ("transpose", [Datum::Matrix(a)]) => Ok(Datum::Matrix(Arc::new(a.transpose()))),
        ("vectorSum", [Datum::Matrix(a)]) if a.rows == 1 || a.cols == 1 => {
            Ok(sum(a.values.iter().copied().map(Ok))?.into())
        }
        ("vectorSum", [_]) => Err("оператор суммы элементов требует вектор".into()),
        ("prod", [Datum::Matrix(a)]) if a.rows == 1 || a.cols == 1 => {
            ctx.spend(a.values.len())?;
            let mut values = a.values.iter().copied();
            let first = values.next().ok_or("prod: пустой вектор")?;
            Ok(values
                .try_fold(first, |acc, item| acc.binary("mult", item))?
                .into())
        }
        ("prod", [Datum::Range(span)]) => Ok(fold_range(&mut Ok, *span, "mult", ctx)?.into()),
        ("prod", [_]) => Err("prod требует вектор или диапазон".into()),
        ("sum", [Datum::Matrix(a)]) => Ok(sum(a.values.iter().copied().map(Ok))?.into()),
        ("sum", [Datum::Range(span)]) => Ok(sum(span.values())?.into()),
        ("plus" | "minus", [Datum::Matrix(a), Datum::Matrix(b)]) => {
            Ok(Datum::Matrix(Arc::new(a.zip(b, op)?)))
        }
        ("mult" | "scale", [Datum::Matrix(a), Datum::Matrix(b)]) => a.multiply(b),
        ("mult" | "scale" | "div", [Datum::Matrix(a), Datum::Scalar(b)])
        | ("mult" | "scale", [Datum::Scalar(b), Datum::Matrix(a)]) => {
            let values = a
                .values
                .iter()
                .map(|&value| value.binary(op, *b))
                .collect::<Calc<_>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                a.rows, a.cols, values,
            )?)))
        }
        ("neg" | "minus", [Datum::Matrix(a)]) => {
            let values = a
                .values
                .iter()
                .map(|&value| value.unary("neg"))
                .collect::<Calc<_>>()?;
            Ok(Datum::Matrix(Arc::new(Matrix::from_values(
                a.rows, a.cols, values,
            )?)))
        }
        (_, [Datum::Scalar(a)]) => Ok(a.unary(op)?.into()),
        (_, [Datum::Scalar(a), Datum::Scalar(b)]) => Ok(a.binary(op, *b)?.into()),
        _ => Err(format!(
            "неподдерживаемая операция или тип аргументов: {op}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(rows: usize, cols: usize, entries: &[f64]) -> Arc<Matrix> {
        let values = entries.iter().map(|&x| Value::scalar(x).unwrap()).collect();
        Arc::new(Matrix::from_values(rows, cols, values).unwrap())
    }

    #[test]
    fn native_ode_auto_switches_both_ways_and_retains_mode_in_between() {
        let y = Datum::Matrix(matrix(1, 1, &[1.]));
        let h = Value::scalar(0.1).unwrap();
        let mut sample = |t: Value, state: &Datum| -> Calc<Datum> {
            let value = ode_components(state)?[0].number;
            Ok(Datum::Matrix(matrix(1, 1, &[-t.number * value])))
        };
        let mut implicit = false;
        for (rate, expected) in [
            (1., false),
            (4., false),
            (8., true),
            (4., true),
            (2., false),
        ] {
            let t = Value::scalar(rate).unwrap();
            let slope = sample(t, &y).unwrap();
            implicit = prefer_bdf(&mut sample, t, &y, h, &slope, implicit).unwrap();
            assert_eq!(implicit, expected, "rate={rate}");
        }
    }

    #[test]
    fn determinant_and_linear_solve_allow_row_swaps() {
        let a = matrix(2, 2, &[0., 2., 1., 3.]);
        let b = matrix(2, 1, &[8., 15.]);
        assert_eq!(a.eliminate(None).unwrap().scalar().unwrap().number, -2.);
        let solution = a.eliminate(Some(&b)).unwrap();
        assert!(solution.near(&Datum::Matrix(matrix(2, 1, &[3., 4.]))));
        assert!(matrix(2, 2, &[1., 2., 2., 4.]).eliminate(Some(&b)).is_err());
    }

    #[test]
    fn conditional_evaluates_only_the_selected_branch() {
        let v = |x| Expr::Literal(Value::scalar(x).unwrap());
        let expr = Expr::Conditional(
            Box::new(v(0.)),
            Box::new(Expr::Builtin("div".into(), vec![v(1.), v(0.)])),
            Box::new(v(4.)),
        );
        assert_eq!(expr.eval(&[]).unwrap().scalar().unwrap().number, 4.);
    }

    #[test]
    fn calculus_higher_derivatives_and_range_calls() {
        let v = |number| Expr::Literal(Value::scalar(number).unwrap());
        let make_fn = |body| {
            Expr::Function(Arc::new(Function {
                params: vec!["x".into()],
                body,
            }))
        };
        let poly = || make_fn(Expr::Builtin("pow".into(), vec![Expr::Param(0), v(5.)]));
        let evaluate = |op: &str, args| Expr::Builtin(op.into(), args).eval(&[])?.scalar();
        let metre = Value::constant("m").unwrap();
        for (order, expected, tolerance) in [
            (2., 160., 1e-7),
            (3., 240., 1e-4),
            (4., 240., 5e-3),
            (5., 120., 0.1),
        ] {
            let at = Expr::Literal(metre.multiply_number(2.).unwrap());
            let actual = evaluate("diff", vec![poly(), at, v(order)]).unwrap();
            assert!(
                (actual.number - expected).abs() < tolerance,
                "order {order}: {actual}"
            );
            let unit = metre
                .binary("pow", Value::scalar(5. - order).unwrap())
                .unwrap();
            assert!(actual.compatible(unit));
        }
        for order in [0., 2.5, 9.] {
            assert!(evaluate("diff", vec![poly(), v(2.), v(order)]).is_err());
        }
        let step_range = || Expr::Range(vec![v(2.), v(1.5), v(1.)]);
        for (op, expected) in [("isum", 4.5), ("iprod", 3.)] {
            let actual = evaluate(op, vec![make_fn(Expr::Param(0)), step_range()]).unwrap();
            assert_eq!(actual.number, expected);
        }
    }

    #[test]
    fn high_derivatives_check_accuracy_units_and_failure() {
        let v = |n| Expr::Literal(Value::scalar(n).unwrap());
        let diff = |body, point, n| {
            let f = Expr::Function(Arc::new(Function {
                params: vec!["x".into()],
                body,
            }));
            Expr::Builtin("diff".into(), vec![f, point, v(n)])
                .eval(&[])?
                .scalar()
        };
        let unary = |name: &str| Expr::Builtin(name.into(), vec![Expr::Param(0)]);
        let power = |n| Expr::Builtin("pow".into(), vec![Expr::Param(0), v(n)]);
        let metre = Value::constant("m").unwrap();
        for (n, factorial, sine) in [
            (5., 120., 1_f64.cos()),
            (6., 720., -1_f64.sin()),
            (7., 5040., -1_f64.cos()),
            (8., 40320., 1_f64.sin()),
        ] {
            let point = Expr::Literal(metre.multiply_number(2.).unwrap());
            let actual = diff(power(n), point, n).unwrap().real_scalar().unwrap();
            assert!((actual - factorial).abs() < 1e-3, "order {n}: {actual}");
            let actual = diff(unary("sin"), v(1.), n).unwrap().number;
            assert!((actual - sine).abs() < 1e-5, "order {n}: {actual}");
            let actual = diff(unary("exp"), v(1.), n).unwrap().number;
            assert!(
                (actual - std::f64::consts::E).abs() < 1e-5,
                "order {n}: {actual}"
            );
        }
        let length = diff(power(7.), Expr::Literal(metre), 6.).unwrap();
        assert!(length.compatible(metre));
        assert!((length.number - 5040.).abs() < 1e-4);
        let logarithm = diff(unary("ln"), v(5.), 6.).unwrap().number;
        assert!((logarithm + 120. / 5_f64.powi(6)).abs() < 1e-6);
        for n in [5., 6., 7., 8.] {
            assert!(diff(unary("abs"), v(0.), n)
                .unwrap_err()
                .contains("точность"));
        }
        let large = diff(unary("sin"), v(10000.), 6.).unwrap().number;
        assert!((large + 10000_f64.sin()).abs() < 1e-5);
        let offset = Expr::Builtin("plus".into(), vec![v(1e18), unary("sin")]);
        assert!(diff(offset, v(1.), 8.).unwrap_err().contains("точность"));
    }

    #[test]
    fn polynomial_diff_and_integ_preserve_values_and_dimensions() {
        // f(x) = x^2 + 3*x -> f'(2) = 7, integral_0^3 f(x) dx = 9 + 13.5 = 22.5
        let poly = Arc::new(Function {
            params: vec!["x".into()],
            body: Expr::Builtin(
                "plus".into(),
                vec![
                    Expr::Builtin(
                        "pow".into(),
                        vec![Expr::Param(0), Expr::Literal(Value::scalar(2.).unwrap())],
                    ),
                    Expr::Builtin(
                        "mult".into(),
                        vec![Expr::Literal(Value::scalar(3.).unwrap()), Expr::Param(0)],
                    ),
                ],
            ),
        });
        let deriv = Expr::Builtin(
            "diff".into(),
            vec![
                Expr::Function(poly.clone()),
                Expr::Literal(Value::scalar(2.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        assert!((deriv.number - 7.0).abs() < 1e-8);

        let area = Expr::Builtin(
            "integ".into(),
            vec![
                Expr::Function(poly),
                Expr::Literal(Value::scalar(0.).unwrap()),
                Expr::Literal(Value::scalar(3.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        assert!((area.number - 22.5).abs() < 1e-10);

        // Dimensional test: v(t) = 2 * t -> integ(v, 0 s, 3 s) = 9 s^2, incompatible units fail
        let lin = Arc::new(Function {
            params: vec!["t".into()],
            body: Expr::Builtin(
                "mult".into(),
                vec![Expr::Literal(Value::scalar(2.).unwrap()), Expr::Param(0)],
            ),
        });
        let sec = Value::constant("s").unwrap();
        let meter = Value::constant("m").unwrap();
        let dim_int = Expr::Builtin(
            "integ".into(),
            vec![
                Expr::Function(lin.clone()),
                Expr::Literal(sec.multiply_number(0.).unwrap()),
                Expr::Literal(sec.multiply_number(3.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        let s2 = sec.binary("pow", Value::scalar(2.).unwrap()).unwrap();
        assert!(dim_int.compatible(s2));
        assert!((dim_int.number - 9.0).abs() < 1e-10);

        let bad_units = Expr::Builtin(
            "integ".into(),
            vec![
                Expr::Function(lin),
                Expr::Literal(sec),
                Expr::Literal(meter),
            ],
        )
        .eval(&[]);
        assert!(bad_units.is_err());
    }

    #[test]
    fn vector_product_accepts_ranges_complex_values_and_units() {
        let v = |n| Expr::Literal(Value::scalar(n).unwrap());
        let prod = |arg| Expr::Builtin("prod".into(), vec![arg]).eval(&[])?.scalar();
        let metre = Value::constant("m").unwrap();
        let value = prod(Expr::Matrix(
            1,
            3,
            vec![
                Expr::Literal(metre),
                v(-2.),
                Expr::Literal(metre.multiply_number(3.).unwrap()),
            ],
        ))
        .unwrap();
        assert_eq!(value.number, -6.);
        assert!(value.compatible(metre.binary("mult", metre).unwrap()));
        let z = |im| Expr::Literal(Value::complex(2., im).unwrap());
        assert_eq!(
            prod(Expr::Matrix(2, 1, vec![z(3.), z(-3.)]))
                .unwrap()
                .number,
            13.
        );
        assert_eq!(
            prod(Expr::Range(vec![v(4.), v(3.), v(1.)])).unwrap().number,
            24.
        );
        assert!(prod(Expr::Matrix(2, 2, vec![v(1.), v(2.), v(3.), v(4.)]))
            .unwrap_err()
            .contains("вектор"));
        assert!(prod(v(2.)).is_err());
    }

    #[test]
    fn indexed_sum_and_product_work() {
        let id_fn = Arc::new(Function {
            params: vec!["k".into()],
            body: Expr::Param(0),
        });
        let s = Expr::Builtin(
            "isum".into(),
            vec![
                Expr::Function(id_fn.clone()),
                Expr::Literal(Value::scalar(1.).unwrap()),
                Expr::Literal(Value::scalar(5.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        assert_eq!(s.number, 15.0);

        let p = Expr::Builtin(
            "iprod".into(),
            vec![
                Expr::Function(id_fn),
                Expr::Literal(Value::scalar(1.).unwrap()),
                Expr::Literal(Value::scalar(5.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        assert_eq!(p.number, 120.0);
    }

    #[test]
    fn root_and_polyroots_solve_equations_and_report_nonconvergence() {
        // f(x) = x^2 - 2
        let f = Arc::new(Function {
            params: vec!["x".into()],
            body: Expr::Builtin(
                "minus".into(),
                vec![
                    Expr::Builtin(
                        "pow".into(),
                        vec![Expr::Param(0), Expr::Literal(Value::scalar(2.).unwrap())],
                    ),
                    Expr::Literal(Value::scalar(2.).unwrap()),
                ],
            ),
        });
        let r1 = Expr::Builtin(
            "root".into(),
            vec![
                Expr::Function(f.clone()),
                Expr::Literal(Value::scalar(1.5).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        assert!((r1.number - std::f64::consts::SQRT_2).abs() < 1e-9);

        let r2 = Expr::Builtin(
            "root".into(),
            vec![
                Expr::Function(f),
                Expr::Literal(Value::scalar(0.).unwrap()),
                Expr::Literal(Value::scalar(2.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        assert!((r2.number - std::f64::consts::SQRT_2).abs() < 1e-9);

        // No real root: x^2 + 1 = 0
        let no_root = Arc::new(Function {
            params: vec!["x".into()],
            body: Expr::Builtin(
                "plus".into(),
                vec![
                    Expr::Builtin(
                        "pow".into(),
                        vec![Expr::Param(0), Expr::Literal(Value::scalar(2.).unwrap())],
                    ),
                    Expr::Literal(Value::scalar(1.).unwrap()),
                ],
            ),
        });
        assert!(Expr::Builtin(
            "root".into(),
            vec![
                Expr::Function(no_root),
                Expr::Literal(Value::scalar(1.).unwrap())
            ],
        )
        .eval(&[])
        .is_err());

        // polyroots([1; 0; 1]) -> -i, +i (x^2 + 1 = 0)
        let coeffs = matrix(3, 1, &[1., 0., 1.]);
        let Datum::Matrix(roots) = solve_polyroots(&coeffs).unwrap() else {
            panic!("expected matrix of roots");
        };
        assert_eq!(roots.rows, 2);
        assert!((roots.values[0].number).abs() < 1e-9);
        assert!((roots.values[0].imaginary + 1.0).abs() < 1e-9);
        assert!((roots.values[1].imaginary - 1.0).abs() < 1e-9);
    }

    #[test]
    fn statistics_norm_and_linterp_work() {
        let v = matrix(4, 1, &[1., 2., 3., 4.]);
        let min_v = builtin_eval(
            "min",
            vec![
                Expr::Literal(Value::scalar(5.).unwrap()),
                Expr::Literal(Value::scalar(2.).unwrap()),
            ],
        );
        assert_eq!(min_v, 2.0);
        assert_eq!(stat_extremum(&v.values, true).unwrap().number, 4.0);
        assert_eq!(stat_median(&v.values).unwrap().number, 2.5);
        let stats_args = [Datum::Matrix(v)];
        assert!((stat_dispersion("var", &stats_args).unwrap().number - 1.25).abs() < 1e-12);
        let std = stat_dispersion("Stdev", &stats_args).unwrap().number;
        assert!((std - (5.0_f64 / 3.0).sqrt()).abs() < 1e-12);
        let vec34 = matrix(2, 1, &[3., 4.]);
        assert!((matrix_norm(&vec34.values).unwrap().number - 5.0).abs() < 1e-12);

        let vx = matrix(3, 1, &[0., 2., 4.]);
        let vy = matrix(3, 1, &[0., 10., 30.]);
        assert!(
            (linear_interp(&vx.values, &vy.values, Value::scalar(1.).unwrap())
                .unwrap()
                .number
                - 5.0)
                .abs()
                < 1e-12
        );
        assert!(
            (linear_interp(&vx.values, &vy.values, Value::scalar(3.).unwrap())
                .unwrap()
                .number
                - 20.0)
                .abs()
                < 1e-12
        );
    }

    #[test]
    fn regress_metadata_drives_interp_and_keeps_spline_and_line_paths() {
        let x = matrix(5, 1, &[0., 1., 2., 3., 4.]);
        let y = matrix(5, 1, &[1., 6., 17., 34., 57.]);
        let mut inputs = vec![
            Some(Ok(Datum::Matrix(x).into())),
            Some(Ok(Datum::Matrix(y).into())),
        ];
        let literal = |n| Expr::Literal(Value::scalar(n).unwrap());
        let fit = Expr::Builtin(
            "regress".into(),
            vec![Expr::Ref(0), Expr::Ref(1), literal(2.)],
        )
        .eval(&inputs)
        .unwrap();
        let Datum::Matrix(coefficients) = &fit else {
            panic!("ожидался вектор коэффициентов");
        };
        assert_eq!((coefficients.rows, coefficients.cols), (6, 1));
        for (entry, expected) in coefficients.values.iter().zip([3., 3., 2., 1., 2., 3.]) {
            assert!((entry.number - expected).abs() < 1e-12);
        }
        assert_eq!(
            regression_degree(Value::scalar(2. - 1e-11).unwrap()).unwrap(),
            1
        );
        assert_eq!(
            regression_degree(Value::scalar(2. + 1e-11).unwrap()).unwrap(),
            2
        );
        assert!(regression_degree(Value::scalar(2. + 1e-10).unwrap()).is_err());
        inputs.push(Some(Ok(fit.into())));
        let value = Expr::Builtin(
            "interp".into(),
            vec![Expr::Ref(2), Expr::Ref(0), Expr::Ref(1), literal(2.5)],
        )
        .eval(&inputs)
        .unwrap();
        assert!((value.scalar().unwrap().number - 24.75).abs() < 1e-12);

        let spline = Expr::Builtin("cspline".into(), vec![Expr::Ref(0), Expr::Ref(1)])
            .eval(&inputs)
            .unwrap();
        inputs[2] = Some(Ok(spline.into()));
        let value = Expr::Builtin(
            "interp".into(),
            vec![Expr::Ref(2), Expr::Ref(0), Expr::Ref(1), literal(2.)],
        )
        .eval(&inputs)
        .unwrap();
        assert_eq!(value.scalar().unwrap().number, 17.);
        let line = Expr::Builtin("line".into(), vec![Expr::Ref(0), Expr::Ref(1)])
            .eval(&inputs)
            .unwrap();
        let Datum::Matrix(coefficients) = line else {
            panic!("ожидался вектор коэффициентов линии");
        };
        assert_eq!((coefficients.rows, coefficients.cols), (2, 1));
        assert!((coefficients.values[0].number + 5.).abs() < 1e-12);
        assert!((coefficients.values[1].number - 14.).abs() < 1e-12);
    }

    #[test]
    fn atan2_follows_mathcad_coordinates_and_dimension_rules() {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

        let angle = |x, y| {
            Expr::Builtin("atan2".into(), vec![Expr::Literal(x), Expr::Literal(y)])
                .eval(&[])?
                .scalar()
        };
        let meter = Value::constant("m").unwrap();
        let second = Value::constant("s").unwrap();
        for (x, y, expected) in [
            (1., 0., 0.),
            (0., 1., FRAC_PI_2),
            (-1., -0., PI),
            (0., -1., -FRAC_PI_2),
            (1., 1., FRAC_PI_4),
            (-1., 1., 3. * FRAC_PI_4),
            (-1., -1., -3. * FRAC_PI_4),
            (1., -1., -FRAC_PI_4),
        ] {
            let actual = angle(meter.with_number(x).unwrap(), meter.with_number(y).unwrap())
                .unwrap()
                .real_scalar()
                .unwrap();
            assert!((actual - expected).abs() < 1e-15, "({x}, {y})");
        }
        let zero = meter.with_number(0.).unwrap();
        assert!(angle(zero, zero).unwrap_err().contains("начале координат"));
        assert!(angle(meter, second).is_err());
        assert!(angle(Value::complex(0., 1.).unwrap(), Value::scalar(1.).unwrap()).is_err());
    }

    #[test]
    fn worksheet_variance_and_stdev_mix_scalars_and_arrays_by_case() {
        let mut xml = String::from(
            r#"<worksheet xmlns="http://schemas.mathsoft.com/worksheet30" xmlns:ml="http://schemas.mathsoft.com/math30"><regions>"#,
        );
        let mix = r#"<ml:sequence><ml:real>1</ml:real><ml:matrix rows="1" cols="2"><ml:real>3</ml:real><ml:real>5</ml:real></ml:matrix><ml:matrix rows="2" cols="1"><ml:real>7</ml:real><ml:real>9</ml:real></ml:matrix></ml:sequence>"#;
        let single = "<ml:real>42</ml:real>";
        for (i, (op, args)) in [
            ("var", mix),
            ("Var", mix),
            ("stdev", mix),
            ("Stdev", mix),
            ("var", single),
            ("stdev", single),
            ("Var", single),
            ("Stdev", single),
        ]
        .into_iter()
        .enumerate()
        {
            xml.push_str(&format!(
                r#"<region region-id="{i}" left="0" top="{}"><math><ml:eval><ml:apply><ml:id>{op}</ml:id>{args}</ml:apply></ml:eval></math></region>"#,
                i * 40
            ));
        }
        xml.push_str("</regions></worksheet>");
        let mut sheet = crate::sheet::Sheet::import(&xml).unwrap();
        sheet.full();
        for (i, expected) in [
            "8",
            "10",
            "2.82842712475",
            "3.16227766017",
            "0",
            "0",
            "0",
            "0",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(sheet.display(i).unwrap(), expected);
        }
    }

    #[test]
    fn variance_and_stdev_preserve_dimensions_and_measure_complex_magnitude() {
        let first = Value::complex(1., 2.).unwrap();
        let second = Value::complex(3., 4.).unwrap();
        let meter = Value::constant("m").unwrap();
        let scale = |value: Value, unit: Value| value.binary("mult", unit).unwrap();
        let args: [Datum; 2] = [scale(first, meter).into(), scale(second, meter).into()];
        let meter_squared = meter.binary("pow", Value::scalar(2.).unwrap()).unwrap();
        for (name, expected, unit) in [
            ("var", 2., meter_squared),
            ("Var", 4., meter_squared),
            ("stdev", 2_f64.sqrt(), meter),
            ("Stdev", 2., meter),
        ] {
            let actual = stat_dispersion(name, &args).unwrap();
            assert_eq!(actual, unit.with_number(expected).unwrap());
            assert!(stat_dispersion(name, &[args[0].clone(), second.into()]).is_err());
            assert!(stat_dispersion(name, &[]).is_err());
        }
    }

    #[test]
    fn logarithm_accepts_positive_bases_and_preserves_vector_shape() {
        let literal = |value| Expr::Literal(Value::scalar(value).unwrap());
        let log = |args| Expr::Builtin("log".into(), args).eval(&[]);
        let vector = Expr::Matrix(3, 1, vec![literal(1.), literal(8.), literal(-8.)]);
        let Datum::Matrix(values) = log(vec![vector, literal(2.)]).unwrap() else {
            panic!("ожидался вектор");
        };
        assert_eq!((values.rows, values.cols), (3, 1));
        assert_eq!(values.values[0].number, 0.);
        assert!((values.values[1].number - 3.).abs() < 1e-12);
        assert!((values.values[2].number - 3.).abs() < 1e-12);
        assert!((values.values[2].imaginary - std::f64::consts::PI / 2_f64.ln()).abs() < 1e-12);
        let inverse = log(vec![literal(8.), literal(0.5)]).unwrap();
        assert!((inverse.scalar().unwrap().number + 3.).abs() < 1e-12);
        assert!((log(vec![literal(100.)]).unwrap().scalar().unwrap().number - 2.).abs() < 1e-12);
        assert!(log(vec![literal(0.), literal(2.)]).is_err());
        for base in [-2., 0., 1.] {
            assert!(log(vec![literal(8.), literal(base)]).is_err());
        }
        let dimensional_base = Expr::Literal(Value::constant("m").unwrap());
        assert!(log(vec![literal(8.), dimensional_base]).is_err());
        let bases = || Expr::Matrix(2, 1, vec![literal(2.), literal(0.5)]);
        let Datum::Matrix(values) = log(vec![literal(8.), bases()]).unwrap() else {
            panic!("ожидался вектор оснований");
        };
        assert!((values.values[0].number - 3.).abs() < 1e-12);
        assert!((values.values[1].number + 3.).abs() < 1e-12);
        assert!(log(vec![Expr::Matrix(1, 1, vec![literal(8.)]), bases()]).is_err());
        assert!(log(vec![Expr::Matrix(1, 2, vec![literal(2.), literal(4.)])]).is_err());
    }

    #[test]
    fn rounding_with_places_handles_negative_places_and_complex_components() {
        let literal = |value| Expr::Literal(Value::scalar(value).unwrap());
        let round = |args| Expr::Builtin("round".into(), args).eval(&[]);
        let vector = Expr::Matrix(
            2,
            1,
            vec![
                Expr::Literal(Value::complex(1.236, -2.236).unwrap()),
                literal(-8.744),
            ],
        );
        let Datum::Matrix(values) = round(vec![vector, literal(2.)]).unwrap() else {
            panic!("ожидался вектор");
        };
        assert_eq!((values.rows, values.cols), (2, 1));
        assert_eq!(values.values[0], Value::complex(1.24, -2.24).unwrap());
        assert_eq!(values.values[1].number, -8.74);
        for (number, places, expected) in [
            (125., -1., 130.),
            (-125., -1., -130.),
            (1.005, 2., 1.),
            (2.675, 2., 2.68),
            (0.15, 1., 0.2),
            (1.236, 2. + 1e-11, 1.24),
            (1.234, 0., 1.),
            (1.234, 10_000., 1.234),
            (1.234, -10_000., 0.),
            (1e308, -308., 0.),
        ] {
            assert_eq!(
                round(vec![literal(number), literal(places)])
                    .unwrap()
                    .scalar()
                    .unwrap()
                    .number,
                expected
            );
        }
        assert_eq!(
            round(vec![literal(-2.5)]).unwrap().scalar().unwrap().number,
            -3.
        );
        assert!(round(vec![literal(1.234), literal(0.1)]).is_err());
        assert!(round(vec![literal(1.234), literal(2. + 1e-10)]).is_err());
        let places = Expr::Matrix(2, 1, vec![literal(1.), literal(-1.)]);
        let Datum::Matrix(values) = round(vec![literal(125.25), places]).unwrap() else {
            panic!("ожидался вектор разрядностей");
        };
        assert_eq!(values.values[0].number, 125.3);
        assert_eq!(values.values[1].number, 130.);
        assert!(round(vec![
            Expr::Literal(Value::constant("m").unwrap()),
            literal(1.)
        ])
        .is_err());
    }

    #[test]
    fn arithmetic_mean_combines_scalars_matrices_and_complex_values_with_units() {
        let meter = Value::constant("m").unwrap();
        let centimeter = Value::constant("cm").unwrap();
        let literal = |value: Value| Expr::Literal(value);
        let measured = |number, imaginary, unit| {
            literal(
                Value::complex(number, imaginary)
                    .unwrap()
                    .binary("mult", unit)
                    .unwrap(),
            )
        };
        let mean = |args| Expr::Builtin("mean".into(), args).eval(&[]);
        let matrix = Expr::Matrix(
            1,
            2,
            vec![measured(100., 200., centimeter), measured(3., 4., meter)],
        );
        let actual = mean(vec![matrix, measured(5., 6., meter)])
            .unwrap()
            .scalar()
            .unwrap();
        let expected = Value::complex(3., 4.)
            .unwrap()
            .binary("mult", meter)
            .unwrap();
        assert!(Datum::Scalar(actual).near(&Datum::Scalar(expected)));
        let range = Expr::Range(vec![
            measured(1., 0., Value::scalar(1.).unwrap()),
            measured(5., 0., Value::scalar(1.).unwrap()),
        ]);
        assert_eq!(mean(vec![range]).unwrap().scalar().unwrap().number, 3.);
        let seconds_zero = Value::constant("s").unwrap().with_number(0.).unwrap();
        for args in [
            vec![literal(seconds_zero), measured(2., 0., meter)],
            vec![measured(2., 0., meter), literal(Value::scalar(0.).unwrap())],
        ] {
            assert_eq!(mean(args).unwrap().scalar().unwrap(), meter);
        }
        let meters_zero = meter.with_number(0.).unwrap();
        let all_zero = mean(vec![literal(meters_zero), literal(seconds_zero)]).unwrap();
        assert_eq!(all_zero.scalar().unwrap(), Value::scalar(0.).unwrap());
        assert!(mean(vec![literal(meter), literal(Value::constant("s").unwrap())]).is_err());
        assert!(mean(Vec::new()).is_err());
    }

    #[test]
    fn fourier_functions_propagate_units_and_keep_exact_case() {
        let meter = Value::constant("m").unwrap();
        let second = Value::constant("s").unwrap();
        let signal = |last| {
            let mut values: Vec<_> = (0..7).map(|_| Expr::Literal(meter)).collect();
            values.push(Expr::Literal(last));
            Expr::Matrix(8, 1, values)
        };
        let transform = |name: &str, signal| Expr::Builtin(name.into(), vec![signal]).eval(&[]);
        let Datum::Matrix(output) = transform("FFT", signal(meter)).unwrap() else {
            panic!("ожидался вектор спектра");
        };
        assert_eq!((output.rows, output.cols), (5, 1));
        assert_eq!(output.values[0], meter);
        assert!(output.values.iter().all(|value| value.compatible(meter)));
        let zero_seconds = second.with_number(0.).unwrap();
        let Datum::Matrix(output) = transform("FFT", signal(zero_seconds)).unwrap() else {
            panic!("ожидался вектор спектра");
        };
        assert_eq!(output.values[0], meter.with_number(0.875).unwrap());
        assert!(transform("Fft", signal(meter)).is_err());
        assert!(transform("cfft", signal(second)).is_err());
    }

    fn builtin_eval(op: &str, args: Vec<Expr>) -> f64 {
        Expr::Builtin(op.into(), args)
            .eval(&[])
            .unwrap()
            .scalar()
            .unwrap()
            .number
    }

    #[test]
    fn col_row_augment_stack_and_csv_export_work() {
        let m = matrix(2, 3, &[1., 2., 3., 4., 5., 6.]);
        let c1 = m.column(1).unwrap();
        assert_eq!(c1.rows, 2);
        assert_eq!(c1.cols, 1);
        assert_eq!(c1.values[0].number, 2.0);
        assert_eq!(c1.values[1].number, 5.0);

        let r0 = m.row_vec(0).unwrap();
        assert_eq!(r0.rows, 1);
        assert_eq!(r0.cols, 3);
        assert_eq!(r0.values[2].number, 3.0);

        let aug = c1.augment(&m.column(2).unwrap()).unwrap();
        assert_eq!((aug.rows, aug.cols), (2, 2));
        let csv = Datum::Matrix(Arc::new(aug)).to_csv(',', 6).unwrap();
        assert_eq!(csv, "2,3\n5,6\n");

        let st = r0.stack(&m.row_vec(1).unwrap()).unwrap();
        assert_eq!((st.rows, st.cols), (2, 3));
    }

    #[test]
    fn program_piecewise_accumulation_and_odesolve_match_analytics() {
        // Program: s <- 0; for k in 1..5 { if k > 2 { s <- s + k } else { s <- s + 1 } }; return s
        // Expected: (1 + 1) + (3 + 4 + 5) = 14
        let prog = Expr::Program(vec![
            Stmt::LocalAssign("s".into(), Expr::Literal(Value::scalar(0.).unwrap())),
            Stmt::For {
                var: "k".into(),
                iter: Expr::Range(vec![
                    Expr::Literal(Value::scalar(1.).unwrap()),
                    Expr::Literal(Value::scalar(5.).unwrap()),
                ]),
                body: vec![Stmt::If {
                    cond: Expr::Builtin(
                        "greaterThan".into(),
                        vec![
                            Expr::Local("k".into()),
                            Expr::Literal(Value::scalar(2.).unwrap()),
                        ],
                    ),
                    then_branch: vec![Stmt::LocalAssign(
                        "s".into(),
                        Expr::Builtin(
                            "plus".into(),
                            vec![Expr::Local("s".into()), Expr::Local("k".into())],
                        ),
                    )],
                    else_branch: vec![Stmt::LocalAssign(
                        "s".into(),
                        Expr::Builtin(
                            "plus".into(),
                            vec![
                                Expr::Local("s".into()),
                                Expr::Literal(Value::scalar(1.).unwrap()),
                            ],
                        ),
                    )],
                }],
            },
            Stmt::Return(Expr::Local("s".into())),
        ]);
        assert_eq!(prog.eval(&[]).unwrap().scalar().unwrap().number, 14.0);

        // Cauchy ODE: y'(x) = y, y(0) = 1 -> y(1) = e
        let exp_rhs = Arc::new(Function {
            params: vec!["x".into(), "y".into()],
            body: Expr::Param(1),
        });
        let y1 = Expr::Builtin(
            "odesolve".into(),
            vec![
                Expr::Function(exp_rhs.clone()),
                Expr::Literal(Value::scalar(0.).unwrap()),
                Expr::Literal(Value::scalar(1.).unwrap()),
                Expr::Literal(Value::scalar(1.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap()
        .scalar()
        .unwrap();
        assert!((y1.number - std::f64::consts::E).abs() < 1e-8);

        // Table output: 10 steps -> 11x2 matrix
        let Datum::Matrix(tbl) = Expr::Builtin(
            "odesolve_table".into(),
            vec![
                Expr::Function(exp_rhs),
                Expr::Literal(Value::scalar(0.).unwrap()),
                Expr::Literal(Value::scalar(1.).unwrap()),
                Expr::Literal(Value::scalar(1.).unwrap()),
                Expr::Literal(Value::scalar(10.).unwrap()),
            ],
        )
        .eval(&[])
        .unwrap() else {
            panic!("expected matrix table");
        };
        assert_eq!((tbl.rows, tbl.cols), (11, 2));
        assert!((tbl.get(10, 1).unwrap().number - std::f64::consts::E).abs() < 1e-5);
    }

    fn optimizer_context(budget: &Cell<usize>) -> Context<'_> {
        Context {
            cache: &[],
            params: &[],
            bindings: &[],
            locals: &[],
            budget,
            call_depth: 0,
            write_files: false,
        }
    }

    #[test]
    fn box_optimizer_is_invariant_to_positive_objective_scaling() {
        let budget = Cell::new(1_000_000);
        let ctx = optimizer_context(&budget);
        for scale in [1e-16, 1e-12, 1., 1e12, 1e18] {
            for bounds in [None, Some((&[0.][..], &[10.][..]))] {
                let x = solve_bfgs(
                    |x| Ok(scale * (x[0] - 3.).powi(2)),
                    &[0.],
                    bounds,
                    GradientStencil::Smooth,
                    &ctx,
                )
                .unwrap();
                assert!((x[0] - 3.).abs() < 1e-6, "scale {scale}: {x:?}");
            }
            let point = solve_bfgs(
                |x| Ok(scale * (1e10 * x[0] + (x[1] - 3.).powi(2))),
                &[1., 0.],
                Some((&[0., 0.], &[10., 10.])),
                GradientStencil::Smooth,
                &ctx,
            )
            .unwrap();
            assert!(
                point[0] == 0. && (point[1] - 3.).abs() < 1e-6,
                "scale {scale}: {point:?}"
            );
        }
    }

    #[test]
    fn box_optimizer_resolves_minima_close_to_bounds() {
        let budget = Cell::new(1_000_000);
        let ctx = optimizer_context(&budget);
        for (start, optimum) in [
            (0., 1e-7),
            (0., 1e-6),
            (10., 9.999999),
            (0., 0.),
            (10., 10.),
        ] {
            let got = solve_bfgs(
                |x| {
                    assert!((0. ..=10.).contains(&x[0]));
                    Ok((x[0] - optimum).powi(2))
                },
                &[start],
                Some((&[0.], &[10.])),
                GradientStencil::Smooth,
                &ctx,
            )
            .unwrap();
            assert!((got[0] - optimum).abs() < 1e-9, "{optimum}: {got:?}");
        }
    }

    #[test]
    fn box_optimizer_handles_large_constant_in_objective() {
        let budget = Cell::new(1_000_000);
        let ctx = optimizer_context(&budget);
        for start in [0., 5., 10.] {
            for bounds in [None, Some((&[0.][..], &[10.][..]))] {
                let x = solve_bfgs(
                    |x| Ok(1e10 + (x[0] - 3.).powi(2)),
                    &[start],
                    bounds,
                    GradientStencil::Smooth,
                    &ctx,
                )
                .unwrap();
                assert!((x[0] - 3.).abs() < 1e-5, "{start}: {x:?}");
            }
        }
    }

    #[test]
    fn nsolve_minerr_minimize_and_maximize_work() {
        // System: x^2 + y^2 - 25 = 0, x - y - 1 = 0 -> (4, 3) from guess [3; 2]
        let sys = Arc::new(Function {
            params: vec!["x".into(), "y".into()],
            body: Expr::Matrix(
                2,
                1,
                vec![
                    Expr::Builtin(
                        "minus".into(),
                        vec![
                            Expr::Builtin(
                                "plus".into(),
                                vec![
                                    Expr::Builtin(
                                        "pow".into(),
                                        vec![
                                            Expr::Param(0),
                                            Expr::Literal(Value::scalar(2.).unwrap()),
                                        ],
                                    ),
                                    Expr::Builtin(
                                        "pow".into(),
                                        vec![
                                            Expr::Param(1),
                                            Expr::Literal(Value::scalar(2.).unwrap()),
                                        ],
                                    ),
                                ],
                            ),
                            Expr::Literal(Value::scalar(25.).unwrap()),
                        ],
                    ),
                    Expr::Builtin(
                        "minus".into(),
                        vec![
                            Expr::Builtin("minus".into(), vec![Expr::Param(0), Expr::Param(1)]),
                            Expr::Literal(Value::scalar(1.).unwrap()),
                        ],
                    ),
                ],
            ),
        });
        let guess = Expr::Matrix(
            2,
            1,
            vec![
                Expr::Literal(Value::scalar(3.).unwrap()),
                Expr::Literal(Value::scalar(2.).unwrap()),
            ],
        );
        let Datum::Matrix(sol) = Expr::Builtin("nsolve".into(), vec![Expr::Function(sys), guess])
            .eval(&[])
            .unwrap()
        else {
            panic!("expected matrix solution");
        };
        assert!((sol.get(0, 0).unwrap().number - 4.0).abs() < 1e-7);
        assert!((sol.get(1, 0).unwrap().number - 3.0).abs() < 1e-7);

        // Minimize f(x, y) = (x - 2)^2 + (y + 1)^2 -> (2, -1)
        let obj = Arc::new(Function {
            params: vec!["x".into(), "y".into()],
            body: Expr::Builtin(
                "plus".into(),
                vec![
                    Expr::Builtin(
                        "pow".into(),
                        vec![
                            Expr::Builtin(
                                "minus".into(),
                                vec![Expr::Param(0), Expr::Literal(Value::scalar(2.).unwrap())],
                            ),
                            Expr::Literal(Value::scalar(2.).unwrap()),
                        ],
                    ),
                    Expr::Builtin(
                        "pow".into(),
                        vec![
                            Expr::Builtin(
                                "plus".into(),
                                vec![Expr::Param(1), Expr::Literal(Value::scalar(1.).unwrap())],
                            ),
                            Expr::Literal(Value::scalar(2.).unwrap()),
                        ],
                    ),
                ],
            ),
        });
        let g2 = Expr::Matrix(
            2,
            1,
            vec![
                Expr::Literal(Value::scalar(0.).unwrap()),
                Expr::Literal(Value::scalar(0.).unwrap()),
            ],
        );
        let Datum::Matrix(opt) = Expr::Builtin("minimize".into(), vec![Expr::Function(obj), g2])
            .eval(&[])
            .unwrap()
        else {
            panic!("expected matrix optimum");
        };
        assert!((opt.get(0, 0).unwrap().number - 2.0).abs() < 1e-6);
        assert!((opt.get(1, 0).unwrap().number + 1.0).abs() < 1e-6);
    }
}
