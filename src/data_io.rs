use crate::eval::MAX_CELLS;
use crate::value::{display_number_precision, Calc};
use std::{io::Read, path::Path};

#[derive(Clone, Debug, PartialEq)]
pub struct CsvTable {
    pub headers: Vec<String>,
    pub rows: usize,
    pub cols: usize,
    pub values: Vec<f64>,
}

impl CsvTable {
    pub fn empty(rows: usize, cols: usize) -> Self {
        let rows = rows.clamp(1, 64);
        let cols = cols.clamp(1, 32);
        Self {
            headers: Vec::new(),
            rows,
            cols,
            values: vec![0.0; rows * cols],
        }
    }

    pub fn to_formula(&self, name: &str) -> Calc<String> {
        let name = name.trim();
        if name.is_empty()
            || !name
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        {
            return Err("укажите корректное имя переменной для таблицы (например Data)".into());
        }
        let matrix = self.matrix_literal()?;
        Ok(format!("{name} := {matrix}"))
    }

    pub fn matrix_literal(&self) -> Calc<String> {
        if self.rows == 0 || self.cols == 0 || self.rows * self.cols != self.values.len() {
            return Err("таблица пуста или имеет неверные размеры".into());
        }
        let mut out = String::from("[");
        for r in 0..self.rows {
            if r > 0 {
                out.push_str("; ");
            }
            for c in 0..self.cols {
                if c > 0 {
                    out.push_str(", ");
                }
                let v = self.values[r * self.cols + c];
                if !v.is_finite() {
                    return Err("таблица содержит неконечное число".into());
                }
                out.push_str(&display_number_precision(v, 15));
            }
        }
        out.push(']');
        Ok(out)
    }

    pub fn to_csv_string(&self, delimiter: char, digits: usize) -> String {
        let mut out = String::new();
        if self.headers.len() == self.cols {
            for (index, header) in self.headers.iter().enumerate() {
                if index > 0 {
                    out.push(delimiter);
                }
                if header.contains([delimiter, ',', ';', '\t', '"', '\r', '\n'])
                    || header.trim() != header
                {
                    out.push('"');
                    out.push_str(&header.replace('"', "\"\""));
                    out.push('"');
                } else {
                    out.push_str(header);
                }
            }
            out.push('\n');
        }
        for r in 0..self.rows {
            for c in 0..self.cols {
                if c > 0 {
                    out.push(delimiter);
                }
                out.push_str(&display_number_precision(
                    self.values[r * self.cols + c],
                    digits,
                ));
            }
            out.push('\n');
        }
        out
    }
}

pub(crate) fn windows_1251(byte: u8) -> Option<char> {
    const CYRILLIC: &str = "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—�™љ›њќћџ ЎўЈ¤Ґ¦§Ё©Є«¬­®Ї°±Ііґµ¶·ё№є»јЅѕїАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя";
    if byte.is_ascii() {
        Some(char::from(byte))
    } else {
        CYRILLIC
            .chars()
            .nth(usize::from(byte - 128))
            .filter(|&value| value != '\u{fffd}')
    }
}

fn detect_delimiter(record: &str) -> char {
    let mut quoted = false;
    let mut counts = [0; 3];
    for c in record.chars() {
        match c {
            '"' => quoted = !quoted,
            '\t' if !quoted => counts[0] += 1,
            ';' if !quoted => counts[1] += 1,
            ',' if !quoted => counts[2] += 1,
            _ => {}
        }
    }
    if counts == [0; 3] {
        return ',';
    }
    let highest = counts.into_iter().max().unwrap_or_default();
    ['\t', ';', ','][counts.iter().position(|&n| n == highest).unwrap()]
}

fn csv_records(text: &str) -> Calc<Vec<(usize, &str)>> {
    let mut records = Vec::new();
    let (mut start, mut start_line, mut line) = (0, 1, 1);
    let mut quoted = false;
    for (index, c) in text.char_indices() {
        if c == '"' {
            quoted = !quoted;
        } else if c == '\n' {
            if !quoted {
                let record = text[start..index].trim_matches([' ', '\r']);
                if !record.trim().is_empty() {
                    records.push((start_line, record));
                }
                start = index + 1;
                start_line = line + 1;
            }
            line += 1;
        }
    }
    if quoted {
        return Err(format!(
            "незакрытые кавычки в записи CSV, строка {start_line}"
        ));
    }
    let record = text[start..].trim_matches([' ', '\r']);
    if !record.trim().is_empty() {
        records.push((start_line, record));
    }
    Ok(records)
}

