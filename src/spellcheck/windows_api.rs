use super::{Check, Issue};
use std::ops::Range;
use std::time::Duration;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::{
    Foundation::{CO_E_SERVER_STOPPING, RPC_E_CHANGED_MODE, S_FALSE},
    Globalization::{
        ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory, CORRECTIVE_ACTION_DELETE,
        CORRECTIVE_ACTION_GET_SUGGESTIONS, CORRECTIVE_ACTION_REPLACE,
    },
    System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IEnumString,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    },
};

struct Apartment(bool);

impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        // A GUI thread may already have a different COM apartment. In that
        // case it can use COM, and the existing owner balances initialization.
        let status = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if status == RPC_E_CHANGED_MODE {
            return Ok(Self(false));
        }
        status.ok()?;
        Ok(Self(true))
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn with_factory<T>(
    operation: impl Fn(&ISpellCheckerFactory) -> windows::core::Result<T>,
) -> Result<T, String> {
    let run = || {
        let _apartment = Apartment::enter()?;
        let factory =
            unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)? };
        operation(&factory)
    };
    retry_stopping_server(run).map_err(|error| format!("Служба орфографии Windows: {error}"))
}

fn retry_stopping_server<T>(
    mut operation: impl FnMut() -> windows::core::Result<T>,
) -> windows::core::Result<T> {
    // The old factory may belong to a stopping COM server. Retry with a fresh one.
    for delay_ms in [50, 150] {
        match operation() {
            Err(error) if error.code() == CO_E_SERVER_STOPPING => {
                std::thread::sleep(Duration::from_millis(delay_ms));
            }
            result => return result,
        }
    }
    operation()
}

fn with_checker<T>(
    language: &str,
    operation: impl Fn(&ISpellChecker) -> windows::core::Result<T>,
) -> Result<T, String> {
    with_factory(|factory| {
        let language = terminated(language);
        let checker = unsafe { factory.CreateSpellChecker(PCWSTR(language.as_ptr()))? };
        operation(&checker)
    })
}

fn terminated(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .map(|unit| if unit == 0 { b' ' as u16 } else { unit })
        .chain([0])
        .collect()
}

fn take_string(value: PWSTR) -> windows::core::Result<String> {
    if value.is_null() {
        return Ok(String::new());
    }
    // Both COM interfaces transfer the string allocated by the COM allocator.
    unsafe {
        let result = value.to_string();
        CoTaskMemFree(Some(value.as_ptr().cast()));
        Ok(result?)
    }
}

fn strings(enumerator: &IEnumString, limit: usize) -> windows::core::Result<Vec<String>> {
    let mut values = Vec::new();
    for _ in 0..limit {
        let mut item = [PWSTR::null()];
        let status = unsafe { enumerator.Next(&mut item, None) };
        status.ok()?;
        if status == S_FALSE {
            break;
        }
        let value = take_string(item[0])?;
        if !value.is_empty() {
            values.push(value);
        }
    }
    Ok(values)
}

pub(super) fn languages() -> Result<Vec<String>, String> {
    with_factory(|factory| {
        let languages = unsafe { factory.SupportedLanguages()? };
        let mut tags = strings(&languages, usize::MAX)?;
        tags.sort_unstable();
        tags.dedup();
        Ok(tags)
    })
}

pub(super) fn add_word(language: &str, word: &str) -> Result<(), String> {
    let word = terminated(word);
    with_checker(language, |checker| unsafe {
        checker.Add(PCWSTR(word.as_ptr()))
    })
}

fn source_range(text: &str, start: usize, length: usize) -> Option<Range<usize>> {
    let end = start.checked_add(length)?;
    let mut unit = 0;
    let mut first = None;
    for (byte, character) in text.char_indices().chain([(text.len(), '\0')]) {
        if unit == start {
            first = Some(byte);
        }
        if unit >= end {
            return first
                .filter(|_| unit == end && length > 0)
                .map(|first| first..byte);
        }
        unit += character.len_utf16();
    }
    None
}

