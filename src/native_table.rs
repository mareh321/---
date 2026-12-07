use crate::parse::{elements, named, Xml};
use crate::Calc;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::io::{Cursor, Read};
#[cfg(feature = "mcp")]
use std::io::{Seek, SeekFrom, Write};

const WS: &str = "http://schemas.mathsoft.com/worksheet30";
const INPUT_TABLE: &str = "01350081-1122-11DB-9380-000D56C6051A";
const STORAGE_SIGNATURE: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
const ARRAY_SIGNATURE: &[u8] = b"\x00\x54\x8c\xc9\x31\x63\xd0\x11\xa6\x8d\x00\xa0\x24\xcf\x05\xd1";
const LIMIT: usize = 2 * 1024 * 1024;
const UNSUPPORTED: &str = "неподдерживаемая структура входной таблицы Mathcad";

pub(crate) fn is_input(component: Xml<'_, '_>) -> bool {
    named(component, WS, "component")
        && component
            .attribute("clsid-buddy")
            .is_some_and(|id| id.eq_ignore_ascii_case(INPUT_TABLE))
}

fn unique<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn binary_item<'a, 'i>(component: Xml<'a, 'i>) -> Option<Xml<'a, 'i>> {
    let id = component.attribute("item-idref")?;
    let binary = elements(component.document().root_element())
        .find(|&node| named(node, WS, "binaryContent"))?;
    unique(
        elements(binary)
            .filter(|&node| named(node, WS, "item") && node.attribute("item-id") == Some(id)),
    )
}

