use super::{formula_catalog, tool_ribbon, Open, Recalculation, SheetSearchMode, Workbench};
use eframe::egui;
use list_rs::mcp_json::Json;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    Hidden,
    Top,
    Bottom,
}

impl Placement {
    fn id(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

#[derive(Clone, Copy)]
enum Panel {
    Modifiers,
    Symbols,
    Controls,
    Debug,
    Resources,
}

impl Panel {
    const ALL: [Self; 5] = [
        Self::Modifiers,
        Self::Symbols,
        Self::Controls,
        Self::Debug,
        Self::Resources,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Modifiers => "modifiers",
            Self::Symbols => "symbols",
            Self::Controls => "controls",
            Self::Debug => "debug",
            Self::Resources => "resources",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Modifiers => "Модификаторы",
            Self::Symbols => "Дополнительные символы",
            Self::Controls => "Элементы управления",
            Self::Debug => "Отладка",
            Self::Resources => "Ресурсы",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout([Placement; Panel::ALL.len()]);

impl Default for Layout {
    fn default() -> Self {
        Self([Placement::Hidden; Panel::ALL.len()])
    }
}

impl Layout {
    pub(super) fn from_json(json: &Json, mut defaults: Self) -> Self {
        for panel in Panel::ALL {
            if let Some(placement) = match json.get(panel.id()).and_then(Json::as_str) {
                Some("hidden") => Some(Placement::Hidden),
                Some("top") => Some(Placement::Top),
                Some("bottom") => Some(Placement::Bottom),
                _ => None,
            } {
                defaults.0[panel as usize] = placement;
            }
        }
        defaults
    }

    pub(super) fn to_json(self) -> Json {
        Json::obj(
            Panel::ALL
                .into_iter()
                .map(|panel| (panel.id(), Json::s(self.0[panel as usize].id())))
                .collect(),
        )
    }

    pub(super) fn menu(&mut self, ui: &mut egui::Ui) {
        for panel in Panel::ALL {
            ui.menu_button(panel.title(), |ui| {
                for (placement, label) in [
                    (Placement::Top, "Вверху"),
                    (Placement::Bottom, "Внизу"),
                    (Placement::Hidden, "Скрыть"),
                ] {
                    if ui
                        .selectable_value(&mut self.0[panel as usize], placement, label)
                        .clicked()
                    {
                        ui.close();
                    }
                }
            });
        }
        ui.separator();
        if ui.button("Сбросить дополнительные панели").clicked() {
            *self = Self::default();
            ui.close();
        }
    }
}

impl Workbench {
    pub(super) fn show_additional_panels(&mut self, ctx: &egui::Context, session_modal: bool) {
        for panel in Panel::ALL {
            if self.additional_panels.0[panel as usize] == Placement::Top {
                self.show_additional_panel(ctx, panel, Placement::Top, session_modal);
            }
        }
        // Bottom panels are allocated upward, so draw them in reverse reading order.
        for panel in Panel::ALL.into_iter().rev() {
            if self.additional_panels.0[panel as usize] == Placement::Bottom {
                self.show_additional_panel(ctx, panel, Placement::Bottom, session_modal);
            }
        }
    }

    fn show_additional_panel(
        &mut self,
        ctx: &egui::Context,
        panel: Panel,
        placement: Placement,
        session_modal: bool,
    ) {
        let id = egui::Id::new(("additional_panel", panel.id()));
        let bar = match placement {
            Placement::Top => egui::TopBottomPanel::top(id),
            Placement::Bottom => egui::TopBottomPanel::bottom(id),
            Placement::Hidden => return,
        };
        bar.frame(
            egui::Frame::new()
                .fill(tool_ribbon::PANEL_DARK)
                .inner_margin(egui::Margin::symmetric(10, 4)),
        )
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(panel.title());
                ui.separator();
                ui.add_enabled_ui(!session_modal, |ui| match panel {
                    Panel::Modifiers => self
                        .additional_math_tools(ui, &["op.power", "op.literal_sub", "op.index_sub"]),
                    Panel::Symbols => self.additional_math_tools(
                        ui,
                        &[
                            "op.pi",
                            "op.imag",
                            "op.deg",
                            "logic.neq",
                            "logic.le",
                            "logic.ge",
                        ],
                    ),
                    Panel::Controls => self.additional_controls(ui),
                    Panel::Debug => self.additional_debug(ui),
                    Panel::Resources => self.additional_resources(ui),
                });
            });
        });
    }

    fn additional_math_tools(&mut self, ui: &mut egui::Ui, ids: &[&str]) {
        let formula_active = self
            .insertion
            .as_ref()
            .is_some_and(|insert| matches!(insert.draft, super::DraftRegion::Formula { .. }));
        let available = self.sheet_commands_available(ui.ctx())
            || (formula_active && self.load.is_none() && !self.has_modal());
        for item in ids
            .iter()
            .filter_map(|id| tool_ribbon::TOOLS.iter().find(|item| item.id == *id))
        {
            if ui
                .add_enabled(available, egui::Button::new(item.name))
                .on_hover_text(item.tooltip)
                .clicked()
            {
                self.apply_tool_action(item.action);
            }
        }
    }

