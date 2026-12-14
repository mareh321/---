use super::{formula_catalog, tool_ribbon, Open, SheetSearchMode, Workbench};
use eframe::egui;
use list_rs::mcp_json::Json;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    Hidden,
    Floating,
    HiddenTop,
    HiddenBottom,
    HiddenFloating,
    Top,
    Bottom,
}

impl Placement {
    fn id(self) -> &'static str {
        match self {
            Self::Hidden => "hidden",
            Self::Floating => "floating",
            Self::HiddenTop => "hidden_top",
            Self::HiddenBottom => "hidden_bottom",
            Self::HiddenFloating => "hidden_floating",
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
    const DOCK_ORDER: [Self; 5] = [
        Self::Resources,
        Self::Controls,
        Self::Debug,
        Self::Modifiers,
        Self::Symbols,
    ];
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
            Self::Modifiers => "Модификатор",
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
        let mut layout = Self([Placement::Hidden; Panel::ALL.len()]);
        layout.0[Panel::Resources as usize] = Placement::Top;
        layout
    }
}

impl Layout {
    pub(super) fn from_json(json: &Json, mut defaults: Self) -> Self {
        for panel in Panel::ALL {
            if let Some(placement) = match json.get(panel.id()).and_then(Json::as_str) {
                Some("hidden") => Some(Placement::Hidden),
                Some("floating") => Some(Placement::Floating),
                Some("hidden_top") => Some(Placement::HiddenTop),
                Some("hidden_bottom") => Some(Placement::HiddenBottom),
                Some("hidden_floating") => Some(Placement::HiddenFloating),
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
                    (Placement::Floating, "Плавающая"),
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
    }
}

impl Panel {
    fn preferred(self) -> Placement {
        match self {
            Self::Modifiers | Self::Symbols => Placement::Floating,
            _ => Placement::Top,
        }
    }
}

impl Workbench {
    pub(super) fn panels_menu(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.show_toolbar, "Стандартная");
        ui.checkbox(&mut self.show_format_bar, "Форматирование");
        ui.checkbox(&mut self.show_palette, "Математика");
        for panel in [Panel::Controls, Panel::Resources, Panel::Debug] {
            self.panel_toggle(ui, panel);
        }
        ui.separator();
        for group in tool_ribbon::GROUPS {
            let active = self.show_palette && self.ribbon_expanded && self.palette_tab == group.tab;
            let mut checked = active;
            if ui
                .checkbox(&mut checked, group.tab_label)
                .on_hover_text(group.tooltip)
                .clicked()
            {
                self.show_palette = true;
                self.palette_tab = group.tab;
                self.ribbon_expanded = !active;
                ui.close();
            }
        }
        for panel in [Panel::Modifiers, Panel::Symbols] {
            self.panel_toggle(ui, panel);
        }
        ui.separator();
        ui.menu_button("Расположение панелей", |ui| {
            self.additional_panels.menu(ui)
        });
        if ui
            .button("Сбросить панели")
            .on_hover_text("Вернуть четыре верхние панели и исходное положение плавающих окон")
            .clicked()
        {
            self.reset_panels(ui.ctx());
            ui.close();
        }
    }

    fn panel_toggle(&mut self, ui: &mut egui::Ui, panel: Panel) {
        let place = &mut self.additional_panels.0[panel as usize];
        let mut visible = matches!(
            *place,
            Placement::Top | Placement::Bottom | Placement::Floating
        );
        if ui.checkbox(&mut visible, panel.title()).clicked() {
            *place = match *place {
                Placement::Hidden => panel.preferred(),
                Placement::HiddenTop => Placement::Top,
                Placement::Top => Placement::HiddenTop,
                Placement::HiddenBottom => Placement::Bottom,
                Placement::Bottom => Placement::HiddenBottom,
                Placement::HiddenFloating => Placement::Floating,
                Placement::Floating => Placement::HiddenFloating,
            };
            ui.close();
        }
    }

    fn reset_panels(&mut self, ctx: &egui::Context) {
        ctx.data_mut(|d| d.remove::<usize>(egui::Id::new("resource_destination")));
        self.show_toolbar = true;
        self.show_format_bar = true;
        self.show_palette = true;
        self.ribbon_expanded = false;
        self.palette_tab = super::math_view::PaletteTab::Operators;
        self.additional_panels = Layout::default();
        ctx.data_mut(|d| *d.get_temp_mut_or_default::<u32>(egui::Id::new("panel_reset")) += 1);
    }

    fn panel_contents(&mut self, ui: &mut egui::Ui, panel: Panel, floating: bool) {
        match panel {
            Panel::Modifiers | Panel::Symbols => {
                self.additional_math_tools(ui, matches!(panel, Panel::Modifiers), floating)
            }
            Panel::Controls => self.additional_controls(ui),
            Panel::Debug => self.additional_debug(ui),
            Panel::Resources => self.additional_resources(ui),
        }
    }

    pub(super) fn show_additional_panels(&mut self, ctx: &egui::Context, session_modal: bool) {
        let epoch = ctx.data(|d| {
            d.get_temp::<u32>(egui::Id::new("panel_reset"))
                .unwrap_or_default()
        });
        for panel in Panel::ALL {
            if self.additional_panels.0[panel as usize] != Placement::Floating {
                continue;
            }
            let mut open = true;
            let position = egui::pos2(
                32. + (panel as usize % 2) as f32 * 285.,
                200. + (panel as usize / 2) as f32 * 140.,
            );
            egui::Window::new(panel.title())
                .id(egui::Id::new(("float_tools", panel.id(), epoch)))
                .open(&mut open)
                .default_pos(position)
                .auto_sized()
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.add_enabled_ui(!session_modal, |ui| {
                        if matches!(panel, Panel::Symbols | Panel::Modifiers) {
                            self.panel_contents(ui, panel, true);
                        } else {
                            ui.horizontal(|ui| self.panel_contents(ui, panel, true));
                        }
                    });
                });
            if !open {
                self.additional_panels.0[panel as usize] = Placement::HiddenFloating;
            }
        }
        for panel in Panel::DOCK_ORDER {
            if self.additional_panels.0[panel as usize] == Placement::Top {
                self.show_additional_panel(ctx, panel, Placement::Top, session_modal);
            }
        }
        // Bottom panels are allocated upward, so draw them in reverse reading order.
        for panel in Panel::DOCK_ORDER.into_iter().rev() {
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
            _ => return,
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
                ui.add_enabled_ui(!session_modal, |ui| self.panel_contents(ui, panel, false));
            });
        });
    }

    fn additional_debug(&mut self, ui: &mut egui::Ui) {
        let enabled = self.sheet_commands_available(ui.ctx());
        // Until EDIT-08 supplies a paused execution context, neither action
        // can safely control the synchronous evaluator.
        for (glyph, name) in [("▶", "Возобновить"), ("■", "Прервать")] {
            ui.add_enabled(false, egui::Button::new(glyph))
                .on_disabled_hover_text(format!("{name} — нет приостановленного вычисления"));
        }
        ui.separator();
        if ui
            .add_enabled(
                enabled,
                egui::Button::new("Ⅱ✓").selected(self.trace_calculations),
            )
            .on_hover_text("Переключение режима отладки — записывать ход пересчёта (Ctrl+F9)")
            .clicked()
        {
            self.trace_calculations = !self.trace_calculations;
        }
        ui.separator();
        if ui
            .add_enabled(enabled, egui::Button::new("▤"))
            .on_hover_text("Окно трассировки")
            .clicked()
        {
            self.open_sheet_search(SheetSearchMode::CalculationTrace);
        }
    }

    fn additional_resources(&mut self, ui: &mut egui::Ui) {
        let id = egui::Id::new("resource_destination");
        let labels = [
            "Мой веб-узел",
            "Справка по формуле",
            "Открыть пример с графиком",
        ];
        let mut dest = ui
            .ctx()
            .data(|d| d.get_temp::<usize>(id).unwrap_or_default());
        egui::ComboBox::from_id_salt(id)
            .width(190.)
            .show_index(ui, &mut dest, labels.len(), |i| labels[i]);
        ui.ctx().data_mut(|d| d.insert_temp(id, dest));
        ui.separator();
        let enabled = match dest {
            1 => self.catalog_available(),
            2 => self.sheet_commands_available(ui.ctx()),
            _ => true,
        };
        let url = "https://github.com/mareh321/---#readme";
        if ui
            .add_enabled(enabled, egui::Button::new("↪ Go"))
            .on_hover_text(if dest == 0 {
                "Перейти — руководство проекта на GitHub"
            } else {
                labels[dest]
            })
            .clicked()
        {
            match dest {
                1 => {
                    self.formula_catalog =
                        Some(formula_catalog::Catalog::help(&self.catalog_help_token()))
                }
                2 => self.request_open(Open::Demo),
                _ => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use list_rs::mcp_json::parse_json;

    #[test]
    fn native_menu_toggles_remember_placement_and_reset() {
        let ctx = egui::Context::default();
        let mut editor = Workbench::new(&ctx, None).unwrap();
        let frame = |editor: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 800.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| editor.panels_menu(ui));
                },
            )
        };
        let click = |editor: &mut Workbench, caption: &str| {
            let output = frame(editor, vec![]);
            let pos = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == caption => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{caption}"));
            for pressed in [true, false] {
                frame(
                    editor,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        };
        for p in Panel::ALL {
            editor.additional_panels.0[p as usize] = Placement::Bottom;
            click(&mut editor, p.title());
            assert_eq!(editor.additional_panels.0[p as usize].id(), "hidden_bottom");
            editor.additional_panels =
                Layout::from_json(&editor.additional_panels.to_json(), Layout::default());
            click(&mut editor, p.title());
            assert_eq!(editor.additional_panels.0[p as usize].id(), "bottom");
        }
        editor.show_toolbar = false;
        editor.show_format_bar = false;
        editor.ribbon_expanded = true;
        click(&mut editor, "Сбросить панели");
        assert!(editor.additional_panels == Layout::default());
        assert!(
            editor.show_toolbar
                && editor.show_format_bar
                && editor.show_palette
                && !editor.ribbon_expanded
        );
        for p in Panel::ALL {
            click(&mut editor, p.title());
            assert_eq!(
                editor.additional_panels.0[p as usize].id(),
                if matches!(p, Panel::Resources) {
                    "hidden_top"
                } else {
                    p.preferred().id()
                }
            );
        }
    }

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
        assert_eq!(restored.0[Panel::Resources as usize].id(), "top");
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
                        // Compare row layout, independent of the ink bounds of individual glyphs.
                        Some(text.pos.y + text.galley.size().y * 0.5)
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
        assert!(y("Модификатор") < y("Дополнительные символы"));
        assert!(y("Дополнительные символы") < 280.);
        assert!(y("Отладка") > 280.);
        assert!(y("Элементы управления") < y("Отладка"));
        assert!(y("Ресурсы") < y("Элементы управления"));
        assert!(y("Отладка") < y("Лист открыт"));
        assert!(row(&output, "↪ Go").is_some());
        assert!(row(&output, "Ⅱ✓").is_some());
        editor.additional_panels = Layout::default();
        assert!(row(&frame(&mut editor), "Ресурсы").is_some());
        editor.additional_panels.0[Panel::Modifiers as usize] = Placement::Floating;
        editor.additional_panels.0[Panel::Symbols as usize] = Placement::Floating;
        frame(&mut editor);
        let windows = frame(&mut editor);
        for caption in [
            "Модификатор",
            "Дополнительные символы",
            "integer",
            "fully",
            "°F",
            "∥",
        ] {
            assert!(row(&windows, caption).is_some(), "{caption}");
        }
        let y = |caption| row(&windows, caption).unwrap();
        assert!((y("integer") - y("RealRange")).abs() <= 1.);
        assert!(y("integer") < y("complex"));
        assert!((y("°F") - y("°C⁻¹")).abs() <= 1.);
        assert!(y("°F") < y("±"));
        editor.reset_panels(&ctx);
        let reset = frame(&mut editor);
        assert!(row(&reset, "integer").is_none() && row(&reset, "°F").is_none());
        assert!(row(&reset, "Мой веб-узел").is_some());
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

        click(&mut editor, "Ⅱ✓");
        assert!(editor.trace_calculations);
        editor.recalculate(super::super::Recalculation::Full);
        assert!(editor.current_calculation_trace().is_some());
        assert_eq!(editor.document.sheet.display(0).unwrap(), "5");

        click(&mut editor, "▤");
        assert!(editor.region_search.is_some());
    }
}
