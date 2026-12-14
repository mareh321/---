use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Check,
    Radio,
    Button,
    Slider,
    Field,
    List,
}

const CONTROLS: [(Control, &str, &str); 6] = [
    (
        Control::Check,
        "Флажок",
        "Включить или выключить значение входа",
    ),
    (Control::Radio, "Переключатель", "Выбрать 0 или 1"),
    (Control::Button, "Кнопка", "Увеличить значение на единицу"),
    (Control::Slider, "Ползунок", "Выбрать значение на шкале"),
    (Control::Field, "Поле", "Ввести число"),
    (Control::List, "Список", "Выбрать значение из списка"),
];

fn icon(ui: &egui::Ui, response: &egui::Response, kind: Control) {
    let c = response.rect.center();
    let pt = |x, y| c + vec2(x, y);
    let paint = ui.painter();
    let ink = ui.style().interact(response).fg_stroke.color;
    let stroke = Stroke::new(1.25_f32, ink);
    let box_at = |center, size| {
        paint.rect_stroke(
            Rect::from_center_size(center, size),
            1.,
            stroke,
            StrokeKind::Inside,
        );
    };
    let line = |a, b| {
        paint.line_segment([a, b], stroke);
    };
    match kind {
        Control::Check => {
            box_at(c, vec2(13., 13.));
            line(pt(-4., 0.), pt(-1., 3.));
            line(pt(-1., 3.), pt(4., -4.));
        }
        Control::Radio => {
            paint.circle_stroke(c, 6., stroke);
            paint.circle_filled(c, 3., ink);
        }
        Control::Button => {
            box_at(c, vec2(16., 10.));
            line(pt(-6., 6.), pt(8., 6.));
            line(pt(8., 6.), pt(8., -3.));
        }
        Control::Slider => {
            line(pt(-8., 0.), pt(-4., 0.));
            line(pt(1., 0.), pt(8., 0.));
            box_at(pt(-1.5, 0.), vec2(5., 11.));
        }
        Control::Field => {
            box_at(c, vec2(17., 14.));
            paint.text(
                pt(-1., -0.5),
                egui::Align2::CENTER_CENTER,
                "ab",
                FontId::proportional(10.),
                ink,
            );
        }
        Control::List => {
            box_at(c, vec2(17., 14.));
            line(pt(2., -6.), pt(2., 6.));
            for y in [-3., 0., 3.] {
                line(pt(-6., y), pt(0., y));
            }
            line(pt(3., -1.), pt(5., 1.));
            line(pt(5., 1.), pt(7., -1.));
        }
    }
}

