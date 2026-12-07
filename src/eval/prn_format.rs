use super::{Datum, Matrix, MAX_CELLS};
use crate::data_io::{encode_prn_ansi, parse_prn, table_significant};
use crate::value::{Calc, Value};
use std::{fmt::Write as _, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Layout {
    complex: bool,
    rows: usize,
    cols: usize,
}

impl Layout {
    fn fields(self) -> String {
        format!("{} {} {}", usize::from(self.complex), self.rows, self.cols)
    }
}

enum Cell {
    Value(Datum),
    Matrix(usize, Layout),
}

fn read_cell(input: &mut &str, complex: bool) -> Calc<Cell> {
    *input = input.trim_start();
    if let Some(text) = input.strip_prefix('"') {
        let (text, rest) = text.split_once('"').ok_or("незакрытая строка в PRN")?;
        if rest.starts_with(|c: char| !c.is_whitespace()) {
            return Err("неподдерживаемая кавычка внутри строки PRN".into());
        }
        *input = rest;
        return Ok(Cell::Value(Datum::Text(text.into())));
    }
    if let Some(reference) = input.strip_prefix('{') {
        let (reference, rest) = reference
            .split_once('}')
            .ok_or("незакрытая ссылка на матрицу PRN")?;
        let (id, layout) = read_layout(reference.split(','))?;
        *input = rest;
        return Ok(Cell::Matrix(id, layout));
    }
    let real = read_number(input)?;
    let number = if complex {
        *input = input
            .trim_start()
            .strip_prefix(',')
            .ok_or("нет мнимой части числа в PRN")?;
        Value::complex(real, read_number(input)?)?
    } else {
        Value::scalar(real)?
    };
    Ok(Cell::Value(number.into()))
}

fn read_number(input: &mut &str) -> Calc<f64> {
    let text = input.trim_start();
    let end = text
        .find(|character: char| character.is_whitespace() || character == ',')
        .unwrap_or(text.len());
    *input = &text[end..];
    text[..end]
        .parse::<f64>()
        .map_err(|_| "неверное число в матрице PRN".into())
}

fn read_layout<'a>(fields: impl IntoIterator<Item = &'a str>) -> Calc<(usize, Layout)> {
    let mut values = [0; 4];
    let mut fields = fields.into_iter();
    for value in &mut values {
        *value = fields
            .next()
            .and_then(|field| field.trim().parse().ok())
            .ok_or("неверное поле заголовка PRN")?;
    }
    let [id, kind, rows, cols] = values;
    if fields.next().is_some() || kind > 1 || rows == 0 || cols == 0 {
        return Err("некорректный заголовок матрицы PRN".into());
    }
    Ok((
        id,
        Layout {
            complex: kind == 1,
            rows,
            cols,
        },
    ))
}

