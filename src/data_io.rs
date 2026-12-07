use crate::eval::MAX_CELLS;
use crate::value::{display_number_precision, Calc};
use std::{
    io::{Read, Write},
    ops::Range,
    path::Path,
};

#[cfg(feature = "mcp")]
mod xlsx;
#[cfg(feature = "mcp")]
pub use xlsx::{is_xlsx_path, read_xlsx_file, XlsxImportOptions};

const TABLE_FILE_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum TableEncoding {
    #[default]
    Auto,
    Utf8,
    Utf16,
    Windows1251,
}

#[derive(Clone, Copy, Default)]
pub struct TableImportOptions {
    pub encoding: TableEncoding,
    pub delimiter: Option<char>,
}

pub fn is_prn_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("prn"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct CsvTable {
    pub headers: Vec<String>,
    pub rows: usize,
    pub cols: usize,
    pub values: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TableCell {
    Number(f64),
    Text(String),
}

impl TableCell {
    pub fn from_editor(text: &str) -> Self {
        if let Some(inner) = text.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            return Self::Text(inner.replace("\"\"", "\""));
        }
        parse_cell(text, false).map_or_else(|| Self::Text(text.to_owned()), Self::Number)
    }

    pub fn editor_text(&self) -> String {
        match self {
            Self::Number(value) => value.to_string(),
            Self::Text(text) if text.is_empty() => String::new(),
            Self::Text(text) => quote_formula_text(text),
        }
    }

    fn literal(&self) -> Calc<String> {
        match self {
            Self::Number(value) => number_literal(*value),
            Self::Text(text) => Ok(quote_formula_text(text)),
        }
    }
}

pub(crate) fn quote_formula_text(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

pub(crate) fn push_csv_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        if c == '"' {
            out.push('"');
        }
        out.push(c);
    }
    out.push('"');
}

#[cfg(feature = "mcp")]
pub(crate) fn csv_header_record(headers: &[String], delimiter: char) -> String {
    let mut out = String::new();
    for (index, label) in headers.iter().enumerate() {
        if index != 0 {
            out.push(delimiter);
        }
        push_csv_text(&mut out, label);
    }
    out
}

