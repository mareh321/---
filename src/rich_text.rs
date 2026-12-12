use crate::editing::{
    paragraph_text_format, text_heading, TextAlignment, TextFont, TextFormat, TextScript,
    TextStyle, LIST_NS,
};
use crate::parse::{elements, named, Xml};
use std::ops::Range;
use std::sync::Arc;

#[cfg(feature = "desktop")]
mod rtf;

#[cfg(feature = "desktop")]
pub use rtf::import_file as import_rtf_file;

const WS: &str = "http://schemas.mathsoft.com/worksheet30";

pub fn inline_expression_ranges(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut line_start = 0;
    text.split_inclusive('\n').flat_map(move |line| {
        let base = line_start;
        line_start += line.len();
        let mut offset = 0;
        std::iter::from_fn(move || loop {
            let start = offset + line[offset..].find("{{")?;
            let inner = start + 2;
            let end = inner + line[inner..].find("}}")?;
            if let Some(nested) = line[inner..end].find("{{") {
                offset = inner + nested;
                continue;
            }
            offset = end + 2;
            return Some(base + start..base + offset);
        })
    })
}

#[derive(Clone, Debug)]
pub struct RichText {
    pub body: String,
    pub inline_math: bool,
    paragraphs: Vec<ParagraphFormat>,
    formats: Vec<RunFormat>,
    initial: RunFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebLink(Arc<str>);

impl WebLink {
    pub fn parse(address: &str) -> Option<Self> {
        let address = address.trim();
        let (scheme, _) = address.split_once("://")?;
        if !["http", "https"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
            || address.len() > 2048
            || address
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        {
            return None;
        }
        let url = url::Url::parse(address).ok()?;
        if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        Some(Self(Arc::from(url.as_str())))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RunFormat {
    text: TextFormat,
    link: Option<WebLink>,
}

pub struct TextRun<'a> {
    pub text: &'a str,
    pub format: TextFormat,
    pub link: Option<&'a WebLink>,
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
            Self::Bulleted => Some("disc"),
            Self::Numbered => Some("decimal"),
        }
    }
}

pub struct RichParagraph<'a> {
    pub format: ParagraphFormat,
    pub text: &'a str,
    pub runs: Vec<TextRun<'a>>,
    pub number: usize,
}

impl RichText {
    pub fn plain(body: &str, format: TextFormat) -> Self {
        Self::with_style(body, TextStyle::Normal, format)
    }

    pub fn with_style(body: &str, style: TextStyle, format: TextFormat) -> Self {
        let initial = RunFormat {
            text: format,
            link: None,
        };
        Self {
            body: body.to_owned(),
            inline_math: false,
            paragraphs: vec![
                ParagraphFormat {
                    style,
                    alignment: format.alignment,
                    list: ParagraphList::None,
                };
                body.matches('\n').count() + 1
            ],
            formats: vec![initial.clone(); body.chars().count()],
            initial,
        }
    }

    pub(crate) fn from_xml(text: Xml<'_, '_>) -> Option<Self> {
        let first = elements(text).next()?;
        let initial = paragraph_text_format(first)?;
        let mut rich = Self::plain("", initial);
        rich.inline_math = text.attribute((LIST_NS, "inline-math")) == Some("true");
        rich.paragraphs.clear();
        for (index, paragraph) in elements(text).enumerate() {
            if !named(paragraph, WS, "p") {
                return None;
            }
            let format = paragraph_text_format(paragraph)?;
            let run = RunFormat {
                text: format,
                link: None,
            };
            if index > 0 {
                rich.push("\n", &run);
            }
            let style = TextStyle::from_heading_level(text_heading(
                paragraph.attribute("style").unwrap_or("Normal"),
            ));
            let paragraph_format = ParagraphFormat {
                style,
                alignment: format.alignment,
                list: crate::editing::paragraph_list(paragraph)?,
            };
            rich.paragraphs.push(paragraph_format);
            let start = rich.body.len();
            rich.read_children(paragraph, &run, 0)?;
            rich.paragraphs.extend(std::iter::repeat_n(
                paragraph_format,
                rich.body[start..].matches('\n').count(),
            ));
        }
        Some(rich)
    }

