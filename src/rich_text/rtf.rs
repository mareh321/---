use super::{RichText, RunFormat, TextAlignment, TextFormat, TextScript};
use crate::value::Calc;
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
}

impl Default for Group {
    fn default() -> Self {
        Self {
            format: TextFormat::for_heading(0),
            code_page: 1252,
            fallback_count: 1,
            hidden: false,
            invisible_text: false,
        }
    }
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
                group = stack.pop().ok_or(INVALID)?;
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
            Token::Symbol(b'*')
            | Token::Word(
                b"fonttbl" | b"colortbl" | b"stylesheet" | b"info" | b"filetbl" | b"pict"
                | b"object" | b"objdata" | b"fldinst" | b"listtable" | b"listoverridetable"
                | b"header" | b"headerl" | b"headerr" | b"headerf" | b"footer" | b"footerl"
                | b"footerr" | b"footerf" | b"footnote" | b"annotation" | b"pntext" | b"listtext"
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
                text: group.format,
                link: None,
            },
        );
        if character == '\n' {
            rich.paragraphs.push(super::ParagraphFormat {
                alignment: group.format.alignment,
                ..rich.paragraphs[0]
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