pub(super) fn read(text: &str) -> Calc<Datum> {
    let mut input = text.trim_start();
    while input.starts_with("//") {
        input = input
            .split_once(['\r', '\n'])
            .map_or("", |(_, rest)| rest.trim_start());
    }
    if !input.starts_with(".MATRIX") {
        let table = parse_prn(text)?;
        let values = table
            .values
            .into_iter()
            .map(Value::scalar)
            .collect::<Calc<_>>()?;
        return Ok(Datum::Matrix(Arc::new(Matrix::from_values(
            table.rows, table.cols, values,
        )?)));
    }
    let mut blocks = Vec::new();
    let mut remaining = MAX_CELLS;
    while !input.is_empty() {
        let (header, rest) = input
            .split_once(['\r', '\n'])
            .ok_or("в матрице PRN отсутствуют ячейки")?;
        let mut fields = header.split_whitespace();
        if fields.next() != Some(".MATRIX") {
            return Err("ожидался заголовок .MATRIX в PRN".into());
        }
        let (id, layout) = read_layout(fields)?;
        if id != blocks.len() {
            return Err("неверный номер блока PRN".into());
        }
        let count = layout
            .rows
            .checked_mul(layout.cols)
            .filter(|&count| count <= remaining)
            .ok_or("слишком большая матрица PRN")?;
        remaining -= count;
        input = rest;
        let cells = (0..count)
            .map(|_| read_cell(&mut input, layout.complex))
            .collect::<Calc<Vec<_>>>()?;
        blocks.push((layout, cells));
        input = input.trim_start();
    }

    let mut built = vec![None; blocks.len()];
    for (id, (layout, cells)) in blocks.into_iter().enumerate().rev() {
        let values = cells
            .into_iter()
            .map(|cell| match cell {
                Cell::Value(value) => Ok(value),
                Cell::Matrix(target, expected) => {
                    let (actual, matrix) = built.get_mut(target).and_then(Option::take).ok_or(
                        "PRN содержит отсутствующую или повторную ссылку на вложенную матрицу",
                    )?;
                    if expected != actual {
                        return Err(
                            "описание вложенной матрицы PRN не совпадает с её блоком".into()
                        );
                    }
                    Ok(matrix)
                }
            })
            .collect::<Calc<_>>()?;
        built[id] = Some((layout, Datum::array(layout.rows, layout.cols, values)?));
    }
    if built.iter().skip(1).any(Option::is_some) {
        return Err("PRN содержит неиспользуемый блок матрицы".into());
    }
    built[0]
        .take()
        .map(|(_, value)| value)
        .ok_or("пустая матрица PRN".into())
}

fn layout(matrix: &Datum) -> Calc<Layout> {
    let (rows, cols, complex) = match matrix {
        Datum::Matrix(matrix) => (
            matrix.rows,
            matrix.cols,
            matrix.values.iter().any(|value| value.imaginary != 0.),
        ),
        Datum::NestedMatrix(matrix) => (
            matrix.rows,
            matrix.cols,
            matrix
                .items
                .iter()
                .any(|item| matches!(item, Datum::Scalar(value) if value.imaginary != 0.)),
        ),
        _ => return Err("функция PRN требует матрицу".into()),
    };
    Ok(Layout {
        rows,
        cols,
        complex,
    })
}

pub(super) fn append(existing: Option<&str>, trailing: Datum) -> Calc<Datum> {
    let tail = layout(&trailing)?;
    let Some(existing) = existing else {
        return Ok(trailing);
    };
    let first = read(existing)?;
    let head = layout(&first)?;
    if head.cols != tail.cols {
        return Err("число столбцов в файле PRN и добавляемой матрице различается".into());
    }
    let rows = head.rows + tail.rows;
    let count = rows
        .checked_mul(head.cols)
        .filter(|&count| count <= MAX_CELLS)
        .ok_or("слишком большая объединённая матрица PRN")?;
    if let (Datum::Matrix(first), Datum::Matrix(last)) = (&first, &trailing) {
        return Ok(Datum::Matrix(Arc::new(first.stack(last)?)));
    }
    let mut cells = Vec::with_capacity(count);
    for matrix in [first, trailing] {
        match matrix {
            Datum::Matrix(matrix) => cells.extend(matrix.values.iter().copied().map(Datum::from)),
            Datum::NestedMatrix(matrix) => cells.extend(matrix.items.iter().cloned()),
            _ => unreachable!("checked by layout"),
        }
    }
    Datum::array(rows, head.cols, cells)
}

fn write_value(
    out: &mut String,
    value: &Value,
    complex: bool,
    precision: usize,
    width: usize,
) -> Calc<()> {
    if !value.dimensionless() || !value.number.is_finite() || !value.imaginary.is_finite() {
        return Err("PRN требует конечных чисел без единиц измерения".into());
    }
    let width = width - 1;
    let real = table_significant(value.number, precision, 3);
    write!(out, " {real:>width$}").expect("writing to a String");
    if complex {
        let imaginary = table_significant(value.imaginary, precision, 3);
        write!(out, ",  {imaginary:>width$}").expect("writing to a String");
    }
    Ok(())
}