impl Workbench {
    pub(super) fn additional_controls(&mut self, ui: &mut egui::Ui) {
        let enabled = self.sheet_commands_available(ui.ctx()) && self.animation.is_none();
        for (kind, name, hint) in CONTROLS {
            let response = ui.add_enabled(enabled, egui::Button::new("").min_size(vec2(24., 23.)));
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), name)
            });
            icon(ui, &response, kind);
            let response = response.on_hover_text(format!("{name}\n{hint}"));
            if response.enabled() {
                egui::Popup::menu(&response)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| {
                        ui.set_min_width(204.);
                        ui.strong(name);
                        self.control_editor(ui, kind);
                    });
            }
        }
    }

    fn control_input(&self) -> Option<usize> {
        let writable = |&i: &usize| {
            self.document.sheet.input_value(i).is_some()
                && self.document.require_region_edit(i).is_ok()
        };
        self.selected
            .filter(|i| self.document.input_indices.contains(i) && writable(i))
            .or_else(|| self.document.input_indices.iter().copied().find(writable))
    }

    fn create_control_input(&mut self) -> Calc<()> {
        let labels: std::collections::HashSet<_> = self
            .document
            .sheet
            .regions
            .iter()
            .map(|r| r.label.as_str())
            .collect();
        let name = (1..=labels.len() + 1)
            .map(|i| format!("input{i}"))
            .find(|s| !labels.contains(s.as_str()))
            .ok_or("Не удалось выбрать имя входа")?;
        let before = self.document.snapshot();
        let at = self.position_for_insert();
        let index = self
            .document
            .insert(at, editing::NewRegion::Formula(&format!("{name} := 0")))?;
        self.record_undo(before);
        self.select(index);
        self.jump = Some(index);
        self.error = None;
        self.status = format!("Добавлен вход {name}");
        Ok(())
    }

    fn set_control_value(&mut self, index: usize, value: f64) {
        if self.document.sheet.input_value(index) == Some(value) {
            return;
        }
        self.select(index);
        self.entry = value.to_string();
        self.apply(index, false);
    }

    fn control_editor(&mut self, ui: &mut egui::Ui, kind: Control) {
        if ui.button("Добавить числовой вход").clicked() {
            if let Err(message) = self.create_control_input() {
                self.error = Some(message);
            }
            return;
        }
        let Some(index) = self.control_input() else {
            ui.label("На листе нет доступных входов.");
            return;
        };
        let Some(value) = self.document.sheet.input_value(index) else {
            return;
        };
        let region = &self.document.sheet.regions[index];
        let unit = region.visual.input_unit.as_deref().unwrap_or_default();
        ui.label(format!(
            "#{}   {} = {} {unit}",
            index + 1,
            region.label,
            display_number(value)
        ));
        if self.document.input_indices.len() > 1 {
            ui.small("Чтобы сменить вход, выберите его на листе.");
        }
        ui.separator();
        let id = ui.make_persistent_id((self.recovery_id, &region.source_id, value.to_bits()));
        let next = match kind {
            Control::Check => {
                let mut checked = value != 0.;
                ui.checkbox(&mut checked, "Включено (1)")
                    .changed()
                    .then_some(if checked { 1. } else { 0. })
            }
            Control::Radio => {
                let mut n = value;
                ui.horizontal(|ui| {
                    ui.radio_value(&mut n, 0., "0");
                    ui.radio_value(&mut n, 1., "1");
                });
                Some(n)
            }
            Control::Button => ui
                .add_enabled(value + 1. > value, egui::Button::new("Увеличить на 1"))
                .clicked()
                .then_some(value + 1.),
            Control::Slider => {
                // Keep the scale fixed while dragging and commit one undo step on release.
                let mut n = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(value);
                let limit = value.abs().max(10.).min(f64::MAX / 2.);
                let response = ui.add(
                    egui::Slider::new(&mut n, -limit..=limit).clamping(egui::SliderClamping::Never),
                );
                if response.dragged() {
                    ui.data_mut(|d| d.insert_temp(id, n));
                    None
                } else {
                    ui.data_mut(|d| d.remove::<f64>(id));
                    (response.changed() || response.drag_stopped()).then_some(n)
                }
            }
            Control::Field => {
                let mut text = ui
                    .data(|d| d.get_temp::<String>(id))
                    .unwrap_or_else(|| value.to_string());
                let response = ui.add(TextEdit::singleline(&mut text).desired_width(180.));
                let parsed = number(text.trim());
                let submit = ui
                    .add_enabled(parsed.is_ok(), egui::Button::new("Применить"))
                    .clicked()
                    || (response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                if let Err(msg) = &parsed {
                    ui.colored_label(ERROR_DARK, msg.as_str());
                }
                if submit && parsed.is_ok() {
                    ui.data_mut(|d| d.remove::<String>(id));
                    parsed.ok()
                } else {
                    ui.data_mut(|d| d.insert_temp(id, text));
                    None
                }
            }
            Control::List => {
                let mut n = value;
                egui::ScrollArea::vertical()
                    .max_height(155.)
                    .show(ui, |ui| {
                        for option in 0..=10 {
                            ui.selectable_value(&mut n, option as f64, option.to_string());
                        }
                    });
                Some(n)
            }
        };
        if let Some(n) = next {
            self.set_control_value(index, n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_control_order() {
        assert_eq!(
            CONTROLS.map(|(_, name, _)| name),
            [
                "Флажок",
                "Переключатель",
                "Кнопка",
                "Ползунок",
                "Поле",
                "Список"
            ]
        );
    }

    #[test]
    fn create_select_change_and_undo_control_input() {
        let ctx = egui::Context::default();
        let mut editor = Workbench::new(&ctx, None).unwrap();
        assert_eq!(editor.control_input(), None);
        editor.create_control_input().unwrap();
        let first = editor.control_input().unwrap();
        assert_eq!(editor.document.sheet.input_value(first), Some(0.));
        editor.create_control_input().unwrap();
        let second = editor.control_input().unwrap();
        assert_ne!(first, second);
        editor.set_control_value(second, 8.);
        assert_eq!(editor.document.sheet.input_value(second), Some(8.));
        assert_eq!(editor.document.sheet.input_value(first), Some(0.));
        editor.undo();
        assert_eq!(editor.document.sheet.input_value(second), Some(0.));
    }
}