    fn push(&mut self, text: &str, format: &RunFormat) {
        self.body.push_str(text);
        self.formats
            .extend(std::iter::repeat_n(format.clone(), text.chars().count()));
    }

    fn read_children(
        &mut self,
        parent: Xml<'_, '_>,
        format: &RunFormat,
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
            let mut next = format.clone();
            match node.tag_name().name() {
                "region" => {
                    let math = elements(node).find(|&n| named(n, WS, "math"))?;
                    let eval = elements(math).next()?;
                    if math.attribute("disable-calc") == Some("true")
                        || !named(eval, "http://schemas.mathsoft.com/math30", "eval")
                        || crate::parse::display_unit(eval).is_some()
                    {
                        return None;
                    }
                    let operand = crate::parse::eval_operand(eval);
                    let formula =
                        crate::editing::FormulaSource::from_statement(operand, false)?.source?;
                    if formula.contains(['{', '}', '\n']) {
                        return None;
                    }
                    self.inline_math = true;
                    self.push(&format!("{{{{ {formula} }}}}"), format);
                    continue;
                }
                "b" => next.text.bold = true,
                "i" => next.text.italic = true,
                "u" => next.text.underline = true,
                "f" => {
                    if let Some(address) = node.attribute((LIST_NS, "href")) {
                        next.link = WebLink::parse(address);
                    }
                    next.text.script = match node.attribute((LIST_NS, "script")) {
                        None => next.text.script,
                        Some("super") => TextScript::Superscript,
                        Some("sub") => TextScript::Subscript,
                        _ => return None,
                    };
                    if !matches!(node.attribute("charset"), None | Some("0")) {
                        return None;
                    }
                    if let Some(family) = node.attribute("family") {
                        next.text.font = TextFont::from_name(family)?;
                    }
                    if let Some(size) = node.attribute("size") {
                        next.text.size = size
                            .parse::<u16>()
                            .ok()
                            .filter(|size| (6..=72).contains(size))?;
                    }
                }
                _ => return None,
            }
            self.read_children(node, &next, depth + 1)?;
        }
        Some(())
    }

    pub fn format_at(&self, index: usize) -> TextFormat {
        self.formats.get(index).unwrap_or(&self.initial).text
    }

    pub fn link_at(&self, index: usize) -> Option<&WebLink> {
        self.formats.get(index)?.link.as_ref()
    }

    pub fn set_link(&mut self, range: Range<usize>, link: Option<WebLink>) {
        let end = range.end.min(self.formats.len());
        for format in &mut self.formats[range.start.min(end)..end] {
            format.link = link.clone();
        }
    }

    pub fn apply(&mut self, range: Range<usize>, action: impl Fn(&mut TextFormat)) {
        let end = range.end.min(self.formats.len());
        for format in &mut self.formats[range.start.min(end)..end] {
            action(&mut format.text);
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
                        if format.text.size == before.size {
                            format.text.size = default.size;
                        }
                        if format.text.bold == before.bold {
                            format.text.bold = default.bold;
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
        let mut inherited = borrowed.cloned().unwrap_or_else(|| RunFormat {
            text: TextFormat::for_heading(self.paragraphs[paragraph].style.heading_level()),
            link: None,
        });
        let old_end = before.len() - common_end;
        inherited.link = if common_start < old_end {
            let replaced = &self.formats[common_start..old_end];
            let first = replaced[0].link.as_ref();
            first
                .filter(|link| {
                    replaced
                        .iter()
                        .all(|format| format.link.as_ref() == Some(*link))
                })
                .cloned()
        } else if common_start > 0 && self.link_at(left) == self.link_at(common_start) {
            self.link_at(left).cloned()
        } else {
            None
        };
        let removed = before[common_start..old_end]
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
            common_start..old_end,
            inserted.iter().map(|&character| {
                let mut format = inherited.clone();
                if character == '\n' {
                    format.link = None;
                }
                format
            }),
        );
        self.body = new_body.to_owned();
    }

    #[cfg(feature = "desktop")]
    pub fn replace_word(&mut self, range: Range<usize>, replacement: &str) -> bool {
        let Some(word) = self.body.get(range.clone()) else {
            return false;
        };
        if word.is_empty() || word.contains('\n') || replacement.contains(['\r', '\n', '\0']) {
            return false;
        }
        let start = self.body[..range.start].chars().count();
        let end = start + word.chars().count();
        let replaced = &self.formats[start..end];
        let mut format = replaced[0].clone();
        if replaced.iter().any(|run| run.link != format.link) {
            format.link = None;
        }
        self.formats.splice(
            start..end,
            std::iter::repeat_n(format, replacement.chars().count()),
        );
        self.body.replace_range(range, replacement);
        true
    }

    pub fn replace_matches(&mut self, query: &str, replacement: &str, all: bool) -> usize {
        if query.is_empty() || query == replacement {
            return 0;
        }
        let mut updated = Self::plain("", self.initial.text);
        updated.inline_math = self.inline_math;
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
            updated.push(
                replacement,
                self.formats.get(start).unwrap_or(&self.initial),
            );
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

    pub fn runs(&self) -> Vec<TextRun<'_>> {
        collect_runs(&self.body, &self.formats)
    }

    pub(crate) fn with_inline_results<'a>(
        &self,
        results: impl Iterator<Item = (&'a Range<usize>, String)>,
    ) -> Self {
        let mut rendered = Self {
            body: String::with_capacity(self.body.len()),
            inline_math: self.inline_math,
            paragraphs: self.paragraphs.clone(),
            formats: Vec::with_capacity(self.formats.len()),
            initial: self.initial.clone(),
        };
        let mut last_byte = 0;
        let mut last_char = 0;
        for (bytes, value) in results {
            let unchanged = &self.body[last_byte..bytes.start];
            let start = last_char + unchanged.chars().count();
            rendered.body.push_str(unchanged);
            rendered
                .formats
                .extend_from_slice(&self.formats[last_char..start]);
            rendered.push(&value, &self.formats[start]);
            last_byte = bytes.end;
            last_char = start + self.body[bytes.clone()].chars().count();
        }
        rendered.body.push_str(&self.body[last_byte..]);
        rendered
            .formats
            .extend_from_slice(&self.formats[last_char..]);
        rendered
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

fn collect_runs<'a>(body: &'a str, formats: &'a [RunFormat]) -> Vec<TextRun<'a>> {
    let mut runs = Vec::new();
    let mut start = 0;
    let Some(first) = formats.first() else {
        return runs;
    };
    let mut current = first;
    let run = |text, format: &'a RunFormat| TextRun {
        text,
        format: format.text,
        link: format.link.as_ref(),
    };
    for ((byte, _), format) in body.char_indices().zip(formats) {
        if format != current {
            if byte > start {
                runs.push(run(&body[start..byte], current));
            }
            start = byte;
            current = format;
        }
    }
    if start < body.len() {
        runs.push(run(&body[start..], current));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_keep_their_label_and_accept_only_http_addresses() {
        for address in [
            "javascript:alert(1)",
            "file:///x",
            "//example.com",
            "https://user@example.com",
            "https://example.com/ a",
            "https://",
        ] {
            assert!(WebLink::parse(address).is_none(), "{address}");
        }
        let link = WebLink::parse("https://example.com/guide").unwrap();
        let mut text = RichText::plain("ссылка", TextFormat::for_heading(0));
        text.set_link(0..6, Some(link.clone()));
        text.sync("ссылочка");
        text.sync("ссылочка!");
        assert_eq!(text.link_at(4), Some(&link));
        assert_eq!(text.link_at(8), None);
        text.set_link(0..8, None);
        assert!(text.runs().iter().all(|run| run.link.is_none()));
    }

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
