use eframe::egui;
use std::ops::Range;

#[cfg(windows)]
mod windows_api;

struct Issue {
    range: Range<usize>,
    suggestions: Vec<String>,
}

type Check = Result<Option<Issue>, String>;

#[derive(Default)]
pub struct Panel {
    languages: Option<Result<Vec<String>, String>>,
    language: usize,
    result: Option<Check>,
    open_requested: bool,
}

impl Panel {
    pub fn request_open(&mut self) {
        self.open_requested = true;
    }

    pub fn clear_result(&mut self) {
        self.result = None;
    }

    pub fn continue_from(&mut self, body: &str, inline_math: bool, from: usize) {
        if let Some(Ok(languages)) = &self.languages {
            self.result = Some(check(body, inline_math, from, &languages[self.language]));
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        body: &str,
        inline_math: bool,
    ) -> Option<(Range<usize>, String)> {
        let header = egui::CollapsingHeader::new("Орфография")
            .open(std::mem::take(&mut self.open_requested).then_some(true));
        let response = header.show(ui, |ui| {
            let languages = match self.languages.get_or_insert_with(|| {
                let languages = languages()?;
                self.language = languages.iter().position(|tag| tag == "ru-RU").unwrap_or(0);
                Ok(languages)
            }) {
                Ok(languages) if !languages.is_empty() => languages,
                Ok(_) => {
                    ui.label("В Windows нет доступных словарей.");
                    return None;
                }
                Err(error) => {
                    ui.label(error.as_str());
                    return None;
                }
            };
            let selected = self.language;
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("spelling_language")
                    .selected_text(&languages[self.language])
                    .show_ui(ui, |ui| {
                        for (index, tag) in languages.iter().enumerate() {
                            ui.selectable_value(&mut self.language, index, tag);
                        }
                    });
                if self.language != selected {
                    self.result = None;
                }
                if ui
                    .add_enabled(!body.trim().is_empty(), egui::Button::new("Проверить"))
                    .clicked()
                {
                    self.result = Some(check(body, inline_math, 0, &languages[self.language]));
                }
            });
            let language = &languages[self.language];
            match self.result.as_ref()? {
                Ok(Some(issue)) => {
                    let range = issue.range.clone();
                    let word = &body[range.clone()];
                    let mut correction = None;
                    let mut advance = false;
                    let mut add = false;
                    ui.label(format!("Проверьте слово «{word}»"));
                    ui.horizontal_wrapped(|ui| {
                        for suggestion in &issue.suggestions {
                            let label = if suggestion.is_empty() {
                                "Удалить"
                            } else {
                                suggestion
                            };
                            if ui.button(label).clicked() {
                                correction = Some((range.clone(), suggestion.clone()));
                            }
                        }
                        advance = ui.button("Пропустить").clicked();
                        add = ui
                            .add_enabled(
                                !word.contains(char::is_whitespace),
                                egui::Button::new("Добавить в словарь Windows"),
                            )
                            .clicked();
                    });
                    if correction.is_some() {
                        self.result = None;
                    } else if add {
                        self.result = Some(
                            add_word(language, word)
                                .and_then(|()| check(body, inline_math, range.end, language)),
                        );
                    } else if advance {
                        self.result = Some(check(body, inline_math, range.end, language));
                    }
                    correction
                }
                Ok(None) => {
                    ui.label("Больше замечаний нет.");
                    None
                }
                Err(error) => {
                    ui.label(error.as_str());
                    None
                }
            }
        });
        response.body_returned.flatten()
    }
}

#[cfg(windows)]
use windows_api::{add_word, check, languages};

#[cfg(not(windows))]
fn languages() -> Result<Vec<String>, String> {
    Err("Проверка орфографии использует словари Windows.".into())
}

#[cfg(not(windows))]
fn check(_: &str, _: bool, _: usize, _: &str) -> Check {
    languages().map(|_| None)
}

#[cfg(not(windows))]
fn add_word(_: &str, _: &str) -> Result<(), String> {
    languages().map(|_| ())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::{editing, vec2, Pos2, Rect, TextFormat, Workbench, Worksheet};

    #[test]
    fn spellcheck_dialog_corrects_the_reported_word_and_preserves_xmcd_formatting() {
        let Ok(tags) = languages() else {
            return;
        };
        if !tags.iter().any(|tag| tag == "ru-RU") {
            return;
        }
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let body = "🚀 {{ опчтка }}\nПривет, опчтка.";
        let mut rich = list_rs::rich_text::RichText::plain(body, TextFormat::for_heading(0));
        rich.inline_math = true;
        let start = body[..body.rfind("опчтка").unwrap()].chars().count();
        rich.apply(start..start + 6, |format| format.bold = true);
        let (xml, id) =
            editing::insert_region(&app.document.xml, 12., 20., editing::NewRegion::Text(body))
                .unwrap();
        let xml = editing::replace_rich_text_region(&xml, &id, &rich, editing::TextStyle::Normal)
            .unwrap();
        app.document = Worksheet::load(&xml, "Текст".into(), None).unwrap();
        app.edit_text(0);
        let mut time = 0.;
        let mut frame = |events| {
            time += 0.35;
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 650.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.workspace(ctx);
                    app.insert_dialog(ctx);
                },
            )
        };
        frame(vec![]);
        for label in ["Орфография", "Проверить", "опечатка", "Применить"]
        {
            let rendered = frame(vec![]);
            let point = rendered
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label}"));
            let button = |pressed| egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(point), button(true)]);
            frame(vec![button(false)]);
        }
        let saved = app.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Копия".into(), None).unwrap();
        let rich = reopened.sheet.regions[0].visual.rich_text.as_ref().unwrap();
        assert_eq!(rich.body, "🚀 {{ опчтка }}\nПривет, опечатка.");
        assert!(rich.format_at(start).bold);
        assert!(rich.inline_math);
        app.undo();
        assert_eq!(app.document.sheet.regions[0].text.as_deref(), Some(body));
    }
}
