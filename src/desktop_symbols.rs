use super::{math_view::PaletteAction, new_text_draft, spellcheck, DraftRegion, Workbench};
use eframe::egui;
use egui::text::{CCursor, CCursorRange};

#[derive(Clone, Copy)]
struct Key {
    label: &'static str,
    hint: &'static str,
    call: Option<&'static str>,
}

const fn literal(label: &'static str, hint: &'static str) -> Key {
    Key {
        label,
        hint,
        call: None,
    }
}
const fn temperature(label: &'static str, hint: &'static str, call: &'static str) -> Key {
    Key {
        label,
        hint,
        call: Some(call),
    }
}

const MODIFIERS: [Key; 5] = [
    literal("integer", "Символьный модификатор целого числа"),
    literal("real", "Символьный модификатор действительного числа"),
    literal(
        "RealRange",
        "Символьный модификатор интервала действительных чисел",
    ),
    literal("complex", "Символьный модификатор комплексного числа"),
    literal("fully", "Символьный модификатор полного решения"),
];
const SYMBOLS: [Key; 8] = [
    temperature("°F", "Градусы по шкале Фаренгейта", "°F"),
    temperature("°C", "Градусы по шкале Цельсия", "°C"),
    temperature("°F⁻¹", "Обратные градусы по шкале Фаренгейта", "toF"),
    temperature("°C⁻¹", "Обратные градусы по шкале Цельсия", "toC"),
    literal("±", "Знак плюс-минус"),
    literal("≈", "Приблизительно равно"),
    literal("●", "Композиция"),
    literal("∥", "Параллельный"),
];