#[cfg(feature = "mcp")]
pub(crate) fn read_table_headers(record: &str) -> Vec<String> {
    if record.is_empty() {
        return Vec::new();
    }
    split_fields(record, ',').unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataTable {
    pub headers: Vec<String>,
    pub rows: usize,
    pub cols: usize,
    pub cells: Vec<TableCell>,
}

impl From<CsvTable> for DataTable {
    fn from(table: CsvTable) -> Self {
        Self {
            headers: table.headers,
            rows: table.rows,
            cols: table.cols,
            cells: table.values.into_iter().map(TableCell::Number).collect(),
        }
    }
}

impl DataTable {
    pub fn to_formula(&self, name: &str) -> Calc<String> {
        let name = table_name(name)?;
        let matrix = matrix_literal(
            self.rows,
            self.cols,
            self.cells.iter().map(TableCell::literal),
        )?;
        Ok(format!("{name} := {matrix}"))
    }
}

fn table_name(name: &str) -> Calc<&str> {
    let name = name.trim();
    if !name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
    {
        return Err("укажите корректное имя переменной для таблицы (например Data)".into());
    }
    Ok(name)
}

fn number_literal(value: f64) -> Calc<String> {
    if !value.is_finite() {
        return Err("таблица содержит неконечное число".into());
    }
    let compact = display_number_precision(value, 15);
    if compact.parse::<f64>() == Ok(value) {
        Ok(compact)
    } else {
        Ok(format!("{value:e}"))
    }
}

fn matrix_literal(
    rows: usize,
    cols: usize,
    values: impl ExactSizeIterator<Item = Calc<String>>,
) -> Calc<String> {
    if rows == 0 || cols == 0 || rows.checked_mul(cols) != Some(values.len()) {
        return Err("таблица пуста или имеет неверные размеры".into());
    }
    let mut out = String::from("[");
    for (i, value) in values.enumerate() {
        if i > 0 {
            out.push_str(if i % cols == 0 { "; " } else { ", " });
        }
        out.push_str(&value?);
    }
    out.push(']');
    Ok(out)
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
        let name = table_name(name)?;
        let matrix = self.matrix_literal()?;
        Ok(format!("{name} := {matrix}"))
    }

    pub fn matrix_literal(&self) -> Calc<String> {
        matrix_literal(
            self.rows,
            self.cols,
            self.values.iter().copied().map(number_literal),
        )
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

fn csv_records(text: &str, keep_blank: bool) -> Calc<Vec<(usize, &str)>> {
    let mut records = Vec::new();
    let (mut start, mut start_line, mut line) = (0, 1, 1);
    let mut quoted = false;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if c == '"' {
            quoted = !quoted;
        } else if matches!(c, '\n' | '\r') {
            let end = if c == '\r' && chars.peek().is_some_and(|&(_, next)| next == '\n') {
                chars.next().unwrap().0 + 1
            } else {
                index + 1
            };
            if !quoted {
                let record = text[start..index].trim_matches(' ');
                if keep_blank || !record.is_empty() {
                    records.push((start_line, record));
                }
                start = end;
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
    let record = text[start..].trim_matches(' ');
    if start < text.len() && (keep_blank || !record.is_empty()) {
        records.push((start_line, record));
    }
    Ok(records)
}

fn split_fields(record: &str, delimiter: char) -> Calc<Vec<String>> {
    csv_fields(record, delimiter).map(|fields| fields.into_iter().map(|(text, _)| text).collect())
}

fn csv_fields(record: &str, delimiter: char) -> Calc<Vec<(String, bool)>> {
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
            fields.push((field, true));
        } else {
            let end = rest.find(delimiter).unwrap_or(rest.len());
            let field = rest[..end].trim();
            if field.contains('"') {
                return Err("кавычки в неэкранированном поле".into());
            }
            fields.push((field.to_owned(), false));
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
    parse_csv_with_delimiter(text, None)
}

pub fn parse_csv_with_delimiter(text: &str, delimiter: Option<char>) -> Calc<CsvTable> {
    let (records, delimiter) = csv_input(text, delimiter, false)?;
    parse_numeric_table(&records, delimiter != ',', true, |record| {
        split_fields(record, delimiter)
    })
}

fn csv_input(
    text: &str,
    delimiter: Option<char>,
    keep_blank: bool,
) -> Calc<(Vec<(usize, &str)>, char)> {
    if delimiter.is_some_and(|ch| !matches!(ch, ',' | ';' | '\t')) {
        return Err(
            "разделитель таблицы должен быть запятой, точкой с запятой или табуляцией".into(),
        );
    }
    let records = csv_records(text.strip_prefix('\u{feff}').unwrap_or(text), keep_blank)?;
    let first = records.first().ok_or("CSV-файл пуст")?.1;
    let layout = records
        .iter()
        .find(|(_, record)| !record.is_empty())
        .map_or(first, |(_, record)| *record);
    let delimiter = delimiter.unwrap_or_else(|| detect_delimiter(layout));
    Ok((records, delimiter))
}

pub fn parse_mixed_csv(text: &str, delimiter: Option<char>, headers: bool) -> Calc<DataTable> {
    let (records, delimiter) = csv_input(text, delimiter, true)?;
    let rows = records.len() - usize::from(headers);
    let cols = records
        .iter()
        .find(|(_, record)| !record.is_empty())
        .map_or(Ok(1), |(line, record)| {
            csv_fields(record, delimiter)
                .map(|fields| fields.len())
                .map_err(|error| format!("строка {line}: {error}"))
        })?;
    if rows == 0 || rows.checked_mul(cols).is_none_or(|n| n > MAX_CELLS) {
        return Err("слишком большая или пустая таблица".into());
    }
    let mut table = DataTable {
        headers: Vec::new(),
        rows,
        cols,
        cells: Vec::with_capacity(rows * cols),
    };
    for (index, (line, record)) in records.into_iter().enumerate() {
        let fields = if record.is_empty() {
            vec![(String::new(), false); cols]
        } else {
            csv_fields(record, delimiter).map_err(|error| format!("строка {line}: {error}"))?
        };
        if fields.len() != cols {
            return Err(format!(
                "в строке {line} найдено {} столбцов вместо {}",
                fields.len(),
                table.cols
            ));
        }
        if index == 0 && headers {
            table.headers = fields.into_iter().map(|(text, _)| text).collect();
        } else {
            table.cells.extend(
                fields
                    .into_iter()
                    .map(|(text, quoted)| mixed_csv_cell(text, quoted, delimiter)),
            );
        }
    }
    Ok(table)
}

fn mixed_csv_cell(text: String, quoted: bool, delimiter: char) -> TableCell {
    let number = (!quoted)
        .then(|| parse_cell(&text, delimiter != ','))
        .flatten();
    number.map_or_else(|| TableCell::Text(text), TableCell::Number)
}

pub(crate) fn parse_prn(text: &str) -> Calc<CsvTable> {
    let records: Vec<_> = text
        .lines()
        .flat_map(|line| line.split('\r'))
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

fn decode_table_text(bytes: &[u8], encoding: TableEncoding) -> Calc<String> {
    use TableEncoding::*;
    if encoding == Utf16 {
        return crate::decode_utf16_bom(bytes).ok_or("UTF-16 требует BOM в начале файла")?;
    }
    if encoding == Windows1251 {
        return decode_windows1251(bytes);
    }
    if encoding == Utf8 {
        return decode_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes));
    }
    if let Some(text) = crate::decode_utf16_bom(bytes) {
        return text;
    }
    if let Some(payload) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        return decode_utf8(payload);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_owned());
    }
    decode_windows1251(bytes)
}

fn decode_utf8(bytes: &[u8]) -> Calc<String> {
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .map_err(|error| format!("некорректный UTF-8: {error}"))
}

fn decode_windows1251(bytes: &[u8]) -> Calc<String> {
    if bytes.starts_with(b"\xef\xbb\xbf")
        || bytes.starts_with(b"\xff\xfe")
        || bytes.starts_with(b"\xfe\xff")
    {
        return Err("обнаружен BOM Unicode при выбранной кодировке Windows-1251".into());
    }
    bytes
        .iter()
        .map(|&byte| windows_1251(byte).ok_or("неверный байт Windows-1251".to_owned()))
        .collect()
}

pub fn read_csv_file(path: &Path) -> Calc<CsvTable> {
    read_table_file(path, TableImportOptions::default())
}

pub fn read_table_file(path: &Path, options: TableImportOptions) -> Calc<CsvTable> {
    let prn = is_prn_path(path);
    if prn && options.delimiter.is_some() {
        return Err("в PRN разделителями служат пробелы и табуляция".into());
    }
    let text = read_table_text(path, options.encoding)?;
    if prn {
        parse_prn(&text)
    } else {
        parse_csv_with_delimiter(&text, options.delimiter)
    }
}

pub fn read_mixed_csv_file(
    path: &Path,
    options: TableImportOptions,
    headers: bool,
) -> Calc<DataTable> {
    if is_prn_path(path) {
        return Err("PRN поддерживает только числа".into());
    }
    parse_mixed_csv(
        &read_table_text(path, options.encoding)?,
        options.delimiter,
        headers,
    )
}

#[derive(Default)]
pub(crate) struct FormulaCsvOptions {
    pub rows: Option<Range<usize>>,
    pub cols: Option<Range<usize>>,
    pub fill: Option<TableCell>,
    pub delimiter: Option<char>,
}

pub(crate) fn read_formula_csv(path: &Path, options: FormulaCsvOptions) -> Calc<DataTable> {
    let text = read_table_text(path, TableEncoding::default())?;
    let delimiter = options.delimiter.unwrap_or(',');
    if options.rows.is_none() && options.cols.is_none() && options.fill.is_none() {
        return parse_mixed_csv(&text, Some(delimiter), false);
    }

    let (records, delimiter) = csv_input(&text, Some(delimiter), true)?;
    let selected = match options.rows {
        Some(rows) => records
            .get(rows)
            .ok_or("READCSV: диапазон строк выходит за пределы файла")?,
        None => &records,
    };
    let height = selected.len();
    let mut width = options.cols.as_ref().map_or(0, Range::len);
    let mut parsed = Vec::new();
    for &(line, record) in selected {
        let fields = if record.is_empty() {
            Vec::new()
        } else {
            csv_fields(record, delimiter).map_err(|error| format!("строка {line}: {error}"))?
        };
        let fields = if let Some(cols) = &options.cols {
            if !record.is_empty() && cols.end > fields.len() && options.fill.is_none() {
                return Err(format!(
                    "READCSV: диапазон столбцов выходит за пределы строки {line}"
                ));
            }
            fields
                .into_iter()
                .skip(cols.start)
                .take(width)
                .collect::<Vec<_>>()
        } else {
            if !fields.is_empty() && options.fill.is_none() && width != 0 && fields.len() != width {
                return Err(format!(
                    "READCSV: в строке {line} найдено {} столбцов вместо {width}",
                    fields.len()
                ));
            }
            width = width.max(fields.len());
            fields
        };
        if height
            .checked_mul(width.max(1))
            .is_none_or(|n| n > MAX_CELLS)
        {
            return Err("слишком большая таблица READCSV".into());
        }
        parsed.push(fields);
    }
    let cols = width.max(1);
    let missing = options
        .fill
        .unwrap_or_else(|| TableCell::Text(String::new()));
    if let TableCell::Text(text) = &missing {
        let filled = parsed
            .iter()
            .flatten()
            .filter(|(text, quoted)| *quoted || !text.is_empty())
            .count();
        let count = height * cols - filled;
        if count
            .checked_mul(text.len())
            .is_none_or(|bytes| bytes as u64 > TABLE_FILE_LIMIT)
        {
            return Err("READCSV: заполнение пустых ячеек превышает 16 МиБ текста".into());
        }
    }
    let mut cells = Vec::with_capacity(height * cols);
    for fields in parsed {
        let row_start = cells.len();
        cells.extend(fields.into_iter().map(|(text, quoted)| {
            if !quoted && text.is_empty() {
                missing.clone()
            } else {
                mixed_csv_cell(text, quoted, delimiter)
            }
        }));
        cells.resize(row_start + cols, missing.clone());
    }
    Ok(DataTable {
        headers: Vec::new(),
        rows: height,
        cols,
        cells,
    })
}

pub(crate) fn read_formula_prn_text(path: &Path) -> Calc<String> {
    let bytes = read_table_bytes(path, false)?.ok_or("файл PRN не найден")?;
    decode_formula_prn(&bytes)
}

pub(crate) fn read_prn_for_append(path: &Path) -> Calc<Option<Vec<u8>>> {
    read_table_bytes(path, true)
}

pub(crate) fn decode_formula_prn(bytes: &[u8]) -> Calc<String> {
    let ansi_matrix = bytes
        .split(|&byte| matches!(byte, b'\r' | b'\n'))
        .map(|line| line.trim_ascii())
        .find(|line| !line.is_empty() && !line.starts_with(b"//"))
        .and_then(|line| line.strip_prefix(b".MATRIX"))
        .and_then(|rest| rest.first())
        .is_some_and(u8::is_ascii_whitespace);
    let encoding = if ansi_matrix {
        TableEncoding::Windows1251
    } else {
        TableEncoding::Auto
    };
    decode_table_text(bytes, encoding)
}

pub(crate) fn encode_prn_ansi(text: &str) -> Calc<Vec<u8>> {
    let bytes: std::collections::HashMap<_, _> = (128..=255)
        .filter_map(|byte| Some((windows_1251(byte)?, byte)))
        .collect();
    text.chars()
        .map(|character| {
            if character.is_ascii() {
                Ok(character as u8)
            } else {
                bytes.get(&character).copied().ok_or_else(|| {
                    format!("символ «{character}» отсутствует в кодировке PRN Windows-1251")
                })
            }
        })
        .collect()
}

fn read_table_text(path: &Path, encoding: TableEncoding) -> Calc<String> {
    let bytes = read_table_bytes(path, false)?.ok_or("файл таблицы не найден")?;
    decode_table_text(&bytes, encoding)
}

fn read_table_bytes(path: &Path, allow_missing: bool) -> Calc<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let file = match std::fs::File::open(path) {
        Err(error) if allow_missing && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None)
        }
        result => result.map_err(|error| format!("{}: {error}", path.display()))?,
    };
    file.take(TABLE_FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if bytes.len() as u64 > TABLE_FILE_LIMIT {
        return Err("размер файла таблицы превышает 16 МиБ".into());
    }
    Ok(Some(bytes))
}

