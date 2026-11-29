use crate::editing::{
    paragraph_text_format, text_heading, TextAlignment, TextFont, TextFormat, TextScript,
    TextStyle, LIST_NS,
};
use crate::parse::{elements, named, Xml};
use std::ops::Range;

const WS: &str = "http://schemas.mathsoft.com/worksheet30";

#[derive(Clone, Debug)]
pub struct RichText {
    pub body: String,
    paragraphs: Vec<ParagraphFormat>,
    formats: Vec<TextFormat>,
    initial: TextFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParagraphFormat {
    pub style: TextStyle,
    pub alignment: TextAlignment,
    pub list: ParagraphList,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParagraphList {
    #[default]
    None,
    Bulleted,
    Numbered,
}

impl ParagraphList {
    pub(crate) fn xml_value(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Bulleted => Some("bulleted"),
            Self::Numbered => Some("numbered"),
        }
    }
}

pub struct RichParagraph<'a> {
    pub format: ParagraphFormat,
    pub text: &'a str,
    pub runs: Vec<(&'a str, TextFormat)>,
    pub number: usize,
}

impl RichText {
    pub fn plain(body: &str, format: TextFormat) -> Self {
        Self::with_style(body, TextStyle::Normal, format)
    }

    pub fn with_style(body: &str, style: TextStyle, format: TextFormat) -> Self {
        Self {
            body: body.to_owned(),
            paragraphs: vec![
                ParagraphFormat {
                    style,
                    alignment: format.alignment,
                    list: ParagraphList::None,
                };
                body.matches('\n').count() + 1
            ],
            formats: vec![format; body.chars().count()],
            initial: format,
        }
    }

    pub(crate) fn from_xml(text: Xml<'_, '_>) -> Option<Self> {
        let first = elements(text).next()?;
        let initial = paragraph_text_format(first)?;
        let mut rich = Self::plain("", initial);
        rich.paragraphs.clear();
        for (index, paragraph) in elements(text).enumerate() {
            if !named(paragraph, WS, "p") {
                return None;
            }
            let format = paragraph_text_format(paragraph)?;
            if index > 0 {
                rich.push("\n", format);
            }
            let style = TextStyle::from_heading_level(text_heading(
                paragraph.attribute("style").unwrap_or("Normal"),
            ));
            let paragraph_format = ParagraphFormat {
                style,
                alignment: format.alignment,
                list: match paragraph.attribute((LIST_NS, "list")) {
                    None => ParagraphList::None,
                    Some("bulleted") => ParagraphList::Bulleted,
                    Some("numbered") => ParagraphList::Numbered,
                    _ => return None,
                },
            };
            rich.paragraphs.push(paragraph_format);
            let start = rich.body.len();
            rich.read_children(paragraph, format, 0)?;
            rich.paragraphs.extend(std::iter::repeat_n(
                paragraph_format,
                rich.body[start..].matches('\n').count(),
            ));
        }
        Some(rich)
    }

    fn push(&mut self, text: &str, format: TextFormat) {
        self.body.push_str(text);
        self.formats
            .extend(std::iter::repeat_n(format, text.chars().count()));
    }

    fn read_children(
        &mut self,
        parent: Xml<'_, '_>,
        format: TextFormat,
        depth: usize,
    ) -> Option<()> {
        if depth > 24 {
            return None;
        }
        for node in parent.children() {
            if node.is_text() {
                let text = node.text()?;
                if text.trim().is_empty()
                    && text.contains('\n')
                    && elements(parent).next().is_some()
                {
                    continue;
                }
                self.push(text, format);
                continue;
            }
            if !node.is_element() {
                continue;
            }
            if node.tag_name().namespace() != Some(WS) {
                return None;
            }
            let mut next = format;
            match node.tag_name().name() {
                "b" => next.bold = true,
                "i" => next.italic = true,
                "u" => next.underline = true,
                "f" => {
                    next.script = match node.attribute((LIST_NS, "script")) {
                        None => next.script,
                        Some("super") => TextScript::Superscript,
                        Some("sub") => TextScript::Subscript,
                        _ => return None,
                    };
                    if !matches!(node.attribute("charset"), None | Some("0")) {
                        return None;
                    }
                    if let Some(family) = node.attribute("family") {
                        next.font = TextFont::OPTIONS
                            .into_iter()
                            .find(|font| font.name().eq_ignore_ascii_case(family))?;
                    }
                    if let Some(size) = node.attribute("size") {
                        next.size = size
                            .parse::<u16>()
                            .ok()
                            .filter(|size| (6..=72).contains(size))?;
                    }
                }
                _ => return None,
            }
            self.read_children(node, next, depth + 1)?;
        }
        Some(())
    }