fn read_u32(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn decode(item: Xml<'_, '_>) -> Option<(Vec<u8>, std::ops::Range<usize>)> {
    let text = item.text()?.as_bytes();
    if text.len() > LIMIT * 2 {
        return None;
    }
    let encoded: Vec<_> = text
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    let bytes = STANDARD.decode(encoded).ok()?;
    let data = match item.attribute("content-encoding") {
        Some("gzip") => {
            let mut decoded = Vec::new();
            flate2::read::MultiGzDecoder::new(bytes.as_slice())
                .take(LIMIT as u64 + 1)
                .read_to_end(&mut decoded)
                .ok()?;
            decoded
        }
        None => bytes,
        _ => return None,
    };
    if data.len() > LIMIT {
        return None;
    }
    let at = unique(
        data.windows(STORAGE_SIGNATURE.len())
            .enumerate()
            .filter_map(|(at, bytes)| (bytes == STORAGE_SIGNATURE).then_some(at)),
    )?;
    let size = read_u32(&data, at.checked_sub(4)?)?;
    let end = at.checked_add(size)?;
    data.get(at..end)?;
    Some((data, at..end))
}

struct Table {
    range: std::ops::Range<usize>,
    rows: usize,
    cols: usize,
    values: Vec<f64>,
}

fn contents(storage: &[u8]) -> Option<Table> {
    let mut storage = cfb::CompoundFile::open(Cursor::new(storage)).ok()?;
    let mut data = Vec::new();
    storage
        .open_stream("/Contents")
        .ok()?
        .take(LIMIT as u64)
        .read_to_end(&mut data)
        .ok()?;
    let at = unique(
        data.windows(ARRAY_SIGNATURE.len())
            .enumerate()
            .filter_map(|(at, bytes)| (bytes == ARRAY_SIGNATURE).then_some(at)),
    )?;
    if [16, 20, 24, 28, 32, 36]
        .into_iter()
        .map(|offset| read_u32(&data, at + offset))
        .collect::<Option<Vec<_>>>()?
        != [1, 1, 8, 2, 0, 0]
    {
        return None;
    }
    let cols = read_u32(&data, at + 40)?.checked_add(1)?;
    let rows = read_u32(&data, at + 44)?.checked_add(1)?;
    let count = rows.checked_mul(cols)?;
    if count > crate::eval::MAX_CELLS || read_u32(&data, at + 48)? != count {
        return None;
    }
    let range = at + 52..at + 52 + count * 8;
    let column_major = data
        .get(range.clone())?
        .chunks_exact(8)
        .map(|cell| f64::from_le_bytes(cell.try_into().expect("8 byte chunk")))
        .collect::<Vec<_>>();
    if column_major.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let values = (0..count)
        .map(|index| column_major[index % cols * rows + index / cols])
        .collect();
    Some(Table {
        range,
        rows,
        cols,
        values,
    })
}

pub(crate) fn parse_values(component: Xml<'_, '_>) -> Calc<(usize, usize, Vec<f64>)> {
    let (data, storage) = binary_item(component).and_then(decode).ok_or(UNSUPPORTED)?;
    contents(&data[storage])
        .map(|table| (table.rows, table.cols, table.values))
        .ok_or_else(|| UNSUPPORTED.into())
}

#[cfg(feature = "mcp")]
pub(crate) fn update(
    component: Xml<'_, '_>,
    values: &[f64],
) -> Calc<(std::ops::Range<usize>, String)> {
    let item = binary_item(component).ok_or(UNSUPPORTED)?;
    let reference = component.attribute("item-idref").ok_or(UNSUPPORTED)?;
    if component
        .document()
        .root_element()
        .descendants()
        .filter(|node| node.attribute("item-idref") == Some(reference))
        .count()
        != 1
    {
        return Err("вложение таблицы используется несколькими регионами".into());
    }
    let (mut data, storage_range) = decode(item).ok_or(UNSUPPORTED)?;
    let table = contents(&data[storage_range.clone()]).ok_or(UNSUPPORTED)?;
    if table.values.len() != values.len() || values.iter().any(|value| !value.is_finite()) {
        return Err(
            "в нативной таблице допустимо менять только существующие числовые ячейки".into(),
        );
    }
    let update = || -> std::io::Result<()> {
        let mut storage = cfb::CompoundFile::open(Cursor::new(&mut data[storage_range]))?;
        let mut stream = storage.open_stream("/Contents")?;
        stream.seek(SeekFrom::Start(table.range.start as u64))?;
        for column in 0..table.cols {
            for row in 0..table.rows {
                stream.write_all(&values[row * table.cols + column].to_le_bytes())?;
            }
        }
        stream.flush()
    };
    update().map_err(|error| error.to_string())?;
    if item.attribute("content-encoding") == Some("gzip") {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(&data)
            .map_err(|error| error.to_string())?;
        data = encoder.finish().map_err(|error| error.to_string())?;
    }
    let text = item
        .children()
        .find(|node| node.is_text())
        .ok_or(UNSUPPORTED)?;
    Ok((text.range(), STANDARD.encode(data)))
}

#[cfg(all(test, feature = "mcp"))]
mod tests {
    use super::*;

    #[test]
    fn native_input_table_edits_keep_component_and_recalculate_dependents() {
        let mut bytes = ARRAY_SIGNATURE.to_vec();
        for field in [1_u32, 1, 8, 2, 0, 0, 1, 1, 4] {
            bytes.extend(field.to_le_bytes());
        }
        for value in [2_f64, 3., 10., 20.] {
            bytes.extend(value.to_le_bytes());
        }
        let mut storage = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        {
            let mut stream = storage.create_stream("/Contents").unwrap();
            stream.write_all(&bytes).unwrap();
            stream.flush().unwrap();
        }
        let storage = storage.into_inner().into_inner();
        assert_eq!(
            contents(&storage).map(|table| (table.rows, table.cols, table.values)),
            Some((2, 2, vec![2., 10., 3., 20.]))
        );
        let mut wrapper = (storage.len() as u32).to_le_bytes().to_vec();
        wrapper.extend(storage);
        let payload = STANDARD.encode(wrapper);
        let xml = crate::BLANK.replace("<regions/>", &format!(
            r#"<regions>
                <region region-id="1" top="10"><component clsid-buddy="{INPUT_TABLE}" item-idref="1"><inputs/><outputs><ml:id>Table</ml:id></outputs></component></region>
                <region region-id="2" top="40"><math><ml:eval><ml:apply><ml:id>sum</ml:id><ml:id>Table</ml:id></ml:apply></ml:eval></math></region>
                </regions><binaryContent><item item-id="1">{payload}</item></binaryContent>"#
        ));
        let evaluate = |xml: &str| {
            let mut sheet = crate::sheet::Sheet::import(xml).unwrap();
            sheet.full();
            assert!(sheet.display(0).is_ok(), "{:?}", sheet.display(0));
            sheet.display(1).unwrap()
        };
        assert_eq!(evaluate(&xml), "35");
        assert!(crate::editing::set_native_table_values(&xml, "1", &[8.]).is_err());
        let edited =
            crate::editing::set_native_table_values(&xml, "1", &[8., 10., 3., 20.]).unwrap();
        assert!(edited.contains(&format!("clsid-buddy=\"{INPUT_TABLE}\" item-idref=\"1\"")));
        assert_eq!(evaluate(&edited), "41");
        assert_eq!(evaluate(&xml), "35");
    }
}