    fn additional_controls(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.show_inputs, "Панель входов");
        let input = self
            .selected
            .filter(|&index| self.document.sheet.editable(index))
            .or_else(|| self.document.input_indices.first().copied());
        let animate = ui.add_enabled(
            self.sheet_commands_available(ui.ctx())
                && self.document.automatic_recalculation
                && input.is_some(),
            egui::Button::new("Анимация параметра…"),
        );
        if let Some(index) = input.filter(|_| animate.clicked()) {
            self.open_animation(index);
        }
    }

    fn additional_debug(&mut self, ui: &mut egui::Ui) {
        let available = self.sheet_commands_available(ui.ctx());
        ui.add_enabled_ui(available, |ui| {
            ui.checkbox(&mut self.trace_calculations, "Записывать ход пересчёта");
            if ui.button("Пересчитать лист").clicked() {
                self.recalculate(Recalculation::Full);
            }
            if ui
                .add_enabled(
                    self.current_calculation_trace().is_some(),
                    egui::Button::new("Журнал пересчёта…"),
                )
                .clicked()
            {
                self.open_sheet_search(SheetSearchMode::CalculationTrace);
            }
            if ui
                .add_enabled(
                    self.document.errors > 0,
                    egui::Button::new("Ошибки формул…"),
                )
                .clicked()
            {
                self.open_sheet_search(SheetSearchMode::CalculationErrors);
            }
        });
    }

    fn additional_resources(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(
                self.catalog_available(),
                egui::Button::new("Справка по формуле"),
            )
            .clicked()
        {
            self.formula_catalog = Some(formula_catalog::Catalog::help(&self.catalog_help_token()));
        }
        if ui
            .add_enabled(
                self.sheet_commands_available(ui.ctx()),
                egui::Button::new("Открыть пример с графиком"),
            )
            .clicked()
        {
            self.request_open(Open::Demo);
        }
        ui.hyperlink_to(
            "Руководство проекта",
            "https://github.com/mareh321/---#readme",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use list_rs::mcp_json::parse_json;

    #[test]
    fn additional_panels_load_legacy_and_partial_preferences() {
        let defaults = Layout::default();
        for value in [r#"{}"#, r#"{"debug":"unknown","future":"bottom"}"#] {
            let restored = Layout::from_json(&parse_json(value).unwrap(), defaults);
            assert!(restored == defaults);
        }

        let restored = Layout::from_json(
            &parse_json(r#"{"symbols":"top","debug":"bottom"}"#).unwrap(),
            defaults,
        );
        assert_eq!(restored.0[Panel::Symbols as usize].id(), "top");
        assert_eq!(restored.0[Panel::Debug as usize].id(), "bottom");
        assert_eq!(restored.0[Panel::Resources as usize].id(), "hidden");
        assert!(Layout::from_json(&restored.to_json(), defaults) == restored);
    }

    #[test]
    fn additional_panels_render_in_reading_order_on_their_selected_edge() {
        let ctx = egui::Context::default();
        let mut editor = Workbench::new(&ctx, None).unwrap();
        let frame = |editor: &mut Workbench| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(780., 560.),
                    )),
                    ..Default::default()
                },
                |ctx| editor.update(ctx, &[], false, |_| {}),
            )
        };
        let row = |output: &egui::FullOutput, caption: &str| {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center().y)
                    }
                    _ => None,
                })
        };

        assert!(row(&frame(&mut editor), "Отладка").is_none());
        editor.additional_panels = Layout([
            Placement::Top,
            Placement::Top,
            Placement::Bottom,
            Placement::Bottom,
            Placement::Bottom,
        ]);
        let output = frame(&mut editor);
        let y = |caption| row(&output, caption).unwrap();
        assert!(y("Модификаторы") < y("Дополнительные символы"));
        assert!(y("Дополнительные символы") < 280.);
        assert!(y("Отладка") > 280.);
        assert!(y("Элементы управления") < y("Отладка"));
        assert!(y("Отладка") < y("Ресурсы"));
        assert!(y("Ресурсы") < y("Лист открыт"));
        assert!(row(&output, "Анимация параметра…").is_some());
        assert!(row(&output, "Ошибки формул…").is_some());
        assert!(row(&output, "Открыть пример с графиком").is_some());

        editor.additional_panels = Layout::default();
        assert!(row(&frame(&mut editor), "Ресурсы").is_none());
    }

    #[test]
    fn additional_panels_start_formula_and_use_existing_calculation_trace() {
        let ctx = egui::Context::default();
        let mut editor = Workbench::new(&ctx, None).unwrap();
        editor
            .document
            .insert(
                egui::Pos2::new(25., 35.),
                list_rs::editing::NewRegion::Formula("2 + 3 ="),
            )
            .unwrap();
        editor.additional_panels.0[Panel::Symbols as usize] = Placement::Top;
        editor.additional_panels.0[Panel::Debug as usize] = Placement::Bottom;
        let frame = |editor: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(780., 560.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| editor.update(ctx, &[], false, |_| {}),
            )
        };
        let click = |editor: &mut Workbench, caption| {
            let frame_output = frame(editor, Vec::new());
            let pos = frame_output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                frame(
                    editor,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        click(&mut editor, "Записывать ход пересчёта");
        assert!(editor.trace_calculations);
        click(&mut editor, "Пересчитать лист");
        assert!(editor.current_calculation_trace().is_some());
        assert_eq!(editor.document.sheet.display(0).unwrap(), "5");

        click(&mut editor, "Константа π");
        let draft = &editor.insertion.as_ref().unwrap().draft;
        assert!(
            matches!(draft, super::super::DraftRegion::Formula { math, .. } if math.to_source() == "π")
        );
    }
}