    pub fn format_at(&self, index: usize) -> TextFormat {
        self.formats.get(index).copied().unwrap_or(self.initial)
    }

    pub fn apply(&mut self, range: Range<usize>, action: impl Fn(&mut TextFormat)) {
        let end = range.end.min(self.formats.len());
        for format in &mut self.formats[range.start.min(end)..end] {
            action(format);
        }
    }

    fn paragraph_index(&self, char_index: usize) -> usize {
        self.body
            .chars()
            .take(char_index)
            .filter(|&c| c == '\n')
            .count()
    }

    pub fn paragraph_format_at(&self, char_index: usize) -> ParagraphFormat {
        self.paragraphs[self.paragraph_index(char_index)]
    }

    pub fn apply_paragraph_format(
        &mut self,
        selection: Range<usize>,
        change: impl Fn(&mut ParagraphFormat),
    ) {
        let first = self.paragraph_index(selection.start);
        let end = self.paragraph_index(if selection.is_empty() {
            selection.start
        } else {
            selection.end - 1
        });
        let mut char_start = 0;
        for (index, text) in self.body.split('\n').enumerate() {
            let length = text.chars().count();
            if (first..=end).contains(&index) {
                let previous = self.paragraphs[index];
                let mut new = previous;
                change(&mut new);
                self.paragraphs[index] = new;
                if previous.style != new.style {
                    let before = TextFormat::for_heading(previous.style.heading_level());
                    let default = TextFormat::for_heading(new.style.heading_level());
                    for format in &mut self.formats[char_start..char_start + length] {
                        if format.size == before.size {
                            format.size = default.size;
                        }
                        if format.bold == before.bold {
                            format.bold = default.bold;
                        }
                    }
                }
            }
            char_start += length + 1;
        }
    }

