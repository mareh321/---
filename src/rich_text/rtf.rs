use super::{
    RichText, RunFormat, TextAlignment, TextFont, TextFormat, TextScript, TextStyle, WebLink,
};
use crate::value::Calc;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_FILE_BYTES: usize = 1024 * 1024;
const MAX_TEXT_CHARS: usize = 32_768;
const INVALID: &str = "Повреждённый или неподдерживаемый RTF";

pub fn import_file(path: &Path) -> Calc<RichText> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Не удалось прочитать RTF: {error}"))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err("Для импорта выберите RTF размером до 1 МиБ".into());
    }
    parse(&bytes).map_err(str::to_owned)
}

#[derive(Clone, Copy)]
struct Group {
    format: TextFormat,
    code_page: i32,
    fallback_count: usize,
    hidden: bool,
    invisible_text: bool,
    destination: Destination,
    heading: TextStyle,
    font: Option<i32>,
    field: Option<usize>,
    link: Option<usize>,
}

impl Default for Group {
    fn default() -> Self {
        Self {
            format: TextFormat::for_heading(0),
            code_page: 1252,
            fallback_count: 1,
            hidden: false,
            invisible_text: false,
            destination: Destination::Body,
            heading: TextStyle::Normal,
            font: None,
            field: None,
            link: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Body,
    FontTable,
    FieldInstruction,
}

fn web_field(instruction: &str) -> Option<WebLink> {
    let (command, argument) = instruction.trim().split_once(char::is_whitespace)?;
    if !command.eq_ignore_ascii_case("HYPERLINK") {
        return None;
    }
    let argument = argument.trim();
    let address = if let Some(quoted) = argument.strip_prefix('"') {
        quoted.strip_suffix('"')?
    } else {
        argument
    };
    if address.contains('"') {
        return None;
    }
    WebLink::parse(address)
}

enum Token<'a> {
    Open,
    Close,
    SourceLineBreak,
    Byte(u8),
    Symbol(u8),
    Word(&'a [u8], Option<i32>),
}

fn take_while<'a>(input: &mut &'a [u8], accepts: impl Fn(&u8) -> bool) -> &'a [u8] {
    let end = input
        .iter()
        .position(|byte| !accepts(byte))
        .unwrap_or(input.len());
    let (taken, rest) = input.split_at(end);
    *input = rest;
    taken
}

fn token<'a>(input: &mut &'a [u8]) -> Result<Token<'a>, &'static str> {
    let (byte, rest) = input.split_first().ok_or(INVALID)?;
    *input = rest;
    match byte {
        b'{' => Ok(Token::Open),
        b'}' => Ok(Token::Close),
        b'\r' | b'\n' => Ok(Token::SourceLineBreak),
        b'\\' => {
            let (&next, rest) = input.split_first().ok_or(INVALID)?;
            if next.is_ascii_alphabetic() {
                let word = take_while(input, u8::is_ascii_alphabetic);
                let negative = input.starts_with(b"-");
                if negative {
                    *input = &input[1..];
                }
                let digits = take_while(input, u8::is_ascii_digit);
                let number = if digits.is_empty() && !negative {
                    None
                } else {
                    let text = std::str::from_utf8(digits).map_err(|_| INVALID)?;
                    let unsigned: i32 = text.parse().map_err(|_| INVALID)?;
                    Some(if negative { -unsigned } else { unsigned })
                };
                if input.starts_with(b" ") {
                    *input = &input[1..];
                }
                Ok(Token::Word(word, number))
            } else if next == b'\'' {
                let hex = rest.get(..2).ok_or(INVALID)?;
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return Err(INVALID);
                }
                let byte = u8::from_str_radix(std::str::from_utf8(hex).map_err(|_| INVALID)?, 16)
                    .map_err(|_| INVALID)?;
                *input = &rest[2..];
                Ok(Token::Byte(byte))
            } else {
                *input = rest;
                Ok(match next {
                    b'\\' | b'{' | b'}' => Token::Byte(next),
                    _ => Token::Symbol(next),
                })
            }
        }
        &byte => Ok(Token::Byte(byte)),
    }
}