pub fn write_csv_file(path: &Path, csv: &str) -> Calc<()> {
    std::fs::write(path, csv.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))
}

pub(crate) fn write_formula_table<T>(
    path: &Path,
    prepare: impl FnOnce() -> Calc<(Vec<u8>, T)>,
) -> Calc<T> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xmcd") || ext.eq_ignore_ascii_case("xmcdz"))
    {
        return Err("нельзя использовать лист XMCD или XMCDZ как выходной файл таблицы".into());
    }
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let error = |error| format!("{}: {error}", path.display());
    // Reserve the destination for other worksheet writers while reading and replacing it.
    let mut lock_name = path
        .file_name()
        .ok_or("не указано имя выходного файла")?
        .to_owned();
    lock_name.push(".list-rs-write.lock");
    let lock_path = parent.join(lock_name);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)
        .map_err(|failure| format!("{}: {failure}", lock_path.display()))?;
    struct Reservation(std::path::PathBuf);
    impl Drop for Reservation {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _reservation = Reservation(lock_path);
    let (data, result) = prepare()?;
    if data.len() as u64 > TABLE_FILE_LIMIT {
        return Err("размер файла таблицы превышает 16 МиБ".into());
    }
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
    temporary.write_all(&data).map_err(error)?;
    temporary
        .persist(path)
        .map_err(|failure| error(failure.error))?;
    Ok(result)
}

