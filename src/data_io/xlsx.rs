use super::{DataTable, TableCell, MAX_CELLS, TABLE_FILE_LIMIT};
use crate::value::Calc;
use calamine::{DataRef, Reader, SheetType, Xlsx};
use std::{collections::HashMap, fs::File, io::BufReader, path::Path};

#[derive(Clone, Copy, Default)]
pub struct XlsxImportOptions<'a> {
    pub sheet: &'a str,
    pub range: &'a str,
    pub headers: bool,
    pub mixed: bool,
}

pub fn is_xlsx_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
}

type Position = (u32, u32);

fn cell_position(text: &str) -> Option<Position> {
    let text = text.trim();
    let text = text.strip_prefix('$').unwrap_or(text);
    let split = text.find(|c: char| !c.is_ascii_alphabetic())?;
    let (letters, digits) = text.split_at(split);
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let col = letters.bytes().fold(0_u32, |col, b| {
        col * 26 + u32::from(b.to_ascii_uppercase() - b'A' + 1)
    });
    let digits = digits.strip_prefix('$').unwrap_or(digits);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let row: u32 = digits.parse().ok()?;
    (row > 0 && row <= 1_048_576 && col <= 16_384).then(|| (row - 1, col - 1))
}

fn cell_name((row, mut col): Position) -> String {
    let mut letters = Vec::new();
    loop {
        letters.push(char::from(b'A' + (col % 26) as u8));
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    let letters: String = letters.into_iter().rev().collect();
    format!("{letters}{}", row + 1)
}

fn parse_range(text: &str) -> Calc<(Position, Position)> {
    let (start, end) = text.split_once(':').unwrap_or((text, text));
    let start = cell_position(start);
    let end = cell_position(end);
    match (start, end) {
        (Some(a), Some(b)) if a.0 <= b.0 && a.1 <= b.1 => Ok((a, b)),
        _ => Err("Укажите диапазон Excel в порядке от левой верхней ячейки, например A1:D8".into()),
    }
}

fn size((first, last): (Position, Position)) -> Calc<(usize, usize)> {
    let rows = (last.0 - first.0 + 1) as usize;
    let cols = (last.1 - first.1 + 1) as usize;
    if rows.checked_mul(cols).is_none_or(|n| n > MAX_CELLS) {
        return Err("Диапазон Excel слишком велик. Выберите меньший диапазон".into());
    }
    Ok((rows, cols))
}

pub fn read_xlsx_file(path: &Path, options: XlsxImportOptions<'_>) -> Calc<DataTable> {
    let open_error = |error| format!("{}: {error}", path.display());
    let file = File::open(path).map_err(open_error)?;
    if file.metadata().map_err(open_error)?.len() > TABLE_FILE_LIMIT {
        return Err("размер файла таблицы превышает 16 МиБ".into());
    }
    let mut workbook = Xlsx::new(BufReader::new(file))
        .map_err(|error| format!("Не удалось прочитать XLSX: {error}"))?;
    let selected = options.sheet.trim();
    let worksheet = workbook
        .sheets_metadata()
        .iter()
        .find(|sheet| {
            sheet.typ == SheetType::WorkSheet && (selected.is_empty() || sheet.name == selected)
        })
        .ok_or_else(|| {
            if selected.is_empty() {
                "В книге XLSX нет листов данных".into()
            } else {
                format!("В книге XLSX нет листа «{selected}»")
            }
        })?
        .name
        .clone();
    let range = if options.range.trim().is_empty() {
        None
    } else {
        let range = parse_range(options.range)?;
        size(range)?;
        Some(range)
    };
    let mut source = workbook
        .worksheet_cells_reader(&worksheet)
        .map_err(|error| format!("Лист «{worksheet}»: {error}"))?;
    let mut cells = HashMap::new();
    let mut first = (u32::MAX, u32::MAX);
    let mut last = (0, 0);
    while let Some(cell) = source
        .next_cell_with_formula_metadata()
        .map_err(|error| format!("Лист «{worksheet}»: {error}"))?
    {
        let pos = cell.pos;
        if range
            .is_some_and(|(lo, hi)| pos.0 < lo.0 || pos.0 > hi.0 || pos.1 < lo.1 || pos.1 > hi.1)
        {
            continue;
        }
        let value = (cell.value != DataRef::Empty).then_some(cell.value);
        if value.is_none() && cell.formula.is_none() {
            continue;
        }
        if range.is_none() {
            first = (first.0.min(pos.0), first.1.min(pos.1));
            last = (last.0.max(pos.0), last.1.max(pos.1));
            size((first, last))?;
        }
        cells.insert(pos, value);
    }
    if cells.is_empty() && !(options.mixed && range.is_some()) {
        return Err(format!("Лист «{worksheet}»: выбранный диапазон пуст"));
    }
    let (first, last) = range.unwrap_or((first, last));
    let (height, cols) = size((first, last))?;
    let rows = height - usize::from(options.headers);
    if rows == 0 {
        return Err("В выбранном диапазоне за заголовками нет строк данных".into());
    }
    let mut headers = Vec::new();
    let mut output = Vec::with_capacity(rows * cols);
    for row in first.0..=last.0 {
        for col in first.1..=last.1 {
            let pos = (row, col);
            let invalid =
                |reason: &str| format!("Лист «{worksheet}», ячейка {}: {reason}", cell_name(pos));
            let value = match cells.get(&pos) {
                Some(Some(value)) => value,
                Some(None) => return Err(invalid("у формулы нет сохранённого результата")),
                None => &DataRef::Empty,
            };
            match value {
                DataRef::Error(error) => return Err(invalid(&format!("ошибка Excel {error}"))),
                DataRef::Bool(_) => return Err(invalid("логическое значение Excel")),
                DataRef::DateTime(value) if value.is_duration() => {
                    return Err(invalid("длительность Excel"))
                }
                DataRef::DurationIso(_) => return Err(invalid("длительность Excel")),
                DataRef::DateTime(_) | DataRef::DateTimeIso(_) => {
                    return Err(invalid("дата или время Excel"))
                }
                _ => {}
            }
            if options.headers && row == first.0 {
                headers.push(match value {
                    DataRef::String(s) => s.clone(),
                    DataRef::SharedString(s) => (*s).into(),
                    DataRef::Empty => String::new(),
                    _ => return Err(invalid("ожидался текстовый заголовок")),
                });
            } else {
                output.push(match value {
                    DataRef::Int(n) => TableCell::Number(*n as f64),
                    DataRef::Float(n) if n.is_finite() => TableCell::Number(*n),
                    DataRef::String(s) if options.mixed => TableCell::Text(s.clone()),
                    DataRef::SharedString(s) if options.mixed => TableCell::Text((*s).into()),
                    DataRef::Empty if options.mixed => TableCell::Text(String::new()),
                    DataRef::Empty => return Err(invalid("пустая ячейка")),
                    _ if options.mixed => {
                        return Err(invalid("ожидалось число, текст или пустая ячейка"))
                    }
                    _ => return Err(invalid("ожидалось конечное число Excel")),
                });
            }
        }
    }
    Ok(DataTable {
        headers,
        rows,
        cols,
        cells: output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xlsx_reads_named_range_and_preserves_numbers_and_headers() {
        let workbook = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/table-import.xlsx");
        let table = read_xlsx_file(&workbook, XlsxImportOptions::default()).unwrap();
        assert_eq!(table.cells, [TableCell::Number(99.)]);
        let selected = XlsxImportOptions {
            sheet: "Data Set",
            range: "$B$2:$c$4",
            headers: true,
            mixed: false,
        };
        let table = read_xlsx_file(&workbook, selected).unwrap();
        assert_eq!(table.headers, ["Time", "Signal"]);
        assert_eq!((table.rows, table.cols), (2, 2));
        assert_eq!(table.cells, [1., 4.5, 2., 7.5].map(TableCell::Number));

        for (range, error) in [
            ("B3:D4", "D3"),
            ("D4", "D4"),
            ("B3:C5", "C5"),
            ("A1:XFD1048576", "слишком велик"),
            ("C4:B3", "диапазон Excel"),
            ("A0", "диапазон Excel"),
        ] {
            assert!(
                read_xlsx_file(
                    &workbook,
                    XlsxImportOptions {
                        range,
                        headers: false,
                        ..selected
                    }
                )
                .unwrap_err()
                .contains(error),
                "unexpected diagnostic for {range}"
            );
        }
        let mixed = read_xlsx_file(
            &workbook,
            XlsxImportOptions {
                headers: false,
                range: "C4:D5",
                mixed: true,
                ..selected
            },
        )
        .unwrap();
        assert_eq!(
            mixed.cells,
            [
                TableCell::Number(7.5),
                TableCell::Text("memo".into()),
                TableCell::Text(String::new()),
                TableCell::Text(String::new()),
            ]
        );
        let blank = read_xlsx_file(
            &workbook,
            XlsxImportOptions {
                headers: false,
                range: "E4:E5",
                mixed: true,
                ..selected
            },
        )
        .unwrap();
        assert_eq!(blank.cells, vec![TableCell::Text(String::new()); 2]);
    }
    #[test]
    fn xlsx_reports_cell_types_and_keeps_cached_and_shared_text() {
        let workbook = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/table-import.xlsx");
        let options = XlsxImportOptions {
            sheet: "Types",
            mixed: true,
            ..Default::default()
        };
        for (range, cell, diagnostic) in [
            ("B2", "B2", "дата или время"),
            ("C2", "C2", "дата или время"),
            ("D2", "D2", "дата или время"),
            ("E2", "E2", "длительность"),
            ("B3", "B3", "#DIV/0!"),
            ("C3", "C3", "логическое значение"),
            ("D3", "D3", "нет сохранённого результата"),
            ("B2:E4", "B2", "дата или время"),
        ] {
            let error =
                read_xlsx_file(&workbook, XlsxImportOptions { range, ..options }).unwrap_err();
            assert!(
                error.contains(&format!("«Types», ячейка {cell}")),
                "{error}"
            );
            assert!(error.contains(diagnostic), "{error}");
        }
        let table = read_xlsx_file(
            &workbook,
            XlsxImportOptions {
                range: "B4:E4",
                ..options
            },
        )
        .unwrap();
        assert_eq!(
            table.cells,
            [
                TableCell::Number(46364.),
                TableCell::Text("007".into()),
                TableCell::Text("007".into()),
                TableCell::Number(3.),
            ]
        );
    }
}