fn ansi(byte: u8, code_page: i32) -> Result<char, &'static str> {
    const CYRILLIC: &str = "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—�™љ›њќћџ ЎўЈ¤Ґ¦§Ё©Є«¬­®Ї°±Ііґµ¶·ё№є»јЅѕїАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя";
    const WESTERN: &str = "€�‚ƒ„…†‡ˆ‰Š‹Œ�Ž��‘’“”•–—˜™š›œ�žŸ";
    let decoded = match (byte, code_page) {
        (0..=127, _) | (160..=255, 1252) => Some(char::from(byte)),
        (128..=255, 1251) => CYRILLIC.chars().nth(usize::from(byte - 128)),
        (128..=159, 1252) => WESTERN.chars().nth(usize::from(byte - 128)),
        _ => return Err("Для 8-битного текста RTF поддерживаются Windows-1251 и Windows-1252"),
    };
    decoded.filter(|&c| c != '\u{fffd}').ok_or(INVALID)
}

fn parse(mut input: &[u8]) -> Result<RichText, &'static str> {
    input = input.strip_prefix(b"\xef\xbb\xbf").unwrap_or(input);
    input = input.trim_ascii().strip_prefix(b"{").ok_or(INVALID)?;
    if !matches!(token(&mut input)?, Token::Word(b"rtf", Some(1))) {
        return Err(INVALID);
    }
    let mut group = Group::default();
    let mut stack = vec![group];
    let mut rich = RichText::plain("", group.format);
    let mut fallback: usize = 0;
    let mut high_surrogate = None;
    let mut fonts = HashMap::new();
    let mut font_name = String::new();
    let mut default_font = None;
    let mut fields = Vec::<Option<WebLink>>::new();
    let mut instruction = String::new();
    while !input.is_empty() {
        let current = token(&mut input)?;
        let unit = match current {
            Token::Open => {
                if stack.len() >= 128 {
                    return Err(INVALID);
                }
                stack.push(group);
                fallback = 0;
                continue;
            }
            Token::Close => {
                let parent = stack.pop().ok_or(INVALID)?;
                if group.destination == Destination::FieldInstruction
                    && parent.destination != Destination::FieldInstruction
                {
                    if let Some(index) = group.field {
                        fields[index] = web_field(&instruction);
                    }
                }
                group = parent;
                fallback = 0;
                if stack.is_empty() {
                    break;
                }
                continue;
            }
            Token::SourceLineBreak => continue,
            Token::Word(b"bin", length) => {
                let length = length
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or(INVALID)?;
                input = input.get(length..).ok_or(INVALID)?;
                fallback = fallback.saturating_sub(1);
                continue;
            }
            _ if group.hidden => continue,
            _ if fallback > 0 => {
                fallback -= 1;
                continue;
            }
            Token::Symbol(b'*') if input.starts_with(b"\\fldinst") && group.field.is_some() => {
                continue;
            }
            Token::Word(b"fonttbl", _) => {
                group.destination = Destination::FontTable;
                continue;
            }
            Token::Word(b"fldinst", _) if group.field.is_some() => {
                group.destination = Destination::FieldInstruction;
                instruction.clear();
                continue;
            }
            current if group.destination != Destination::Body => {
                match (group.destination, current) {
                    (Destination::FontTable, Token::Word(b"f", number)) => {
                        group.font = number;
                        font_name.clear();
                    }
                    (Destination::FontTable, Token::Byte(b';')) => {
                        if let (Some(index), Some(font)) =
                            (group.font, TextFont::from_name(font_name.trim()))
                        {
                            fonts.insert(index, font);
                        }
                        font_name.clear();
                    }
                    (Destination::FontTable, Token::Byte(byte))
                        if byte.is_ascii() && font_name.len() < 128 =>
                    {
                        font_name.push(char::from(byte));
                    }
                    (Destination::FieldInstruction, Token::Byte(byte))
                        if byte.is_ascii() && instruction.len() < 4096 =>
                    {
                        instruction.push(char::from(byte));
                    }
                    (Destination::FieldInstruction, Token::Word(..) | Token::Symbol(_)) => {
                        // A field switch or other unsupported control makes the instruction ineligible.
                        instruction.push('\0');
                    }
                    (Destination::FieldInstruction, Token::Byte(_)) => {
                        instruction.push('\0');
                    }
                    _ => {}
                }
                continue;
            }
            Token::Symbol(b'*')
            | Token::Word(
                b"colortbl" | b"stylesheet" | b"info" | b"filetbl" | b"pict" | b"object"
                | b"objdata" | b"fldinst" | b"listtable" | b"listoverridetable" | b"header"
                | b"headerl" | b"headerr" | b"headerf" | b"footer" | b"footerl" | b"footerr"
                | b"footerf" | b"footnote" | b"annotation" | b"pntext" | b"listtext"
                | b"nonshppict" | b"shppict" | b"shp" | b"shptxt" | b"datastore",
                _,
            ) => {
                group.hidden = true;
                continue;
            }
            Token::Word(b"u", number) => {
                let number = number
                    .filter(|n| (-32768..=65535).contains(n))
                    .ok_or(INVALID)?;
                fallback = group.fallback_count;
                number as u16
            }
            Token::Byte(byte) => ansi(byte, group.code_page)? as u16,
            Token::Word(b"par" | b"line", _) => b'\n'.into(),
            Token::Word(b"tab", _) => b'\t'.into(),
            Token::Symbol(b'~') => 0x00a0,
            Token::Symbol(b'_') => 0x2011,
            Token::Symbol(b'-') => 0x00ad,
            Token::Word(b"emdash", _) => 0x2014,
            Token::Word(b"endash", _) => 0x2013,
            Token::Word(b"bullet", _) => 0x2022,
            Token::Word(b"lquote", _) => 0x2018,
            Token::Word(b"rquote", _) => 0x2019,
            Token::Word(b"ldblquote", _) => 0x201c,
            Token::Word(b"rdblquote", _) => 0x201d,
            Token::Word(word, number) => {
                match word {
                    b"uc" => {
                        group.fallback_count = number
                            .and_then(|n| u8::try_from(n).ok())
                            .ok_or(INVALID)?
                            .into();
                    }
                    b"ansicpg" => group.code_page = number.ok_or(INVALID)?,
                    b"mac" => group.code_page = 10000,
                    b"pc" => group.code_page = 437,
                    b"pca" => group.code_page = 850,
                    b"deff" => default_font = number,
                    b"f" => group.font = number,
                    b"field" => {
                        group.field = Some(fields.len());
                        group.link = None;
                        fields.push(None);
                    }
                    b"fldrslt" => group.link = group.field,
                    b"outlinelevel" => {
                        group.heading = match number {
                            Some(0) => TextStyle::Heading1,
                            Some(1) => TextStyle::Heading2,
                            _ => TextStyle::Normal,
                        };
                        if !group.invisible_text {
                            rich.paragraphs.last_mut().unwrap().style = group.heading;
                        }
                    }
                    b"b" => group.format.bold = number != Some(0),
                    b"i" => group.format.italic = number != Some(0),
                    b"ul" => group.format.underline = number != Some(0),
                    b"ulnone" => group.format.underline = false,
                    b"v" => group.invisible_text = number != Some(0),
                    b"super" => group.format.script = TextScript::Superscript,
                    b"sub" => group.format.script = TextScript::Subscript,
                    b"nosupersub" => group.format.script = TextScript::Baseline,
                    b"fs" => {
                        if let Some(half_points) = number.filter(|&n| n > 0) {
                            group.format.size =
                                ((half_points.saturating_add(1) / 2).clamp(6, 72)) as u16;
                        }
                    }
                    b"ql" | b"qc" | b"qr" | b"qj" | b"pard" => {
                        if word == b"pard" {
                            group.heading = TextStyle::Normal;
                            if !group.invisible_text {
                                rich.paragraphs.last_mut().unwrap().style = group.heading;
                            }
                        }
                        group.format.alignment = match word {
                            b"qc" => TextAlignment::Center,
                            b"qr" => TextAlignment::Right,
                            _ => TextAlignment::Left,
                        };
                        if !group.invisible_text {
                            rich.paragraphs.last_mut().unwrap().alignment = group.format.alignment;
                        }
                    }
                    b"plain" => {
                        group.invisible_text = false;
                        group.font = None;
                        group.format = TextFormat {
                            alignment: group.format.alignment,
                            ..TextFormat::for_heading(0)
                        };
                    }
                    _ => {}
                }
                continue;
            }
            Token::Symbol(_) => continue,
        };

        if group.invisible_text {
            continue;
        }
        let character = if let Some(high) = high_surrogate.take() {
            char::decode_utf16([high, unit])
                .next()
                .and_then(Result::ok)
                .ok_or(INVALID)?
        } else if (0xd800..=0xdbff).contains(&unit) {
            high_surrogate = Some(unit);
            continue;
        } else {
            char::from_u32(u32::from(unit)).ok_or(INVALID)?
        };
        if character < ' ' && !matches!(character, '\t' | '\n')
            || matches!(character, '\u{fffe}' | '\u{ffff}')
        {
            continue;
        }
        if rich.formats.len() == MAX_TEXT_CHARS {
            return Err("В текстовом регионе RTF может быть до 32 768 символов");
        }
        rich.push(
            character.encode_utf8(&mut [0; 4]),
            &RunFormat {
                text: TextFormat {
                    font: group
                        .font
                        .or(default_font)
                        .and_then(|id| fonts.get(&id).copied())
                        .unwrap_or(TextFont::Arial),
                    ..group.format
                },
                link: group.link.and_then(|index| fields[index].clone()),
            },
        );
        if character == '\n' {
            rich.paragraphs.push(super::ParagraphFormat {
                alignment: group.format.alignment,
                style: group.heading,
                list: super::ParagraphList::None,
            });
        }
    }
    if !stack.is_empty() || !input.is_empty() || high_surrogate.is_some() {
        return Err(INVALID);
    }
    if rich.body.trim().is_empty() {
        return Err("В RTF нет текста для вставки");
    }
    Ok(rich)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_rtf_heading_font_and_link_in_separate_runs() {
        let rich = parse(br#"{\rtf1\deff2{\fonttbl{\f2 Calibri;}{\f7 Missing;}}
            {\pard\outlinelevel0 {\field{\*\fldinst HYPERLINK "https://example.com/"}{\fldrslt A{\f7 B}}}\par}
            {\pard\outlinelevel1 C\par}
            {\pard D\par}}"#).unwrap();
        let pos = |c| rich.body.find(c).unwrap();
        assert_eq!(
            rich.paragraph_format_at(pos('A')).style,
            TextStyle::Heading1
        );
        assert_eq!(
            rich.paragraph_format_at(pos('C')).style,
            TextStyle::Heading2
        );
        assert_eq!(rich.paragraph_format_at(pos('D')).style, TextStyle::Normal);
        assert_eq!(rich.format_at(pos('A')).font, TextFont::Calibri);
        assert_eq!(rich.format_at(pos('B')).font, TextFont::Arial);
        assert_eq!(rich.format_at(pos('C')).font, TextFont::Calibri);
        assert_eq!(
            rich.link_at(pos('A')).unwrap().as_str(),
            "https://example.com/"
        );
        assert_eq!(rich.link_at(pos('A')), rich.link_at(pos('B')));
        assert!(rich.link_at(pos('C')).is_none());
        assert!(web_field("HYPERLINK relative").is_none());
    }

    #[test]
    fn imports_rtf_report_navigation_into_xmcd() {
        use crate::editing::{insert_region, replace_rich_text_region, NewRegion, PageSettings};
        use crate::report::render_rtf_report;
        use crate::sheet::Sheet;

        let (xml, id) = insert_region(crate::BLANK, 20., 25., NewRegion::Text("Start")).unwrap();
        let mut original =
            RichText::with_style("Web link", TextStyle::Heading2, TextFormat::for_heading(2));
        original.apply(4..8, |format| format.font = TextFont::Consolas);
        original.set_link(0..8, WebLink::parse("https://example.com/"));
        let xml = replace_rich_text_region(&xml, &id, &original, TextStyle::Heading2).unwrap();
        let mut sheet = Sheet::import(&xml).unwrap();
        sheet.full();
        let rtf = render_rtf_report(
            "Round trip",
            &sheet,
            &HashMap::new(),
            &PageSettings::default(),
            None,
            None,
        );
        let imported = parse(rtf.as_bytes()).unwrap();
        let start = imported.body.find("Web link").unwrap();
        let xml = replace_rich_text_region(&xml, &id, &imported, TextStyle::Normal).unwrap();
        let copy = crate::editing::export_xml(&xml, true).unwrap();
        let reopened = Sheet::import(&copy).unwrap();
        let text = reopened.regions[0].visual.rich_text.as_ref().unwrap();
        assert_eq!(text.paragraph_format_at(start).style, TextStyle::Heading2);
        assert_eq!(text.format_at(start + 4).font, TextFont::Consolas);
        assert_eq!(
            text.link_at(start + 4).unwrap().as_str(),
            "https://example.com/"
        );
    }

    #[test]
    fn rejects_bad_headers_truncated_groups_and_binary() {
        for input in [
            &br"{\rtfoobar text}"[..],
            br"{\rtf2 text}",
            br"{\rtf1 text",
            br"{\rtf1 text}}",
            br"{\rtf1 text}{\rtf1 more}",
            br"{\rtf1{\pict\bin10 123}text}",
            br"{\rtf1\u-10179? text}",
            br"{\rtf1\'gg}",
        ] {
            assert!(parse(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn reads_western_bytes_and_scoped_unicode_fallback() {
        let rich = parse(br"{\rtf1\ansi \'e9 {\uc2\u1044\'44?}\u1045?}").unwrap();
        assert_eq!(rich.body, "é ДЕ");
        assert!(parse(br"{\rtf1\ansicpg932 \'e9}").is_err());
    }
}
