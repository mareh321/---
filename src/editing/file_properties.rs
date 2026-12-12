//! Editable worksheet metadata. Keep source ranges outside changed fields intact.
use super::{append_child, document, escape, patch, region_open_range, WS};
use crate::parse::{elements, named, Xml};
use crate::value::Calc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileProperties {
    pub title: String,
    pub description: String,
    pub author: String,
    pub company: String,
    pub keywords: String,
}

fn child<'a, 'input>(node: Xml<'a, 'input>, tag: &str) -> Option<Xml<'a, 'input>> {
    elements(node).find(|&n| named(n, WS, tag))
}

fn field_text(node: Xml<'_, '_>) -> String {
    node.children()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect()
}

impl FileProperties {
    pub fn read(xml: &str) -> Calc<Self> {
        let doc = document(xml)?;
        let data = child(doc.root_element(), "metadata").and_then(|n| child(n, "userData"));
        let value = |tag: &str| {
            data.and_then(|n| child(n, tag))
                .map(field_text)
                .unwrap_or_default()
        };
        Ok(Self {
            title: value("title"),
            description: value("description"),
            author: value("author"),
            company: value("company"),
            keywords: value("keywords"),
        })
    }

    pub fn write(&self, xml: &str) -> Calc<String> {
        let doc = document(xml)?;
        let root = doc.root_element();
        let metadata = child(root, "metadata");
        let data = metadata.and_then(|n| child(n, "userData"));
        let mut edits = Vec::new();
        let mut extra = String::new();
        for (tag, value) in [
            ("title", &self.title),
            ("description", &self.description),
            ("author", &self.author),
            ("company", &self.company),
            ("keywords", &self.keywords),
        ] {
            let field = data.and_then(|n| child(n, tag));
            if field.map(field_text).unwrap_or_default() == *value {
                continue;
            }
            if value.chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')) {
                return Err("В свойствах файла есть недопустимый символ XML".into());
            }
            let text = escape(value).replace('\r', "&#13;");
            if let Some(node) = field {
                if node.children().any(|n| !n.is_text()) {
                    return Err(format!(
                        "Поле {tag} содержит дополнительную разметку и не может быть заменено"
                    ));
                }
                let (begin, end) = region_open_range(xml, node)?;
                let open = &xml[begin..end];
                if let Some(prefix) = open.strip_suffix("/>") {
                    let name = prefix[1..].split_whitespace().next().unwrap();
                    edits.push((node.range(), format!("{prefix}>{text}</{name}>")));
                } else {
                    let close = begin
                        + xml[node.range()]
                            .rfind("</")
                            .ok_or("Нет конца поля свойств")?;
                    edits.push((end..close, text));
                }
            } else {
                extra.push_str(&format!(r#"<{tag} xmlns="{WS}">{text}</{tag}>"#));
            }
        }
        if !extra.is_empty() {
            if let Some(user) = data {
                edits.push(append_child(xml, user, &extra));
            } else {
                let user = format!(r#"<userData xmlns="{WS}">{extra}</userData>"#);
                if let Some(meta) = metadata {
                    if let Some(identity) = child(meta, "identityInfo") {
                        let at = identity.range().start;
                        edits.push((at..at, user));
                    } else {
                        edits.push(append_child(xml, meta, &user));
                    }
                } else {
                    let at = elements(root)
                        .find(|&n| !named(n, WS, "pointReleaseData"))
                        .ok_or("Лист без разделов")?
                        .range()
                        .start;
                    edits.push((
                        at..at,
                        format!(r#"<metadata xmlns="{WS}">{user}</metadata>"#),
                    ));
                }
            }
        }
        patch(xml, edits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_properties_round_trip_in_an_untouched_worksheet() {
        let source = include_str!("../../fixtures/editor-page-clipboard.xmcd");
        let mut values = FileProperties::read(source).unwrap();
        assert_eq!(values.write(source).unwrap(), source);
        values.title = "Балка & <сталь>".into();
        values.description = "строка 1\nстрока 2".into();
        values.author = "Автор".into();
        values.company = "ООО \"Пример\"".into();
        values.keywords = "нагрузка, расчёт".into();
        let updated = values.write(source).unwrap();
        assert_eq!(FileProperties::read(&updated).unwrap(), values);
        assert!(updated.ends_with(&source[source.find("<settings>").unwrap()..]));
        assert_eq!(values.write(&updated).unwrap(), updated);
        values.description.clear();
        let cleared = values.write(&updated).unwrap();
        assert_eq!(FileProperties::read(&cleared).unwrap(), values);
    }

    #[test]
    fn file_properties_preserve_foreign_fields_and_fail_on_mixed_content() {
        let xml = format!(
            r#"<w:worksheet xmlns:w="{WS}" xmlns:q="urn:other"><w:metadata><w:generator>Mathcad</w:generator><w:userData><q:title>Оригинал</q:title><w:title q:flag=">"/><w:company>Старая</w:company><w:author><q:id/></w:author></w:userData><w:identityInfo/></w:metadata></w:worksheet>"#
        );
        let mut props = FileProperties::read(&xml).unwrap();
        props.title = "Один".into();
        props.keywords = "Пример".into();
        let result = props.write(&xml).unwrap();
        assert_eq!(FileProperties::read(&result).unwrap(), props);
        assert!(result.contains(r#"<q:title>Оригинал</q:title><w:title q:flag=">">Один</w:title>"#));
        assert!(result.contains("<w:identityInfo/>"));
        props.author = "замена".into();
        assert!(props.write(&xml).is_err());
        props.author.clear();
        props.title.push('\0');
        assert!(props.write(&xml).is_err());
    }
}