fn split_fields(record: &str, delimiter: char) -> Calc<Vec<String>> {
    let mut fields = Vec::new();
    let mut rest = record;
    loop {
        if let Some(quoted) = rest.trim_start_matches(' ').strip_prefix('"') {
            let mut chunks = quoted.splitn(2, '"');
            let mut field = String::new();
            loop {
                field.push_str(chunks.next().unwrap_or_default());
                let tail = chunks.next().ok_or("незакрытое поле в кавычках")?;
                if let Some(escaped) = tail.strip_prefix('"') {
                    field.push('"');
                    chunks = escaped.splitn(2, '"');
                } else {
                    rest = tail.trim_start_matches(' ');
                    break;
                }
            }
            fields.push(field);
        } else {
            let end = rest.find(delimiter).unwrap_or(rest.len());
            let field = rest[..end].trim();
            if field.contains('"') {
                return Err("кавычки в неэкранированном поле".into());
            }
            fields.push(field.to_owned());
            rest = &rest[end..];
        }
        if rest.is_empty() {
            return Ok(fields);
        }
        rest = rest
            .strip_prefix(delimiter)
            .ok_or("после закрывающей кавычки ожидается разделитель")?;
    }
}

fn parse_cell(raw: &str, allow_decimal_comma: bool) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = if allow_decimal_comma {
        trimmed.replace(',', ".")
    } else {
        trimmed.to_owned()
    };
    normalized.parse::<f64>().ok().filter(|n| n.is_finite())
}

pub fn parse_csv(text: &str) -> Calc<CsvTable> {
    let records = csv_records(text.strip_prefix('\u{feff}').unwrap_or(text))?;
    let delimiter = detect_delimiter(records.first().ok_or("CSV-файл пуст")?.1);
    parse_numeric_table(&records, delimiter != ',', true, |record| {
        split_fields(record, delimiter)
    })
}

fn parse_prn(text: &str) -> Calc<CsvTable> {
    let records: Vec<_> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| (index + 1, line))
        .collect();
    parse_numeric_table(&records, true, false, |line| {
        Ok(line.split_whitespace().map(str::to_owned).collect())
    })
}

fn parse_numeric_table(
    records: &[(usize, &str)],
    allow_decimal_comma: bool,
    allow_header: bool,
    split: impl Fn(&str) -> Calc<Vec<String>>,
) -> Calc<CsvTable> {
    let &(first_line, first) = records.first().ok_or("таблица пуста")?;
    let split_row = |line, record| split(record).map_err(|error| format!("строка {line}: {error}"));
    let first_fields = split_row(first_line, first)?;
    let cols = first_fields.len();
    let has_header = allow_header
        && first_fields
            .iter()
            .any(|field| parse_cell(field, allow_decimal_comma).is_none());
    let (headers, data) = if has_header {
        (first_fields, &records[1..])
    } else {
        (Vec::new(), records)
    };
    let rows = data.len();
    if rows == 0 || cols == 0 || rows.checked_mul(cols).is_none_or(|n| n > MAX_CELLS) {
        return Err("слишком большая или пустая числовая таблица".into());
    }
    let mut values = Vec::with_capacity(rows * cols);
    for &(line, record) in data {
        let fields = split_row(line, record)?;
        if fields.len() != cols {
            return Err(format!(
                "в строке {line} найдено {} столбцов вместо {cols}",
                fields.len()
            ));
        }
        for (column, field) in fields.iter().enumerate() {
            let value = parse_cell(field, allow_decimal_comma).ok_or_else(|| {
                format!(
                    "нечисловое значение «{field}» в строке {line}, столбец {}",
                    column + 1
                )
            })?;
            values.push(value);
        }
    }
    Ok(CsvTable {
        headers,
        rows,
        cols,
        values,
    })
}