    pub fn sync(&mut self, new_body: &str) {
        if new_body == self.body {
            return;
        }
        let before: Vec<_> = self.body.chars().collect();
        let after: Vec<_> = new_body.chars().collect();
        let common_start = before
            .iter()
            .zip(&after)
            .take_while(|(a, b)| a == b)
            .count();
        let common_end = before[common_start..]
            .iter()
            .rev()
            .zip(after[common_start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let left = common_start.saturating_sub(1);
        let paragraph = self.paragraph_index(common_start);
        let borrowed = if common_start > 0 && before[left] != '\n' {
            self.formats.get(left)
        } else {
            self.formats
                .get(common_start)
                .filter(|_| before.get(common_start) != Some(&'\n'))
        };
        let inherited = borrowed.copied().unwrap_or_else(|| {
            TextFormat::for_heading(self.paragraphs[paragraph].style.heading_level())
        });
        let removed = before[common_start..before.len() - common_end]
            .iter()
            .filter(|&&c| c == '\n')
            .count();
        let added = after[common_start..after.len() - common_end]
            .iter()
            .filter(|&&c| c == '\n')
            .count();
        let format = self.paragraphs[paragraph];
        let inserted = &after[common_start..after.len() - common_end];
        if paragraph > 0
            && before[left] == '\n'
            && common_start == before.len() - common_end
            && inserted.last() == Some(&'\n')
            && self.paragraphs[paragraph - 1].list != ParagraphList::None
        {
            // The unchanged newline can belong to either side of the edit.
            // Continue the list above while retaining the following paragraph.
            let previous = self.paragraphs[paragraph - 1];
            self.paragraphs
                .splice(paragraph..paragraph, std::iter::repeat_n(previous, added));
        } else {
            self.paragraphs.splice(
                paragraph + 1..paragraph + 1 + removed,
                std::iter::repeat_n(format, added),
            );
        }
        self.formats.splice(
            common_start..before.len() - common_end,
            std::iter::repeat_n(inherited, after.len() - common_start - common_end),
        );
        self.body = new_body.to_owned();
    }

    pub fn replace_matches(&mut self, query: &str, replacement: &str, all: bool) -> usize {
        if query.is_empty() || query == replacement {
            return 0;
        }
        let mut updated = Self::plain("", self.initial);
        updated.paragraphs[0] = self.paragraphs[0];
        let mut last_byte = 0;
        let mut last_char = 0;
        let mut count = 0;
        let mut old_paragraph = 0;
        let removed_chars = query.chars().count();
        for (byte, _) in self.body.match_indices(query) {
            let unchanged = &self.body[last_byte..byte];
            let start = last_char + unchanged.chars().count();
            updated.body.push_str(unchanged);
            updated
                .formats
                .extend_from_slice(&self.formats[last_char..start]);
            let unchanged_breaks = unchanged.matches('\n').count();
            updated.paragraphs.extend_from_slice(
                &self.paragraphs[old_paragraph + 1..old_paragraph + 1 + unchanged_breaks],
            );
            old_paragraph += unchanged_breaks + query.matches('\n').count();
            let format = *updated.paragraphs.last().unwrap();
            updated.paragraphs.extend(std::iter::repeat_n(
                format,
                replacement.matches('\n').count(),
            ));
            updated.push(replacement, self.format_at(start));
            last_byte = byte + query.len();
            last_char = start + removed_chars;
            count += 1;
            if !all {
                break;
            }
        }
        if count > 0 {
            updated.body.push_str(&self.body[last_byte..]);
            updated
                .formats
                .extend_from_slice(&self.formats[last_char..]);
            updated
                .paragraphs
                .extend_from_slice(&self.paragraphs[old_paragraph + 1..]);
            *self = updated;
        }
        count
    }

    pub fn runs(&self) -> Vec<(&str, TextFormat)> {
        collect_runs(&self.body, &self.formats)
    }

    pub fn paragraphs(&self) -> impl Iterator<Item = RichParagraph<'_>> {
        let mut start = 0;
        let mut number = 0;
        self.body
            .split('\n')
            .zip(&self.paragraphs)
            .map(move |(text, &format)| {
                let end = start + text.chars().count();
                let runs = collect_runs(text, &self.formats[start..end]);
                start = end + 1;
                number = if format.list == ParagraphList::Numbered {
                    number + 1
                } else {
                    0
                };
                RichParagraph {
                    format,
                    text,
                    runs,
                    number,
                }
            })
    }
}

fn collect_runs<'a>(body: &'a str, formats: &[TextFormat]) -> Vec<(&'a str, TextFormat)> {
    let mut runs = Vec::new();
    let mut start = 0;
    let Some(&first) = formats.first() else {
        return runs;
    };
    let mut current = first;
    for ((byte, _), &format) in body.char_indices().zip(formats) {
        if format != current {
            if byte > start {
                runs.push((&body[start..byte], current));
            }
            start = byte;
            current = format;
        }
    }
    if start < body.len() {
        runs.push((&body[start..], current));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_across_newlines_keeps_surviving_paragraph_formats() {
        let mut rich = RichText::plain("Первый\nВторой\nТретий", TextFormat::for_heading(0));
        rich.apply_paragraph_format(7..7, |p| p.alignment = TextAlignment::Center);
        rich.apply_paragraph_format(14..14, |p| p.alignment = TextAlignment::Right);
        rich.sync("Первый\nВторой\nНовый\nТретий");
        assert_eq!(
            rich.paragraphs()
                .map(|p| p.format.alignment)
                .collect::<Vec<_>>(),
            [
                TextAlignment::Left,
                TextAlignment::Center,
                TextAlignment::Right,
                TextAlignment::Right
            ]
        );
        assert_eq!(rich.replace_matches("Первый\nВторой", "Замена", true), 1);
        assert_eq!(rich.body, "Замена\nНовый\nТретий");
        assert_eq!(
            rich.paragraphs()
                .map(|p| p.format.alignment)
                .collect::<Vec<_>>(),
            [
                TextAlignment::Left,
                TextAlignment::Right,
                TextAlignment::Right
            ]
        );
    }
}