fn check_buffer(text: &str, inline_math: bool) -> Vec<u16> {
    let mut buffer = terminated(text);
    if inline_math {
        let mut end = 0;
        let mut units = 0;
        for range in list_rs::rich_text::inline_expression_ranges(text) {
            units += text[end..range.start].encode_utf16().count();
            let count = text[range.clone()].encode_utf16().count();
            buffer[units..units + count].fill(b' ' as u16);
            units += count;
            end = range.end;
        }
    }
    buffer
}

pub(super) fn check(body: &str, inline_math: bool, from: usize, language: &str) -> Check {
    let text = &body[from..];
    if text.trim().is_empty() {
        return Ok(None);
    }
    let buffer = check_buffer(text, inline_math);
    with_checker(language, |checker| {
        let problems = unsafe { checker.Check(PCWSTR(buffer.as_ptr()))? };
        loop {
            let mut problem = None;
            let status = unsafe { problems.Next(&mut problem) };
            status.ok()?;
            if status == S_FALSE {
                return Ok(None);
            }
            let Some(problem) = problem else {
                return Ok(None);
            };
            let Some(range) =
                source_range(text, unsafe { problem.StartIndex()? } as usize, unsafe {
                    problem.Length()?
                }
                    as usize)
            else {
                continue;
            };
            let word = &text[range.clone()];
            if word.trim().is_empty() || word.contains(['\r', '\n', '\0']) {
                continue;
            }
            let mut suggestions = match unsafe { problem.CorrectiveAction()? } {
                CORRECTIVE_ACTION_GET_SUGGESTIONS => {
                    let word = terminated(word);
                    let result = unsafe { checker.Suggest(PCWSTR(word.as_ptr()))? };
                    strings(&result, 6)?
                }
                CORRECTIVE_ACTION_REPLACE => {
                    vec![take_string(unsafe { problem.Replacement()? })?]
                }
                CORRECTIVE_ACTION_DELETE => vec![String::new()],
                _ => continue,
            };
            suggestions.retain(|text| !text.contains(['\r', '\n', '\0']));
            return Ok(Some(Issue {
                range: from + range.start..from + range.end,
                suggestions,
            }));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_utf16_error_offsets_and_masks_formulas_without_shifting_text() {
        let text = "🚀 {{ x𐐀 }} опчтка";
        let wide = check_buffer(text, true);
        let masked = String::from_utf16(&wide[..wide.len() - 1]).unwrap();
        assert!(!masked.contains('x'));
        let offset = masked[..masked.find('о').unwrap()].encode_utf16().count();
        assert_eq!(&text[source_range(text, offset, 6).unwrap()], "опчтка");
        assert!(source_range(text, 1, 2).is_none());
    }

    #[test]
    fn retries_only_a_stopping_com_server() {
        let mut attempts = 0;
        let result = retry_stopping_server(|| {
            attempts += 1;
            match attempts {
                1 => Err(windows::core::Error::from_hresult(CO_E_SERVER_STOPPING)),
                _ => Ok("spelling"),
            }
        });
        assert_eq!(result.unwrap(), "spelling");
        assert_eq!(attempts, 2);

        let mut attempts = 0;
        let result = retry_stopping_server(|| {
            attempts += 1;
            Err::<(), _>(windows::core::Error::from_hresult(RPC_E_CHANGED_MODE))
        });
        assert_eq!(result.unwrap_err().code(), RPC_E_CHANGED_MODE);
        assert_eq!(attempts, 1);
    }

    #[test]
    fn installed_windows_dictionaries_find_typos_and_offer_corrections() {
        let Ok(tags) = languages() else {
            return;
        };
        for (tag, text, typo, expected) in [
            ("ru-RU", "Привет, опчтка.", "опчтка", "опечатка"),
            ("en-US", "Hello, speling.", "speling", "spelling"),
        ] {
            if tags.iter().any(|known| known == tag) {
                eprintln!("Checking installed Windows dictionary {tag}");
                let issue = check(text, false, 0, tag).unwrap().unwrap();
                assert_eq!(&text[issue.range], typo);
                assert!(
                    issue.suggestions.iter().any(|word| word == expected),
                    "{tag}: {:?}",
                    issue.suggestions
                );
            }
        }
    }
}