pub(crate) fn table_significant(value: f64, precision: usize, exponent_width: usize) -> String {
    let scientific = format!("{:.*e}", precision - 1, value);
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exp: i32 = exponent.parse().unwrap();
    let trim_fraction = |text: String| {
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        }
    };
    if exp < -4 || exp >= precision as i32 {
        let sign = if exp < 0 { '-' } else { '+' };
        let magnitude = exp.unsigned_abs();
        return format!(
            "{}e{sign}{magnitude:0exponent_width$}",
            trim_fraction(mantissa.to_owned())
        );
    }
    let decimals = (precision as i32 - 1 - exp) as usize;
    trim_fraction(format!("{value:.decimals$}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_csv_keeps_physical_blank_rows_with_all_line_endings() {
        for end in ["\n", "\r\n", "\r"] {
            let source = ["Label", "1", "", "\"a\rb\"", "", "2", ""].join(end);
            let table = parse_mixed_csv(&source, None, true).unwrap();
            assert_eq!((table.rows, table.cols), (5, 1));
            assert_eq!(
                table.cells,
                [
                    TableCell::Number(1.),
                    TableCell::Text(String::new()),
                    TableCell::Text("a\rb".into()),
                    TableCell::Text(String::new()),
                    TableCell::Number(2.),
                ]
            );
        }
        let table = parse_mixed_csv("\n1;2\n\n3;4\n", None, false).unwrap();
        assert_eq!((table.rows, table.cols), (4, 2));
        assert_eq!(
            table.cells[0..2],
            [
                TableCell::Text(String::new()),
                TableCell::Text(String::new())
            ]
        );
        assert_eq!(table.cells[4..6], table.cells[0..2]);
        assert_eq!(parse_csv("1;2\n\n3;4\n").unwrap().rows, 2);
    }

    #[test]
    fn mixed_csv_keeps_text_types_and_blank_rows() {
        let source = "Label\tValue\tNote\r\n\"007\"\t4.5\t\"a\tb\r\nc\"\r\n\t\t\r\n";
        let table = parse_mixed_csv(source, Some('\t'), true).unwrap();
        assert_eq!(table.headers, ["Label", "Value", "Note"]);
        assert_eq!(
            table.cells,
            [
                TableCell::Text("007".into()),
                TableCell::Number(4.5),
                TableCell::Text("a\tb\r\nc".into()),
                TableCell::Text(String::new()),
                TableCell::Text(String::new()),
                TableCell::Text(String::new()),
            ]
        );
        assert!(parse_mixed_csv("1,2\na\n", Some(','), false).is_err());
    }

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
        let parsed = |bytes: &[u8]| {
            parse_csv(&decode_table_text(bytes, TableEncoding::Auto).unwrap()).unwrap()
        };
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
            assert!(decode_table_text(&bytes, TableEncoding::Auto).is_err());
        }
        assert!(decode_table_text(b"\xef\xbb\xbf\xff", TableEncoding::Auto).is_err());
    }

    #[test]
    fn explicit_encoding_and_delimiter_override_autodetection() {
        let bytes = b"\xd0\x9f, x, y;Z\n1,25;2";
        let auto = decode_table_text(bytes, TableEncoding::Auto).unwrap();
        let forced = decode_table_text(bytes, TableEncoding::Windows1251).unwrap();
        assert_ne!(auto, forced);
        let table = parse_csv_with_delimiter(&forced, Some(';')).unwrap();
        assert_eq!(table.headers, ["Рџ, x, y", "Z"]);
        assert_eq!(table.values, [1.25, 2.]);
        assert!(parse_csv(&forced).is_err());
        assert!(decode_table_text(b"\xce", TableEncoding::Utf8).is_err());
        assert!(decode_table_text(b"A;B", TableEncoding::Utf16).is_err());
        assert!(decode_table_text(b"\xef\xbb\xbfA", TableEncoding::Windows1251).is_err());
    }

    #[test]
    fn prn_export_round_trips_real_values_and_rejects_other_values() {
        use crate::eval::{Datum, Matrix};
        use crate::value::Value;

        let values = [1.2345678901234567, -2e100, 3.5, 4.];
        let matrix = Matrix::from_values(
            2,
            2,
            values
                .into_iter()
                .map(|value| Value::scalar(value).unwrap())
                .collect(),
        )
        .unwrap();
        let prn = Datum::Matrix(matrix.into()).to_prn().unwrap();
        let parsed = parse_prn(&prn).unwrap();
        assert_eq!(parsed.values, values);
        assert!(parsed
            .matrix_literal()
            .unwrap()
            .contains("1.2345678901234567e0"));

        let unit = Value::constant("m").unwrap();
        assert!(Datum::Scalar(unit).to_prn().is_err());
        assert!(Datum::Scalar(Value::complex(1., 2.).unwrap())
            .to_prn()
            .is_err());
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