fn decode_table_text(bytes: &[u8]) -> Calc<String> {
    if let Some(text) = crate::decode_utf16_bom(bytes) {
        return text;
    }
    if let Some(payload) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        return std::str::from_utf8(payload)
            .map(str::to_owned)
            .map_err(|error| error.to_string());
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_owned());
    }
    bytes
        .iter()
        .map(|&byte| windows_1251(byte).ok_or("неверный байт Windows-1251".to_owned()))
        .collect()
}

pub fn read_csv_file(path: &Path) -> Calc<CsvTable> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > LIMIT {
        return Err("размер файла таблицы превышает 16 МиБ".into());
    }
    let text = decode_table_text(&bytes)?;
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("prn"))
    {
        parse_prn(&text)
    } else {
        parse_csv(&text)
    }
}

pub fn write_csv_file(path: &Path, csv: &str) -> Calc<()> {
    std::fs::write(path, csv.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_csv_with_headers_and_semicolon_decimal_comma() {
        let raw = "x;y\n0,5;1,25\n1,5;3,75\n2,5;6,25\n";
        let table = parse_csv(raw).unwrap();
        assert_eq!(table.headers, vec!["x", "y"]);
        assert_eq!(table.rows, 3);
        assert_eq!(table.cols, 2);
        assert_eq!(table.values, vec![0.5, 1.25, 1.5, 3.75, 2.5, 6.25]);
        let formula = table.to_formula("T").unwrap();
        assert_eq!(formula, "T := [0.5, 1.25; 1.5, 3.75; 2.5, 6.25]");
    }

    #[test]
    fn rejects_jagged_or_non_numeric_csv() {
        assert!(parse_csv("1,2\n3\n").is_err());
        assert!(parse_csv("a,b\n1,text\n").is_err());
    }

    #[test]
    fn csv_quoted_headers_follow_logical_rows_and_round_trip() {
        let csv = "\"Точка, мм, кг\";\"Канал \"\"А\"\"\r\nвторой\"\r\n\"1,5\";2\r\n3;4\r\n";
        let table = parse_csv(csv).unwrap();
        assert_eq!(table.headers, ["Точка, мм, кг", "Канал \"А\"\r\nвторой"]);
        assert_eq!(table.values, [1.5, 2., 3., 4.]);
        assert_eq!(parse_csv(&table.to_csv_string(';', 15)).unwrap(), table);
        assert!(parse_csv("\"Заголовок\n1;2")
            .unwrap_err()
            .contains("строка 1"));
        assert!(parse_csv("\"A\"abc;B\n1;2").is_err());
        assert!(parse_csv("A\tB\n1\t2\n3\t").is_err());
    }

    #[test]
    fn csv_encoding_accepts_windows_1251_and_both_utf16_byte_orders() {
        let parsed = |bytes: &[u8]| parse_csv(&decode_table_text(bytes).unwrap()).unwrap();
        let expected = parse_csv("Ось;Ёмкость\n1;2").unwrap();
        assert_eq!(
            parsed(b"\xce\xf1\xfc;\xa8\xec\xea\xee\xf1\xf2\xfc\n1;2"),
            expected
        );
        for bom in [[0xff, 0xfe], [0xfe, 0xff]] {
            let mut bytes = bom.to_vec();
            for unit in "Ось;Ёмкость\n1;2".encode_utf16() {
                bytes.extend(if bom[0] == 0xff {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            assert_eq!(parsed(&bytes), expected);
            bytes.pop();
            assert!(decode_table_text(&bytes).is_err());
        }
        assert!(decode_table_text(b"\xef\xbb\xbf\xff").is_err());
    }

    #[test]
    fn prn_numeric_import_accepts_whitespace_and_rejects_invalid_rows() {
        let table = parse_prn(" 1.25     -2e1\n\n 3,5\t 4\r\n").unwrap();
        assert_eq!(table.to_formula("M").unwrap(), "M := [1.25, -20; 3.5, 4]");
        assert!(parse_prn("1 2\n\n3").unwrap_err().contains("строке 3"));
        assert!(parse_prn("x y\n1 2").is_err());
        assert!(parse_prn("1 inf").is_err());
    }
}