pub(super) fn write(matrix: &Datum, precision: usize, width: usize) -> Calc<Vec<u8>> {
    let root = layout(matrix)?;
    if let Datum::Matrix(matrix) = matrix {
        if !root.complex {
            let mut out = String::new();
            for row in matrix.values.chunks_exact(matrix.cols) {
                for value in row {
                    write_value(&mut out, value, false, precision, width)?;
                }
                out.push_str("\r\n");
            }
            return Ok(out.into_bytes());
        }
    }

    let mut out = String::from("// Datafile written by List-rs\r\n");
    let mut pending = vec![(matrix, root)];
    let mut id = 0;
    let mut remaining = MAX_CELLS;
    while let Some(&(matrix, layout)) = pending.get(id) {
        remaining = remaining
            .checked_sub(layout.rows * layout.cols)
            .ok_or("слишком большая матрица PRN")?;
        write!(out, "\r\n.MATRIX {id} {}\r\n", layout.fields()).expect("writing to a String");
        match matrix {
            Datum::Matrix(array) => {
                for value in &array.values {
                    write_value(&mut out, value, layout.complex, precision, width)?;
                }
            }
            Datum::NestedMatrix(array) => {
                for item in &array.items {
                    match item {
                        Datum::Scalar(value) => {
                            write_value(&mut out, value, layout.complex, precision, width)?
                        }
                        Datum::Text(text) => {
                            if text
                                .chars()
                                .any(|c| c == '"' || (c.is_control() && c != '\t'))
                            {
                                return Err(
                                    "строка PRN не может содержать кавычку или перевод строки"
                                        .into(),
                                );
                            }
                            write!(out, " \"{text}\"").expect("writing to a String");
                        }
                        Datum::Matrix(_) | Datum::NestedMatrix(_) => {
                            let child = self::layout(item)?;
                            let kind = usize::from(child.complex);
                            write!(
                                out,
                                " {{{},{kind},{},{}}}",
                                pending.len(),
                                child.rows,
                                child.cols
                            )
                            .expect("writing to a String");
                            pending.push((item, child));
                        }
                        _ => return Err("неподдерживаемая ячейка PRN".into()),
                    }
                }
            }
            _ => unreachable!("checked by layout"),
        }
        id += 1;
    }
    encode_prn_ansi(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_prn_roundtrips_nested_complex_and_text_cells() {
        let source = concat!(
            ".MATRIX 0 0 2 2\r\n {1,0,1,2} \"Z\" {2,0,1,2} {3,0,1,1}",
            "\r\n.MATRIX 1 0 1 2\r\n       1 \"A\"",
            "\r\n.MATRIX 2 0 1 2\r\n {4,1,1,1}      -4",
            "\r\n.MATRIX 3 0 1 1\r\n       9",
            "\r\n.MATRIX 4 1 1 1\r\n       2,        3",
        );
        let matrix = read(source).unwrap();
        let encoded = write(&matrix, 4, 8).unwrap();
        let encoded = std::str::from_utf8(&encoded).unwrap();
        assert_eq!(encoded.split_once(".MATRIX").unwrap().1, &source[7..]);
        assert_eq!(read(encoded).unwrap(), matrix);
        assert!(read(".MATRIX 0 0 1 1\n {0,0,1,1}").is_err());
        assert!(read(".MATRIX 0 0 1 1\n {1,0,2,1}\n.MATRIX 1 0 1 1\n 3").is_err());
        assert!(read(".MATRIX 0 0 999999 2\n 1").is_err());
        assert!(read(".MATRIX 0 0 1 1\n \"a\"b\"").is_err());

        let russian = read(".MATRIX 0 0 1 2\n \"Привет\" \"\"").unwrap();
        assert!(write(&russian, 4, 8)
            .unwrap()
            .ends_with(b" \"\xcf\xf0\xe8\xe2\xe5\xf2\" \"\""));
        let unrepresentable = read(".MATRIX 0 0 1 1\n \"😀\"").unwrap();
        assert!(write(&unrepresentable, 4, 8).is_err());
    }
}