fn buttons(ui: &mut egui::Ui, modifiers: bool, floating: bool, text: bool) -> Option<Key> {
    let keys: &[Key] = if modifiers { &MODIFIERS } else { &SYMBOLS };
    let cols = if !floating {
        keys.len()
    } else if modifiers {
        3
    } else {
        4
    };
    let mut clicked = None;
    egui::Grid::new(("extra_math_keys", modifiers, text))
        .num_columns(cols)
        .spacing(egui::vec2(2., 2.))
        .min_col_width(0.)
        .show(ui, |ui| {
            for (i, key) in keys.iter().enumerate() {
                let hint = if text {
                    format!("{}\nВставить в текст", key.hint)
                } else if let Some(call) = key.call {
                    format!("{}\n{}(x)", key.hint, call)
                } else {
                    format!(
                        "{}\nТекстовая вставка. В формулах вычисление не поддерживается.",
                        key.hint
                    )
                };
                if ui
                    .add_sized(
                        [if modifiers { 70. } else { 36. }, 23.],
                        egui::Button::new(key.label),
                    )
                    .on_hover_text(hint)
                    .clicked()
                {
                    clicked = Some(*key);
                }
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
    clicked
}

impl Workbench {
    pub(super) fn additional_math_tools(
        &mut self,
        ui: &mut egui::Ui,
        modifiers: bool,
        floating: bool,
    ) {
        let formula = self
            .insertion
            .as_ref()
            .is_some_and(|ins| matches!(ins.draft, DraftRegion::Formula { .. }));
        let available = self.sheet_commands_available(ui.ctx())
            || (formula && self.load.is_none() && !self.has_modal());
        let Some(key) = ui
            .add_enabled_ui(available, |ui| buttons(ui, modifiers, floating, false))
            .inner
        else {
            return;
        };
        self.insert_panel_symbol(key);
    }

    fn insert_panel_symbol(&mut self, key: Key) {
        if let Some(name) = key.call {
            // Keep structured fractions, powers and nested slots intact.
            if let Some(insert) = self.insertion.as_mut() {
                if let DraftRegion::Formula {
                    math,
                    text,
                    text_mode: false,
                } = &mut insert.draft
                {
                    if let Some((path, range)) = math.selection() {
                        let path = path.to_vec();
                        math.edit(|editor| {
                            editor.set_cursor(path.clone(), range.end);
                            editor.insert_raw(")");
                            editor.set_cursor(path.clone(), range.start);
                            editor.insert_raw(name);
                            editor.insert_raw("(");
                            editor.set_cursor(path, range.end + name.chars().count() + 2);
                        });
                        *text = math.to_source();
                        insert.focus = true;
                        insert.error = None;
                        return;
                    }
                }
            }
            self.apply_palette_action(PaletteAction::Call(name));
        } else if self.insertion.is_none() && self.editor.is_none() {
            // Never interpret a literal sign as multiplication or a Boolean operator.
            let mut draft = new_text_draft();
            if let DraftRegion::Text { body, rich, .. } = &mut draft {
                body.push_str(key.label);
                if let Some(rich) = rich {
                    rich.sync(body);
                }
            }
            self.start_insert(draft);
        } else {
            self.apply_palette_action(PaletteAction::Raw(key.label));
        }
    }
}

fn replace_selection(body: &mut String, selection: &mut Option<CCursorRange>, value: &str) -> bool {
    let size = body.chars().count();
    let range = selection
        .map(|r| r.as_sorted_char_range())
        .unwrap_or(size..size);
    let start = range.start.min(size);
    let end = range.end.min(size);
    let count = value.chars().count();
    if size - (end - start) + count > 24000 {
        return false;
    }
    let byte = |i| body.char_indices().nth(i).map_or(body.len(), |(p, _)| p);
    body.replace_range(byte(start)..byte(end), value);
    *selection = Some(CCursorRange::one(CCursor::new(start + count)));
    true
}

// The text editor is modal, so expose the same keys within its input layer.
pub(super) fn text_symbols(
    ui: &mut egui::Ui,
    body: &mut String,
    selection: &mut Option<CCursorRange>,
    focus: &mut bool,
    spellcheck: &mut spellcheck::Panel,
) {
    ui.collapsing(
        "Модификатор и дополнительные символы",
        |ui| {
            for modifiers in [true, false] {
                if let Some(key) = buttons(ui, modifiers, false, true) {
                    if replace_selection(body, selection, key.label) {
                        spellcheck.clear_result();
                        *focus = true;
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(egui::Id::new("panel_symbol_cursor"), selection.unwrap())
                        });
                    }
                }
            }
        },
    );
}

pub(super) fn restore_text_cursor(field: &mut egui::text_edit::TextEditOutput) {
    let ctx = &field.response.ctx;
    if let Some(range) =
        ctx.data_mut(|d| d.remove_temp::<CCursorRange>(egui::Id::new("panel_symbol_cursor")))
    {
        field.cursor_range = Some(range);
        field.state.cursor.set_char_range(Some(range));
        field.state.clone().store(ctx, field.response.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_panel_order_and_text_cursor() {
        assert_eq!(
            MODIFIERS.map(|k| k.label),
            ["integer", "real", "RealRange", "complex", "fully"]
        );
        assert_eq!(
            SYMBOLS.map(|k| k.call),
            [
                Some("°F"),
                Some("°C"),
                Some("toF"),
                Some("toC"),
                None,
                None,
                None,
                None
            ]
        );
        let mut body = "м🟢с".to_string();
        let mut selection = Some(CCursorRange::two(CCursor::new(2), CCursor::new(1)));
        assert!(replace_selection(&mut body, &mut selection, "±"));
        assert!(replace_selection(&mut body, &mut selection, "°C"));
        assert_eq!(body, "м±°Cс");
        assert_eq!(selection.unwrap().primary.index, 4);
    }

    #[test]
    fn temperature_call_and_literal_drafts() {
        let mut app = Workbench::new(&egui::Context::default(), None).unwrap();
        app.insert_panel_symbol(SYMBOLS[1]);
        let DraftRegion::Formula { math, .. } = &mut app.insertion.as_mut().unwrap().draft else {
            panic!()
        };
        math.insert_text("25");
        assert_eq!(math.to_source(), "°C(25)");
        math.select_slot(Vec::new());
        app.insert_panel_symbol(SYMBOLS[2]);
        let DraftRegion::Formula { math, .. } = &mut app.insertion.as_mut().unwrap().draft else {
            panic!()
        };
        assert_eq!(math.to_source(), "toF(°C(25))");
        app.insertion = None;
        app.insert_panel_symbol(MODIFIERS[0]);
        let DraftRegion::Text { body, .. } = &app.insertion.as_ref().unwrap().draft else {
            panic!()
        };
        assert_eq!(body, "integer");
    }
}
