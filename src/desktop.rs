#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod chart_view;
mod command_icons;
mod desktop_controls;
mod desktop_panels;
mod desktop_session;
mod desktop_symbols;
mod formula_catalog;
mod math_view;
mod plot3d_view;
mod spellcheck;
mod tool_ribbon;

use eframe::egui::{
    self, vec2, Align, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame, Key, Margin,
    Pos2, Rect, RichText, Sense, Stroke, StrokeKind, TextEdit,
};
use list_rs::{
    data_io, display_number, editing,
    editing::{TextAlignment, TextFont, TextFormat, TextScript},
    math_editor::{parse_source_to_slot, Cursor, MathEditor},
    number, read_xml, report,
    rich_text::{ParagraphFormat, ParagraphList, RichText as StyledText, TextRun, WebLink},
    sheet::{RegionProperties, Sheet},
    Calc,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

const INK: Color32 = Color32::from_rgb(22, 34, 52);
const MUTED: Color32 = Color32::from_rgb(76, 94, 116);
const ACCENT: Color32 = Color32::from_rgb(21, 94, 184);
const LINE: Color32 = Color32::from_rgb(206, 218, 232);
const PAPER_CHIP_BG: Color32 = Color32::from_rgb(236, 242, 250);
const PALE: Color32 = Color32::from_rgb(228, 240, 255);
const ERROR: Color32 = Color32::from_rgb(176, 36, 36);
const PAPER: Color32 = Color32::WHITE;
const INDEX_INK: Color32 = Color32::from_rgb(56, 72, 168);
const CROSSHAIR: Color32 = Color32::from_rgb(196, 43, 28);
const GRID_DOT: Color32 = Color32::from_rgb(212, 222, 236);

const NORMAL_ZOOM: f32 = 1.22;
const RESULT_PRECISIONS: [Option<usize>; 5] = [None, Some(3), Some(4), Some(6), Some(8)];

const MENU_BG: Color32 = Color32::from_rgb(13, 22, 38);
const ERROR_DARK: Color32 = Color32::from_rgb(255, 138, 128);
const WARN_DARK: Color32 = Color32::from_rgb(255, 222, 138);

fn windows_font(
    fonts: &mut FontDefinitions,
    directory: &Path,
    file: &str,
    index: u32,
) -> Option<String> {
    let name = format!("{file}#{index}");
    if let std::collections::btree_map::Entry::Vacant(entry) = fonts.font_data.entry(name.clone()) {
        let mut data = FontData::from_owned(std::fs::read(directory.join(file)).ok()?);
        data.index = index;
        entry.insert(Arc::new(data));
    }
    Some(name)
}

fn worksheet_fonts(directory: Option<&Path>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    if let Some(directory) = directory {
        for (file, family) in [
            ("segoeui.ttf", FontFamily::Proportional),
            ("consola.ttf", FontFamily::Monospace),
        ] {
            if let Some(name) = windows_font(&mut fonts, directory, file, 0) {
                fonts.families.entry(family).or_default().insert(0, name);
            }
        }
        if let Some(name) = windows_font(&mut fonts, directory, "cambria.ttc", 1) {
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                let order = fonts.families.entry(family).or_default();
                order.insert(1.min(order.len()), name.clone());
            }
        }
    }
    for font in TextFont::OPTIONS {
        // The four files are regular, bold, italic, and bold italic.
        let files = match font {
            TextFont::Arial => ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
            TextFont::Calibri => [
                "calibri.ttf",
                "calibrib.ttf",
                "calibrii.ttf",
                "calibriz.ttf",
            ],
            TextFont::Cambria => [
                "cambria.ttc",
                "cambriab.ttf",
                "cambriai.ttf",
                "cambriaz.ttf",
            ],
            TextFont::Consolas => [
                "consola.ttf",
                "consolab.ttf",
                "consolai.ttf",
                "consolaz.ttf",
            ],
            TextFont::Courier => ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"],
            TextFont::Georgia => [
                "georgia.ttf",
                "georgiab.ttf",
                "georgiai.ttf",
                "georgiaz.ttf",
            ],
            TextFont::SegoeUi => [
                "segoeui.ttf",
                "segoeuib.ttf",
                "segoeuii.ttf",
                "segoeuiz.ttf",
            ],
            TextFont::Tahoma => ["tahoma.ttf", "tahomabd.ttf", "tahoma.ttf", "tahomabd.ttf"],
            TextFont::Times => ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
            TextFont::Trebuchet => ["trebuc.ttf", "trebucbd.ttf", "trebucit.ttf", "trebucbi.ttf"],
            TextFont::Verdana => [
                "verdana.ttf",
                "verdanab.ttf",
                "verdanai.ttf",
                "verdanaz.ttf",
            ],
        };
        let faces =
            files.map(|file| directory.and_then(|dir| windows_font(&mut fonts, dir, file, 0)));
        let fallback = match font {
            TextFont::Consolas | TextFont::Courier => FontFamily::Monospace,
            _ => FontFamily::Proportional,
        };
        for (index, (bold, italic)) in [(false, false), (true, false), (false, true), (true, true)]
            .into_iter()
            .enumerate()
        {
            let mut order = Vec::new();
            for face in [faces[index].as_ref(), faces[0].as_ref()]
                .into_iter()
                .flatten()
                .chain(&fonts.families[&fallback])
            {
                if !order.contains(face) {
                    order.push(face.clone());
                }
            }
            fonts
                .families
                .insert(text_font_family(font, bold, italic), order);
        }
    }
    fonts
}

fn install_fonts(ctx: &egui::Context) {
    static FONTS: std::sync::OnceLock<FontDefinitions> = std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let directory = std::env::var_os("WINDIR").map(|path| PathBuf::from(path).join("Fonts"));
        worksheet_fonts(directory.as_deref())
    });
    ctx.set_fonts(fonts.clone());
    let mut theme = egui::Visuals::dark();
    theme.override_text_color = Some(tool_ribbon::TEXT_WHITE);
    theme.panel_fill = tool_ribbon::PANEL_DARK;
    theme.window_fill = tool_ribbon::PANEL_SURFACE;
    theme.window_stroke = Stroke::new(1.0_f32, tool_ribbon::BORDER_DARK);
    theme.extreme_bg_color = tool_ribbon::INPUT_BG;
    theme.faint_bg_color = tool_ribbon::PANEL_SURFACE;
    theme.code_bg_color = tool_ribbon::INPUT_BG;
    theme.selection.bg_fill = tool_ribbon::BLUE_ACCENT_SOFT;
    theme.selection.stroke = Stroke::new(1.0_f32, tool_ribbon::BLUE_ACCENT_BORDER);
    theme.hyperlink_color = tool_ribbon::BLUE_ACCENT_BORDER;
    theme.error_fg_color = ERROR_DARK;
    theme.warn_fg_color = WARN_DARK;
    theme.widgets.noninteractive.bg_fill = tool_ribbon::PANEL_DARK;
    theme.widgets.noninteractive.weak_bg_fill = tool_ribbon::PANEL_SURFACE;
    theme.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, tool_ribbon::BORDER_DARK);
    theme.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, tool_ribbon::TEXT_WHITE);
    theme.widgets.inactive.bg_fill = tool_ribbon::PANEL_ELEVATED;
    theme.widgets.inactive.weak_bg_fill = tool_ribbon::PANEL_SURFACE;
    theme.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, tool_ribbon::BORDER_DARK);
    theme.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, tool_ribbon::TEXT_WHITE);
    theme.widgets.hovered.bg_fill = tool_ribbon::PANEL_HOVER;
    theme.widgets.hovered.weak_bg_fill = tool_ribbon::PANEL_HOVER;
    theme.widgets.hovered.bg_stroke = Stroke::new(1.1_f32, tool_ribbon::BLUE_ACCENT_BORDER);
    theme.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, tool_ribbon::TEXT_WHITE);
    theme.widgets.active.bg_fill = tool_ribbon::BLUE_ACCENT_SOFT;
    theme.widgets.active.weak_bg_fill = tool_ribbon::BLUE_ACCENT_SOFT;
    theme.widgets.active.bg_stroke = Stroke::new(1.2_f32, tool_ribbon::BLUE_ACCENT_BORDER);
    theme.widgets.active.fg_stroke = Stroke::new(1.0_f32, tool_ribbon::TEXT_WHITE);
    theme.widgets.open.bg_fill = tool_ribbon::PANEL_HOVER;
    theme.widgets.open.weak_bg_fill = tool_ribbon::PANEL_HOVER;
    theme.widgets.open.bg_stroke = Stroke::new(1.1_f32, tool_ribbon::BLUE_ACCENT_BORDER);
    theme.widgets.open.fg_stroke = Stroke::new(1.0_f32, tool_ribbon::TEXT_WHITE);
    ctx.set_visuals_of(egui::Theme::Dark, theme);
    ctx.set_theme(egui::Theme::Dark);
}

fn text_font_family(font: TextFont, bold: bool, italic: bool) -> FontFamily {
    FontFamily::Name(Arc::from(format!("{}-{bold}-{italic}", font.name())))
}

fn append_text_runs<'a>(
    job: &mut egui::text::LayoutJob,
    runs: impl IntoIterator<Item = TextRun<'a>>,
    color: Color32,
    scale: f32,
) {
    for run in runs {
        let format = run.format;
        let color = if run.link.is_some() {
            Color32::from_rgb(38, 112, 180)
        } else {
            color
        };
        let (font_scale, valign) = match format.script {
            TextScript::Baseline => (1., Align::BOTTOM),
            TextScript::Superscript => (0.72, Align::TOP),
            TextScript::Subscript => (0.72, Align::BOTTOM),
        };
        let font = FontId::new(
            f32::from(format.size) * scale * font_scale,
            text_font_family(format.font, format.bold, format.italic),
        );
        let underline = if format.underline || run.link.is_some() {
            Stroke::new(scale, color)
        } else {
            Stroke::NONE
        };
        job.append(
            run.text,
            0.,
            egui::TextFormat {
                font_id: font,
                color,
                underline,
                valign,
                ..Default::default()
            },
        );
    }
}

fn paragraph_format_controls(
    ui: &mut egui::Ui,
    format: &mut ParagraphFormat,
) -> Option<ParagraphList> {
    ui.label("Абзац");
    let styles = [
        (editing::TextStyle::Normal, "Обычный"),
        (editing::TextStyle::Heading1, "Заголовок 1"),
        (editing::TextStyle::Heading2, "Заголовок 2"),
    ];
    egui::ComboBox::from_id_salt("paragraph_style")
        .selected_text(styles[usize::from(format.style.heading_level())].1)
        .show_ui(ui, |ui| {
            for (style, label) in styles {
                ui.selectable_value(&mut format.style, style, label);
            }
        });
    for (alignment, label) in [
        (TextAlignment::Left, "Слева"),
        (TextAlignment::Center, "По центру"),
        (TextAlignment::Right, "Справа"),
    ] {
        ui.selectable_value(&mut format.alignment, alignment, label);
    }
    let lists = [
        (ParagraphList::None, "Без списка"),
        (ParagraphList::Bulleted, "Маркированный"),
        (ParagraphList::Numbered, "Нумерованный"),
    ];
    let mut selected = None;
    egui::ComboBox::from_id_salt("paragraph_list")
        .selected_text(match format.list {
            ParagraphList::None => "Без списка",
            ParagraphList::Bulleted => "Маркированный",
            ParagraphList::Numbered => "Нумерованный",
        })
        .show_ui(ui, |ui| {
            for (list, label) in lists {
                if ui.selectable_label(format.list == list, label).clicked() {
                    selected = Some(list);
                }
            }
        });
    selected
}

fn paragraph_anchor(rect: Rect, alignment: TextAlignment) -> (f32, Align) {
    match alignment {
        TextAlignment::Left => (rect.left(), Align::Min),
        TextAlignment::Center => (rect.center().x, Align::Center),
        TextAlignment::Right => (rect.right(), Align::Max),
    }
}

fn text_selection_menu(
    id: egui::Id,
    field: &mut egui::text_edit::TextEditOutput,
    selection: Option<egui::text::CCursorRange>,
) {
    let response = &field.response;
    let ctx = &response.ctx;
    if egui::Popup::is_id_open(ctx, id)
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape))
    {
        egui::Popup::close_id(ctx, id);
        field.state.cursor.set_char_range(selection);
        field.state.clone().store(ctx, response.id);
        response.request_focus();
        return;
    }
    let keyboard = response.has_focus()
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, Key::F10));
    let anchor = if keyboard {
        Some(response.rect.left_bottom())
    } else if response.secondary_clicked() {
        response.interact_pointer_pos()
    } else {
        None
    };
    if let Some(anchor) = anchor {
        ctx.data_mut(|data| data.insert_temp(id, anchor));
        egui::Popup::open_id(ctx, id);
    }
    let Some(anchor) = ctx.data(|data| data.get_temp::<Pos2>(id)) else {
        return;
    };
    if let Some(command) = egui::Popup::new(id, ctx.clone(), anchor, response.layer_id)
        .open_memory(None)
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(Align::Min))
        .style(egui::containers::menu::menu_style)
        .show(|ui| {
            let selected = selection.is_some_and(|range| !range.is_empty());
            let mut enabled = Vec::with_capacity(3);
            for (label, available, command) in [
                ("Вырезать", selected, egui::ViewportCommand::RequestCut),
                ("Копировать", selected, egui::ViewportCommand::RequestCopy),
                ("Вставить", true, egui::ViewportCommand::RequestPaste),
            ] {
                let item = ui.add_enabled(available, egui::Button::new(label));
                if item.clicked() {
                    ui.close();
                    return Some(command);
                }
                if available {
                    enabled.push(item.id);
                }
            }
            let up = ui.input(|input| input.key_pressed(Key::ArrowUp));
            if up || ui.input(|input| input.key_pressed(Key::ArrowDown)) {
                ui.memory_mut(|memory| {
                    memory.move_focus(egui::FocusDirection::None);
                    let current = enabled.iter().position(|id| memory.has_focus(*id));
                    let count = enabled.len();
                    let next = if up {
                        (current.unwrap_or(0) + count - 1) % count
                    } else {
                        current.map_or(0, |i| (i + 1) % count)
                    };
                    memory.request_focus(enabled[next]);
                });
            }
            None
        })
        .and_then(|popup| popup.inner)
    {
        field.state.cursor.set_char_range(selection);
        field.state.clone().store(ctx, response.id);
        response.request_focus();
        ctx.send_viewport_cmd(command);
    }
}

fn fragment_format_controls(ui: &mut egui::Ui, format: &mut TextFormat) {
    egui::ComboBox::from_id_salt("fragment_font")
        .width(122.)
        .selected_text(format.font.name())
        .show_ui(ui, |ui| {
            for font in TextFont::OPTIONS {
                ui.selectable_value(&mut format.font, font, font.name());
            }
        })
        .response
        .on_hover_text("Шрифт выделенного фрагмента");
    egui::ComboBox::from_id_salt("fragment_size")
        .width(54.)
        .selected_text(format!("{} пт", format.size))
        .show_ui(ui, |ui| {
            for size in [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 48, 72] {
                ui.selectable_value(&mut format.size, size, format!("{size} пт"));
            }
        })
        .response
        .on_hover_text("Размер выделенного фрагмента");
    for (value, label, tip) in [
        (&mut format.bold, RichText::new("B").strong(), "Полужирный"),
        (&mut format.italic, RichText::new("I").italics(), "Курсив"),
        (
            &mut format.underline,
            RichText::new("U").underline(),
            "Подчёркивание",
        ),
    ] {
        ui.toggle_value(value, label).on_hover_text(tip);
    }
    for (script, label, hint) in [
        (TextScript::Superscript, "x²", "Верхний индекс"),
        (TextScript::Subscript, "x₂", "Нижний индекс"),
    ] {
        if ui
            .selectable_label(format.script == script, label)
            .on_hover_text(hint)
            .clicked()
        {
            format.script = if format.script == script {
                TextScript::Baseline
            } else {
                script
            };
        }
    }
}

fn paper_edit_visuals(ui: &mut egui::Ui) {
    let v = ui.visuals_mut();
    v.override_text_color = Some(INK);
    v.extreme_bg_color = PAPER;
    v.selection.bg_fill = PALE;
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.inactive.bg_fill = PAPER;
    v.widgets.inactive.weak_bg_fill = PAPER;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, LINE);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, INK);
    v.widgets.hovered.bg_fill = PAPER;
    v.widgets.hovered.weak_bg_fill = PALE;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, INK);
    v.widgets.active.bg_fill = PAPER;
    v.widgets.active.weak_bg_fill = PALE;
    v.widgets.active.bg_stroke = Stroke::new(1.2_f32, ACCENT);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, INK);
}

const CALCULATION_PENDING: &str = "Ожидает пересчёта";

struct Worksheet {
    sheet: Sheet,
    automatic_recalculation: bool,
    plots_pending: bool,
    xml: String,
    name: String,
    path: Option<PathBuf>,
    rects: Vec<Rect>,
    input_indices: Vec<usize>,
    extent: egui::Vec2,
    formulas: usize,
    errors: usize,
    skipped_visual: usize,
    changed: usize,
    formula_changed: bool,
    unsaved: bool,
    recovery_revision: u64,
    origin: Pos2,
    plots: HashMap<usize, PlotRegion>,
    chart_defaults: Option<editing::ChartOptions>,
    plots3d: HashMap<usize, Plot3dRegion>,
    images: HashMap<usize, editing::ImageSpec>,
    areas: Vec<editing::AreaSpec>,
    precision: Option<usize>,
    page_settings: editing::PageSettings,
}

struct PlotRegion {
    spec: editing::ChartSpec,
    options: editing::ChartOptions,
    render_options: editing::ChartOptions,
    curves: Calc<chart_view::Curves>,
    viewport: chart_view::Viewport,
    zoom_history: Vec<chart_view::Viewport>,
}

#[derive(Clone, Copy)]
enum PlotZoom {
    Out,
    In,
    Reset,
}

impl PlotZoom {
    fn apply(self, viewport: &mut chart_view::Viewport, history: &mut Vec<chart_view::Viewport>) {
        if matches!(self, Self::Out) {
            if let Some(previous) = history.pop() {
                *viewport = previous;
                return;
            }
        }
        let previous = *viewport;
        match self {
            Self::Out => viewport.factor = (viewport.factor / 1.4).max(0.25),
            Self::In => viewport.factor = (viewport.factor * 1.4).min(16.0),
            Self::Reset => *viewport = chart_view::Viewport::default(),
        }
        if !matches!(self, Self::Out) && previous != *viewport {
            remember_zoom(history, previous);
        }
    }
}

fn remember_zoom(history: &mut Vec<chart_view::Viewport>, viewport: chart_view::Viewport) {
    const MAX_ZOOM_STEPS: usize = 32;
    if history.len() == MAX_ZOOM_STEPS {
        history.remove(0);
    }
    history.push(viewport);
}

struct ChartZoom {
    history: Vec<chart_view::Viewport>,
    region_id: String,
    preview: chart_view::Viewport,
    transform: Option<chart_view::PlotTransform>,
    selecting: bool,
    drag: Option<ChartZoomDrag>,
}

struct ChartZoomDrag {
    start: Pos2,
    transform: chart_view::PlotTransform,
}

impl ChartZoom {
    fn change_zoom(&mut self, change: PlotZoom) {
        change.apply(&mut self.preview, &mut self.history);
        self.drag = None;
    }

    fn select_area(&mut self, ui: &egui::Ui, transform: chart_view::PlotTransform, polar: bool) {
        let visible = transform.grid.intersect(ui.clip_rect());
        if !ui.input(|input| input.raw.focused) {
            self.drag = None;
            return;
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.transform.grid != transform.grid)
        {
            self.drag = None;
        }
        if ui.rect_contains_pointer(visible) || self.drag.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        let edges: Vec<_> = ui.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        ..
                    } => Some((*pos, *pressed)),
                    _ => None,
                })
                .collect()
        });
        for (pos, pressed) in edges {
            if pressed {
                self.drag = (visible.contains(pos)
                    && ui.ctx().layer_id_at(pos) == Some(ui.layer_id()))
                .then_some(ChartZoomDrag {
                    start: pos,
                    transform,
                });
            } else if let Some(drag) = self.drag.take() {
                let end = pos.clamp(visible.min, visible.max);
                let selected = if polar {
                    drag.transform.radial_selection(end)
                } else {
                    drag.transform.selection(drag.start, end)
                };
                if let Some(bounds) = selected {
                    remember_zoom(&mut self.history, self.preview);
                    self.preview = chart_view::Viewport {
                        factor: 1.,
                        frame: Some(bounds),
                    };
                    self.selecting = false;
                    ui.ctx().request_repaint();
                    break;
                }
            }
        }
        if !ui.input(|input| input.pointer.primary_down()) {
            self.drag = None;
        }
        if let Some((drag, pos)) = self.drag.as_ref().zip(ui.ctx().pointer_latest_pos()) {
            let rect = Rect::from_two_pos(drag.start, pos).intersect(visible);
            let painter = ui.painter().with_clip_rect(visible);
            if polar {
                if let Some((origin, radius)) = drag
                    .transform
                    .radial_guide(pos.clamp(visible.min, visible.max))
                {
                    painter.circle(
                        origin,
                        radius,
                        Color32::from_rgba_unmultiplied(37, 112, 218, 34),
                        Stroke::new(1.0_f32, ACCENT),
                    );
                }
                return;
            }
            painter.rect(
                rect,
                0.,
                Color32::from_rgba_unmultiplied(37, 112, 218, 34),
                Stroke::new(1.0_f32, ACCENT),
                StrokeKind::Inside,
            );
        }
    }
}

struct ChartTrace {
    region_id: String,
    snap: bool,
    sample: Option<chart_view::TraceSample>,
}

struct Plot3dRegion {
    spec: editing::Plot3dSpec,
    grid: Calc<list_rs::sheet::SurfaceGrid>,
}

#[derive(Clone)]
struct SheetSnapshot {
    xml: String,
    overrides: Vec<(String, f64)>,
    automatic_recalculation: Option<bool>,
    formula_changed: bool,
    unsaved: bool,
}

impl Worksheet {
    fn blank() -> Calc<Self> {
        Self::load(
            include_str!("../examples/blank.xmcd"),
            "Новый лист".into(),
            None,
        )
    }

    #[cfg(test)]
    fn demo() -> Calc<Self> {
        Self::load(list_rs::DEMO, "Давление под опорой".into(), None)
    }

    fn chart_example() -> Calc<Self> {
        use editing::{ChartSpec, NewRegion};
        let mut doc = Self::blank()?;
        doc.name = "Синус и косинус".into();
        doc.insert(
            Pos2::new(14., 12.),
            NewRegion::Text("Измените A, чтобы увидеть, как меняется амплитуда синуса."),
        )?;
        doc.insert(Pos2::new(14., 52.), NewRegion::Formula("A := 2"))?;
        doc.insert(
            Pos2::new(14., 92.),
            NewRegion::Formula("f(x) := A * sin(x)"),
        )?;
        let spec = ChartSpec::Function {
            expression: "f(x); cos(x)".into(),
            from: -6.28,
            to: 6.28,
        };
        doc.insert(Pos2::new(14., 141.), NewRegion::Chart(&spec))?;
        doc.unsaved = false;
        Ok(doc)
    }

    fn from_path(path: PathBuf) -> Calc<Self> {
        let xml = read_xml(&path)?;
        let name = path
            .file_stem()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .to_string();
        Self::load(&xml, name, Some(path))
    }

    fn load(xml: &str, name: String, path: Option<PathBuf>) -> Calc<Self> {
        Self::load_with_mode(xml, name, path, None)
    }

    fn load_with_mode(
        xml: &str,
        name: String,
        path: Option<PathBuf>,
        automatic: Option<bool>,
    ) -> Calc<Self> {
        let mut sheet = Sheet::import_with_base(xml, path.as_deref().and_then(Path::parent))?;
        let automatic_recalculation = match automatic {
            Some(automatic) => automatic,
            None => editing::automatic_recalculation(xml)?,
        };
        let img_specs = editing::images(xml)?;
        if automatic_recalculation {
            sheet.full();
        } else {
            sheet.defer_all();
        }
        let (_, formulas, errors) = sheet.counts();
        let mut input_indices = Vec::new();
        let mut rows = HashMap::<i32, Vec<usize>>::new();
        let mut extent = if path.is_none() || sheet.regions.is_empty() {
            vec2(625., 600.)
        } else {
            vec2(540., 410.)
        };
        let left = sheet
            .regions
            .iter()
            .filter(|r| !r.imported)
            .map(|r| r.visual.left)
            .fold(0., f32::min);
        let top = sheet
            .regions
            .iter()
            .filter(|r| !r.imported)
            .map(|r| r.visual.top)
            .fold(0., f32::min);
        let mut rects = Vec::with_capacity(sheet.regions.len());
        for (index, region) in sheet.regions.iter().enumerate() {
            if region.imported {
                rects.push(Rect::NOTHING);
                continue;
            }
            let visual = &region.visual;
            let position = Pos2::new(visual.left - left + 25., visual.top - top + 26.);
            let min_width = if region.text.is_some() { 80. } else { 240. };
            let size = if img_specs.contains_key(&region.source_id) {
                vec2(visual.width, visual.height)
            } else {
                vec2(visual.width.max(min_width), visual.height.max(23.))
            };
            let rect = Rect::from_min_size(position, size);
            extent = extent.max(rect.max.to_vec2() + vec2(25., 32.));
            rects.push(rect);
            if sheet.editable(index) {
                input_indices.push(index);
            }
            if !visual.graphical {
                rows.entry((visual.top / 3.).round() as i32)
                    .or_default()
                    .push(index);
            }
        }
        for row in rows.values_mut() {
            row.sort_by(|&a, &b| rects[a].left().total_cmp(&rects[b].left()));
            for pair in row.windows(2) {
                let (index, next) = (pair[0], pair[1]);
                let width = rects[next].left() - rects[index].left() - 7.;
                if width > 20. {
                    rects[index].max.x = rects[index].max.x.min(rects[index].left() + width);
                }
            }
        }
        let (specs, opts) = editing::chart_models(xml)?;
        let plots: HashMap<usize, PlotRegion> = sheet
            .regions
            .iter()
            .enumerate()
            .filter_map(|(index, region)| {
                if region.imported {
                    return None;
                }
                let spec = specs.get(&region.source_id)?.clone();
                let options = opts.get(&region.source_id).cloned().unwrap_or_default();
                let (curves, render_options) =
                    if automatic_recalculation || region.visual.plot_calculation_disabled {
                        sheet.chart_data(index, &spec, &options)
                    } else {
                        (Err(CALCULATION_PENDING.into()), options.clone())
                    };
                Some((
                    index,
                    PlotRegion {
                        render_options,
                        spec,
                        options,
                        curves,
                        viewport: chart_view::Viewport::default(),
                        zoom_history: Vec::new(),
                    },
                ))
            })
            .collect();
        let specs3d = editing::plots3d(xml)?;
        let plots3d: HashMap<usize, Plot3dRegion> = sheet
            .regions
            .iter()
            .enumerate()
            .filter_map(|(index, region)| {
                if region.imported {
                    return None;
                }
                let spec = specs3d.get(&region.source_id)?.clone();
                let grid = if automatic_recalculation || region.visual.plot_calculation_disabled {
                    sheet.surface_grid(index, &spec)
                } else {
                    Err(CALCULATION_PENDING.into())
                };
                Some((index, Plot3dRegion { spec, grid }))
            })
            .collect();
        let images: HashMap<usize, editing::ImageSpec> = sheet
            .regions
            .iter()
            .enumerate()
            .filter_map(|(index, region)| {
                if region.imported {
                    return None;
                }
                let spec = img_specs.get(&region.source_id)?.clone();
                Some((index, spec))
            })
            .collect();
        let areas = editing::areas(xml)?;
        for area in &areas {
            let outer_edge = if area.collapsed {
                area.top + 20.
            } else {
                area.bottom
            };
            extent.y = extent.y.max(outer_edge - top + 58.);
        }
        let skipped_visual = sheet
            .regions
            .iter()
            .enumerate()
            .filter(|(index, region)| {
                region.visual.graphical
                    && !plots.contains_key(index)
                    && !plots3d.contains_key(index)
                    && !images.contains_key(index)
            })
            .count();
        Ok(Self {
            plots_pending: !automatic_recalculation
                && plots
                    .keys()
                    .chain(plots3d.keys())
                    .any(|&index| !sheet.regions[index].visual.plot_calculation_disabled),
            sheet,
            automatic_recalculation,
            xml: xml.into(),
            name,
            path,
            rects,
            input_indices,
            extent,
            formulas,
            errors,
            skipped_visual,
            changed: 0,
            formula_changed: false,
            unsaved: false,
            recovery_revision: desktop_session::next_id(),
            origin: Pos2::new(left, top),
            plots,
            chart_defaults: editing::chart_defaults(xml)?,
            plots3d,
            images,
            areas,
            precision: editing::read_sheet_precision(xml)?,
            page_settings: editing::read_page_settings(xml)?,
        })
    }

    fn require_region_edit(&self, index: usize) -> Calc<()> {
        let region = self.sheet.regions.get(index).ok_or("Регион не найден")?;
        if !region.imported {
            editing::require_unlocked_position(&self.areas, region.visual.top)?;
        }
        if region.visual.properties.protected {
            return Err(format!(
                "Регион #{} защищён. Снимите защиту в свойствах региона.",
                region.source_id
            ));
        }
        Ok(())
    }

    fn update_input(&mut self, index: usize, number: Option<f64>) -> Calc<usize> {
        self.require_region_edit(index)?;
        let was_edited = self.sheet.edited(index);
        if !self.sheet.set_input(index, number, None)? {
            return Ok(0);
        }
        match (was_edited, self.sheet.edited(index)) {
            (false, true) => self.changed += 1,
            (true, false) => self.changed -= 1,
            _ => {}
        }
        let count = self.update_calculations();
        self.unsaved = true;
        self.recovery_revision = desktop_session::next_id();
        Ok(count)
    }

    fn update_calculations(&mut self) -> usize {
        if self.automatic_recalculation {
            let count = self.sheet.incremental();
            self.refresh_calculation_results();
            return count;
        }
        self.errors = self.sheet.counts().2;
        self.refresh_plots(true);
        0
    }

    fn calculation_pending(&self) -> bool {
        self.sheet.has_pending_calculations() || self.plots_pending
    }

    fn refresh_calculation_results(&mut self) {
        self.errors = self.sheet.counts().2;
        self.refresh_plots(self.sheet.has_pending_calculations());
    }

    fn refresh_plots(&mut self, pending: bool) {
        self.plots_pending = false;
        for (&index, graph) in &mut self.plots {
            graph.curves = if pending && !self.sheet.regions[index].visual.plot_calculation_disabled
            {
                self.plots_pending = true;
                Err(CALCULATION_PENDING.into())
            } else {
                let (curves, options) = self.sheet.chart_data(index, &graph.spec, &graph.options);
                graph.render_options = options;
                curves
            };
        }
        for (&index, graph) in &mut self.plots3d {
            graph.grid = if pending && !self.sheet.regions[index].visual.plot_calculation_disabled {
                self.plots_pending = true;
                Err(CALCULATION_PENDING.into())
            } else {
                self.sheet.surface_grid(index, &graph.spec)
            };
        }
    }

    fn by_id(&self, id: &str) -> Calc<usize> {
        let mut hits = self
            .sheet
            .regions
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.imported && r.source_id == id);
        let index = hits
            .next()
            .map(|(index, _)| index)
            .ok_or("не найден регион на листе")?;
        if hits.next().is_some() {
            return Err(format!("Номер региона {id} встречается несколько раз"));
        }
        Ok(index)
    }

    fn set_automatic_recalculation(&mut self, automatic: bool) {
        self.automatic_recalculation = automatic;
        if automatic {
            self.sheet.incremental();
            self.refresh_calculation_results();
        }
        self.unsaved = true;
        self.recovery_revision = desktop_session::next_id();
    }

    fn calculation_status(&self, message: &str) -> String {
        if self.calculation_pending() {
            format!("{message} · ожидается пересчёт")
        } else {
            format!(
                "{message} · рассчитано формул {}",
                self.formulas - self.errors
            )
        }
    }

    fn rebuild(&self, xml: &str, replacing: Option<usize>) -> Calc<Self> {
        let mut candidate = self.load_edited_xml(xml)?;
        for &old in &self.input_indices {
            if Some(old) == replacing || !self.sheet.edited(old) {
                continue;
            }
            let other = candidate.by_id(&self.sheet.regions[old].source_id)?;
            let value = self
                .sheet
                .input_value(old)
                .ok_or("не удалось восстановить заданный вход")?;
            if !candidate.sheet.editable(other) {
                return Err(format!("После правки вход #{} потерял единицу или число. Сначала верните его исходное значение.", old + 1));
            }
            candidate.sheet.set(other, Some(value), None)?;
            candidate.changed += 1;
        }
        candidate.update_calculations();
        candidate.formula_changed = true;
        candidate.unsaved = true;
        Ok(candidate)
    }

    fn load_edited_xml(&self, xml: &str) -> Calc<Self> {
        Self::load_with_mode(
            xml,
            self.name.clone(),
            self.path.clone(),
            Some(self.automatic_recalculation),
        )
    }

    fn insert(&mut self, at: Pos2, region: editing::NewRegion<'_>) -> Calc<usize> {
        self.insert_sized(at, region, None)
    }

    fn insert_sized(
        &mut self,
        at: Pos2,
        region: editing::NewRegion<'_>,
        size: Option<egui::Vec2>,
    ) -> Calc<usize> {
        let math = matches!(
            &region,
            editing::NewRegion::Formula(_) | editing::NewRegion::Table(_, _)
        );
        let (xml, id) = editing::insert_region(&self.xml, at.x, at.y, region)?;
        let xml = match size {
            Some(size) => editing::grow_formula_region(&xml, &id, size.x, size.y)?,
            None => xml,
        };
        let candidate = self.rebuild(&xml, None)?;
        let index = candidate.by_id(&id)?;
        if math && candidate.automatic_recalculation {
            candidate.sheet.display(index)?;
        }
        if let Some(graph) = candidate
            .plots
            .get(&index)
            .filter(|_| candidate.automatic_recalculation)
        {
            graph.curves.as_ref().map_err(Clone::clone)?;
        }
        if let Some(graph3d) = candidate
            .plots3d
            .get(&index)
            .filter(|_| candidate.automatic_recalculation)
        {
            graph3d.grid.as_ref().map_err(Clone::clone)?;
        }
        *self = candidate;
        Ok(index)
    }

    fn change_plot3d(&mut self, index: usize, spec: &editing::Plot3dSpec) -> Calc<()> {
        self.require_region_edit(index)?;
        let id = &self.sheet.regions[index].source_id;
        let xml = editing::replace_plot3d(&self.xml, id, spec)?;
        let candidate = self.rebuild(&xml, None)?;
        let grid = &candidate
            .plots3d
            .get(&index)
            .ok_or("не найден 3D-график")?
            .grid;
        if candidate.automatic_recalculation
            && !candidate.sheet.regions[index]
                .visual
                .plot_calculation_disabled
        {
            grid.as_ref().map_err(Clone::clone)?;
        }
        *self = candidate;
        Ok(())
    }

    fn save_plot3d_angle(&mut self, index: usize, yaw_deg: f32, pitch_deg: f32) -> Calc<()> {
        self.require_region_edit(index)?;
        let Some(mut spec) = self.plots3d.get(&index).map(|p| p.spec.clone()) else {
            return Ok(());
        };
        spec.yaw_deg = yaw_deg.clamp(-360.0, 360.0);
        spec.pitch_deg = pitch_deg.clamp(-85.0, 85.0);
        let id = self.sheet.regions[index].source_id.clone();
        self.xml = editing::replace_plot3d(&self.xml, &id, &spec)?;
        if let Some(plot) = self.plots3d.get_mut(&index) {
            plot.spec = spec;
        }
        self.unsaved = true;
        self.recovery_revision = desktop_session::next_id();
        Ok(())
    }

    fn change_chart(
        &mut self,
        index: usize,
        chart: &editing::ChartSpec,
        options: &editing::ChartOptions,
        save_defaults: bool,
    ) -> Calc<()> {
        self.require_region_edit(index)?;
        let id = &self.sheet.regions[index].source_id;
        let xml = editing::replace_chart_with_options(&self.xml, id, chart, options)?;
        let xml = if save_defaults {
            editing::set_chart_defaults(&xml, options)?
        } else {
            xml
        };
        let candidate = self.rebuild(&xml, None)?;
        let curves = &candidate
            .plots
            .get(&index)
            .ok_or("не найден график")?
            .curves;
        if candidate.automatic_recalculation
            && !candidate.sheet.regions[index]
                .visual
                .plot_calculation_disabled
        {
            curves.as_ref().map_err(Clone::clone)?;
        }
        *self = candidate;
        Ok(())
    }

    fn apply_formula(&mut self, index: usize, source: &str) -> Calc<()> {
        self.apply_formula_sized(index, source, None, None)
    }

    fn apply_formula_sized(
        &mut self,
        index: usize,
        source: &str,
        size: Option<egui::Vec2>,
        table_headers: Option<&[String]>,
    ) -> Calc<()> {
        self.require_region_edit(index)?;
        let edit = self
            .sheet
            .regions
            .get(index)
            .and_then(|region| region.visual.editor.as_ref())
            .ok_or("выберите численную формулу на листе")?;
        let region = &self.sheet.regions[index];
        if edit.source.as_deref() == Some(source.trim())
            && !self.sheet.edited(index)
            && table_headers.is_none_or(|headers| headers == region.visual.table_headers)
        {
            return Ok(());
        }
        let (edited, matrix_size) = edit.replacement_with_matrix_size(&self.xml, source)?;
        let xml = editing::patch(&self.xml, vec![(edit.statement.clone(), edited)])?;
        let size = match (size, matrix_size) {
            (Some(measured), Some((width, height))) => {
                Some(measured.max(vec2(width as f32, height as f32)))
            }
            (None, Some((width, height))) => Some(vec2(width as f32, height as f32)),
            (measured, None) => measured,
        };
        let xml = match size {
            Some(size) => editing::grow_formula_region(
                &xml,
                &self.sheet.regions[index].source_id,
                size.x,
                size.y,
            )?,
            None => xml,
        };
        let xml = match table_headers {
            Some(headers) => editing::set_table_headers(&xml, &region.source_id, headers)?,
            None => xml,
        };
        let candidate = self.rebuild(&xml, Some(index))?;
        if candidate.automatic_recalculation
            && !candidate.sheet.regions[index].calculation_disabled()
        {
            candidate.sheet.display(index)?;
        }
        *self = candidate;
        Ok(())
    }

    fn set_formula_calculation_disabled(&mut self, index: usize, disabled: bool) -> Calc<()> {
        self.require_region_edit(index)?;
        let region = &self.sheet.regions[index];
        if region.calculation_disabled() == disabled {
            return Ok(());
        }
        let xml = if self.sheet.edited(index) {
            let range = region
                .visual
                .editor
                .as_ref()
                .and_then(|edit| edit.input_number.clone())
                .ok_or("в исходной формуле не найдено число для записи")?;
            let value = self
                .sheet
                .input_value(index)
                .ok_or("не удалось прочитать изменённый вход")?;
            editing::patch(&self.xml, vec![(range, editing::literal(value))])?
        } else {
            self.xml.clone()
        };
        let xml = editing::set_formula_calculation_disabled(&xml, &region.source_id, disabled)?;
        *self = self.rebuild(&xml, Some(index))?;
        Ok(())
    }

    fn export(&self) -> Calc<String> {
        let mut changes = Vec::with_capacity(self.changed);
        for &index in &self.input_indices {
            if !self.sheet.edited(index) {
                continue;
            }
            let range = self.sheet.regions[index]
                .visual
                .editor
                .as_ref()
                .and_then(|edit| edit.input_number.clone())
                .ok_or("в исходной формуле не найдено число для записи")?;
            let value = self
                .sheet
                .input_value(index)
                .ok_or("не удалось прочитать изменённый вход")?;
            changes.push((range, editing::literal(value)));
        }
        let xml = editing::patch(&self.xml, changes)?;
        let xml = if editing::automatic_recalculation(&xml)? == self.automatic_recalculation {
            xml
        } else {
            editing::set_automatic_recalculation(&xml, self.automatic_recalculation)?
        };
        let xml = editing::export_xml(&xml, self.formula_changed || self.changed > 0)?;
        Sheet::import_with_base(&xml, self.path.as_deref().and_then(Path::parent))?;
        Ok(xml)
    }

    fn input_overrides(&self) -> Vec<(String, f64)> {
        self.input_indices
            .iter()
            .filter(|&&index| self.sheet.edited(index))
            .filter_map(|&index| {
                Some((
                    self.sheet.regions[index].source_id.clone(),
                    self.sheet.input_value(index)?,
                ))
            })
            .collect()
    }

    fn snapshot(&self) -> SheetSnapshot {
        SheetSnapshot {
            xml: self.xml.clone(),
            overrides: self.input_overrides(),
            automatic_recalculation: Some(self.automatic_recalculation),
            formula_changed: self.formula_changed,
            unsaved: self.unsaved,
        }
    }

    fn restore(&mut self, snap: SheetSnapshot) -> Calc<()> {
        *self = Self::from_snapshot(snap, self.name.clone(), self.path.clone())?;
        Ok(())
    }

    fn from_snapshot(snap: SheetSnapshot, name: String, path: Option<PathBuf>) -> Calc<Self> {
        let mut candidate =
            Self::load_with_mode(&snap.xml, name, path, snap.automatic_recalculation)?;
        for (id, value) in snap.overrides {
            if let Ok(index) = candidate.by_id(&id) {
                if candidate.sheet.editable(index) {
                    candidate.sheet.set(index, Some(value), None)?;
                    candidate.changed += 1;
                }
            }
        }
        candidate.update_calculations();
        candidate.formula_changed = snap.formula_changed;
        candidate.unsaved = snap.unsaved;
        Ok(candidate)
    }

    fn move_regions(&mut self, moves: &[(String, f32, f32)]) -> Calc<()> {
        let xml = editing::move_regions(&self.xml, moves)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(())
    }

    fn delete_regions(&mut self, ids: &[String]) -> Calc<()> {
        let xml = editing::delete_regions(&self.xml, ids)?;
        *self = self.rebuild_after_removing_regions(&xml, ids)?;
        Ok(())
    }

    fn rebuild_after_removing_regions(&self, xml: &str, ids: &[String]) -> Calc<Self> {
        let mut candidate = self.load_edited_xml(xml)?;
        for &old in &self.input_indices {
            if !self.sheet.edited(old) {
                continue;
            }
            let id = &self.sheet.regions[old].source_id;
            if ids.iter().any(|removed| removed == id) {
                continue;
            }
            if let Ok(other) = candidate.by_id(id) {
                if let Some(value) = self.sheet.input_value(old) {
                    if candidate.sheet.editable(other) {
                        candidate.sheet.set(other, Some(value), None)?;
                        candidate.changed += 1;
                    }
                }
            }
        }
        candidate.update_calculations();
        candidate.formula_changed = true;
        candidate.unsaved = true;
        Ok(candidate)
    }

    fn paste_regions(
        &mut self,
        items: &[editing::ClipboardRegion],
        base_left: f32,
        base_top: f32,
    ) -> Calc<Vec<String>> {
        let (xml, new_ids) = editing::paste_regions(&self.xml, items, base_left, base_top)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(new_ids)
    }

    fn set_display_unit(&mut self, index: usize, unit: Option<&str>) -> Calc<()> {
        self.require_region_edit(index)?;
        let id = self
            .sheet
            .regions
            .get(index)
            .ok_or("выберите формулу на листе")?
            .source_id
            .clone();
        let xml = editing::set_display_unit(&self.xml, &id, unit)?;
        let candidate = self.rebuild(&xml, None)?;
        let new_idx = candidate.by_id(&id)?;
        if candidate.automatic_recalculation {
            candidate
                .sheet
                .display_with_precision(new_idx, candidate.precision)?;
        }
        *self = candidate;
        Ok(())
    }

    fn set_precision(&mut self, precision: Option<usize>) -> Calc<()> {
        let xml = editing::set_sheet_precision(&self.xml, precision)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(())
    }

    fn replace_text(&mut self, index: usize, text: &str, style: editing::TextStyle) -> Calc<()> {
        let id = self
            .sheet
            .regions
            .get(index)
            .ok_or("выберите текстовый регион")?
            .source_id
            .clone();
        let xml = editing::replace_text_region(&self.xml, &id, text, style)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(())
    }

    fn insert_area(&mut self, title: &str, top: f32, bottom: f32) -> Calc<String> {
        let (xml, id) = editing::insert_area(&self.xml, title, top, bottom)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(id)
    }

    fn toggle_area(&mut self, area_id: &str) -> Calc<()> {
        let xml = editing::toggle_area(&self.xml, area_id)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(())
    }

    fn delete_area(&mut self, area_id: &str) -> Calc<()> {
        let xml = editing::delete_area(&self.xml, area_id)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(())
    }

    fn set_page_settings(&mut self, settings: &editing::PageSettings) -> Calc<()> {
        let xml = editing::set_page_settings(&self.xml, settings)?;
        let candidate = self.rebuild(&xml, None)?;
        *self = candidate;
        Ok(())
    }

    fn print_pages(&self) -> Vec<report::PageSlice> {
        report::compute_pages(&self.sheet, self.page_settings.pagination_height())
    }

    #[cfg(test)]
    fn build_html_report(&self) -> String {
        self.build_report_range(None, false)
    }

    fn build_report_range(
        &self,
        range: Option<std::ops::RangeInclusive<usize>>,
        rtf: bool,
    ) -> String {
        let titles: HashMap<usize, String> = self
            .plots
            .iter()
            .map(|(&idx, p)| (idx, p.spec.title()))
            .collect();
        let charts: HashMap<usize, report::ChartReport<'_>> = self
            .plots
            .iter()
            .map(|(&idx, p)| {
                (
                    idx,
                    report::ChartReport {
                        curves: &p.curves,
                        options: &p.render_options,
                        is_polar: p.spec.is_polar(),
                        title: titles.get(&idx).map_or("", String::as_str),
                    },
                )
            })
            .collect();
        let plots3d: HashMap<usize, report::Plot3dReport<'_>> = self
            .plots3d
            .iter()
            .map(|(&idx, p)| {
                (
                    idx,
                    report::Plot3dReport {
                        grid: &p.grid,
                        spec: &p.spec,
                    },
                )
            })
            .collect();
        let render = if rtf {
            report::render_rtf_report_with_charts
        } else {
            report::render_html_report_range
        };
        render(
            &self.name,
            &self.sheet,
            &charts,
            &plots3d,
            &self.images,
            &self.page_settings,
            self.precision,
            range,
        )
    }
}

enum Open {
    Picker,
    File(PathBuf),
    Recovery,
    Demo,
    Blank,
    CloseTab,
    Exit,
}

enum InsertCommand {
    Formula,
    Text,
    Tool(tool_ribbon::ToolAction),
    Csv,
    Reference,
    PageBreak,
    Area,
    Image,
}

#[derive(Clone)]
struct SheetMenu {
    anchor: Pos2,
    at: Pos2,
    target: SheetMenuTarget,
}

#[derive(Clone, Debug, PartialEq)]
enum SheetMenuTarget {
    Blank,
    Region(String),
    Area(String),
    Link { region_id: String, link: WebLink },
}

enum DraftRegion {
    Formula {
        math: MathEditor,
        text: String,
        text_mode: bool,
    },
    Text {
        body: String,
        style: editing::TextStyle,
        replace_region: Option<usize>,
        rich: Option<StyledText>,
        rich_active: bool,
        selection: Option<egui::text::CCursorRange>,
        link_input: Option<String>,
        spellcheck: Box<spellcheck::Panel>,
    },
    Chart(Box<chart_view::Draft>),
    Plot3d(Box<plot3d_view::Draft3d>),
}

fn new_text_draft() -> DraftRegion {
    DraftRegion::Text {
        body: String::new(),
        style: editing::TextStyle::Normal,
        replace_region: None,
        rich: Some(StyledText::plain("", TextFormat::for_heading(0))),
        rich_active: false,
        selection: None,
        link_input: None,
        spellcheck: Box::default(),
    }
}

fn formula_draft(initial: String) -> DraftRegion {
    let mut math = MathEditor::empty();
    if !initial.is_empty() {
        math.insert_text(&initial);
    }
    let text = math.to_source();
    DraftRegion::Formula {
        math,
        text,
        text_mode: false,
    }
}

struct Insertion {
    at: Pos2,
    draft: DraftRegion,
    error: Option<String>,
    focus: bool,
    replace_chart: Option<usize>,
    replace_formula: Option<usize>,
}

struct FormulaEditor {
    index: usize,
    draft: String,
    synced_draft: String,
    math: MathEditor,
    text_mode: bool,
    error: Option<String>,
    focus: bool,
}

struct TableFile {
    path: PathBuf,
    options: data_io::TableImportOptions,
    xlsx_sheet: String,
    xlsx_range: String,
    headers: bool,
    needs_read: bool,
}

struct TableEditor {
    name: String,
    headers: Vec<String>,
    rows: usize,
    cols: usize,
    cells: Vec<String>,
    mixed: bool,
    replace_region: Option<usize>,
    error: Option<String>,
    file: Option<TableFile>,
}

impl TableEditor {
    fn from_csv(name: String, table: data_io::CsvTable, replace_region: Option<usize>) -> Self {
        let cells = table
            .values
            .into_iter()
            .map(|value| value.to_string())
            .collect();
        Self {
            name,
            headers: table.headers,
            rows: table.rows,
            cols: table.cols,
            cells,
            mixed: false,
            replace_region,
            error: None,
            file: None,
        }
    }

    fn empty(name: &str, rows: usize, cols: usize) -> Self {
        Self::from_csv(name.into(), data_io::CsvTable::empty(rows, cols), None)
    }

    fn load_file(&mut self, path: PathBuf) {
        if data_io::is_prn_path(&path) {
            self.mixed = false;
        }
        self.file = Some(TableFile {
            path,
            options: data_io::TableImportOptions::default(),
            xlsx_sheet: String::new(),
            xlsx_range: String::new(),
            headers: false,
            needs_read: true,
        });
        self.read_file();
    }

    fn read_file(&mut self) {
        let Some(file) = &mut self.file else {
            return;
        };
        let result = if data_io::is_xlsx_path(&file.path) {
            data_io::read_xlsx_file(
                &file.path,
                data_io::XlsxImportOptions {
                    sheet: &file.xlsx_sheet,
                    range: &file.xlsx_range,
                    headers: file.headers,
                    mixed: self.mixed,
                },
            )
        } else if self.mixed {
            data_io::read_mixed_csv_file(&file.path, file.options, file.headers)
        } else {
            data_io::read_table_file(&file.path, file.options).map(Into::into)
        };
        match result {
            Ok(loaded) => {
                file.needs_read = false;
                self.headers = loaded.headers;
                self.rows = loaded.rows;
                self.cols = loaded.cols;
                self.cells = loaded
                    .cells
                    .into_iter()
                    .map(|cell| cell.editor_text())
                    .collect();
                self.error = None;
            }
            Err(error) => {
                file.needs_read = true;
                self.error = Some(error);
            }
        }
    }

    fn resize(&mut self, new_rows: usize, new_cols: usize) {
        let new_rows = new_rows.clamp(1, 64);
        let new_cols = new_cols.clamp(1, 32);
        if new_rows == self.rows && new_cols == self.cols {
            return;
        }
        let default = if self.mixed { "" } else { "0" };
        let mut next = vec![default.to_owned(); new_rows * new_cols];
        for r in 0..self.rows.min(new_rows) {
            for c in 0..self.cols.min(new_cols) {
                next[r * new_cols + c] = self.cells[r * self.cols + c].clone();
            }
        }
        self.rows = new_rows;
        self.cols = new_cols;
        self.cells = next;
        if !self.headers.is_empty() {
            self.headers.resize(new_cols, String::new());
        }
    }

    fn to_formula(&self) -> Calc<String> {
        if self.mixed {
            return data_io::DataTable {
                headers: Vec::new(),
                rows: self.rows,
                cols: self.cols,
                cells: self
                    .cells
                    .iter()
                    .map(|cell| data_io::TableCell::from_editor(cell))
                    .collect(),
            }
            .to_formula(&self.name);
        }
        let mut values = Vec::with_capacity(self.cells.len());
        for (idx, cell) in self.cells.iter().enumerate() {
            let r = idx / self.cols + 1;
            let c = idx % self.cols + 1;
            let val = number(cell.trim()).map_err(|_| {
                format!("некорректное число в ячейке ({r}, {c}): «{}»", cell.trim())
            })?;
            values.push(val);
        }
        let table = data_io::CsvTable {
            headers: self.headers.clone(),
            rows: self.rows,
            cols: self.cols,
            values,
        };
        table.to_formula(&self.name)
    }
}

struct DragState {
    ids: Vec<String>,
    origins: Vec<(String, f32, f32)>,
    start_pointer: Pos2,
    delta_sheet: egui::Vec2,
    moved: bool,
}

impl DragState {
    fn update(&mut self, pointer: Pos2, zoom: f32) {
        let requested = (pointer - self.start_pointer) / zoom;
        self.moved |= requested.length() > 2.;
        let (min, max) = self.origins.iter().fold(
            (
                egui::Vec2::splat(f32::NEG_INFINITY),
                egui::Vec2::splat(f32::INFINITY),
            ),
            |(min, max), (_, left, top)| {
                let from = vec2(*left, *top);
                (
                    min.max(-from),
                    max.min(egui::Vec2::splat(editing::MAX_REGION_COORDINATE) - from),
                )
            },
        );
        let axis = |requested: f32, lower: f32, upper: f32| {
            if requested == 0. || lower > upper {
                0.
            } else {
                requested.clamp(lower, upper)
            }
        };
        self.delta_sheet = vec2(
            axis(requested.x, min.x, max.x),
            axis(requested.y, min.y, max.y),
        );
    }

    fn destinations(self) -> Vec<(String, f32, f32)> {
        if !self.moved || self.delta_sheet == egui::Vec2::ZERO {
            return Vec::new();
        }
        self.origins
            .into_iter()
            .map(|(id, left, top)| (id, left + self.delta_sheet.x, top + self.delta_sheet.y))
            .collect()
    }
}

const SHEET_ROW_HEIGHT: f32 = 30.;

struct ResizeDrag {
    id: String,
    start_size: egui::Vec2,
    start_pointer: Pos2,
}

#[derive(Default)]
struct RegionSearch {
    query: String,
    focused: bool,
    mode: SheetSearchMode,
    feedback: Option<String>,
}

#[derive(Default)]
enum SheetSearchMode {
    #[default]
    Find,
    Replace(String),
    Page(usize),
    CalculationErrors,
    Redefinitions,
    CalculationTrace,
    PageBreaks,
}

enum SheetSearchAction {
    Select(usize),
    ShowCalculationError(usize),
    ShowDefinition(usize),
    Replace(bool),
    Page(f32),
    RemovePageBreak(usize),
}

#[derive(Clone, Copy)]
enum ReportFormat {
    Html,
    Pdf,
    Rtf,
    Print,
}

struct FilePropertiesDialog {
    fields: editing::FileProperties,
    focus_title: bool,
    error: Option<String>,
}

struct ReportDialog {
    format: ReportFormat,
    selected_pages: bool,
    first: usize,
    last: usize,
}

#[derive(Clone, Copy)]
enum Recalculation {
    Region(usize),
    Pending,
    Full,
    WithFileWrites,
}

struct CalculationTrace {
    revision: u64,
    duration: Duration,
    steps: Vec<list_rs::sheet::CalculationStep>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SheetPaste {
    Auto,
    Text,
    Table,
    Image,
}

struct MarqueeState {
    start: Pos2,
    current: Pos2,
}

struct AreaDialog {
    id: Option<String>,
    title: String,
    top: f32,
    height: f32,
    display: editing::AreaDisplay,
    error: Option<String>,
}

struct AreaLockDialog {
    id: String,
    options: Option<editing::AreaLockOptions>,
    password: String,
    confirmation: String,
    focus_password: bool,
    error: Option<String>,
}

impl AreaLockDialog {
    fn new(id: String, options: Option<editing::AreaLockOptions>) -> Self {
        Self {
            id,
            options,
            password: String::new(),
            confirmation: String::new(),
            focus_password: true,
            error: None,
        }
    }
}

impl AreaDialog {
    fn for_area(area: &editing::AreaSpec) -> Self {
        Self {
            id: Some(area.id.clone()),
            title: area.title.clone(),
            top: area.top,
            height: area.bottom - area.top,
            display: area.display,
            error: None,
        }
    }
}

struct AnimationState {
    input_index: usize,
    from: String,
    to: String,
    steps: usize,
    fps: f32,
    frame: usize,
    playing: bool,
    last_tick: Instant,
    error: Option<String>,
}

struct RegionPropertiesDialog {
    ids: Vec<String>,
    draft: RegionProperties,
    common: CommonRegionProperties,
    error: Option<String>,
}

#[derive(Default)]
struct CommonRegionProperties {
    background: bool,
    border: bool,
    highlight: bool,
    protected: bool,
}

impl CommonRegionProperties {
    fn apply(&self, current: &mut RegionProperties, draft: &RegionProperties) {
        if self.background {
            current.background = draft.background;
        }
        if self.border {
            current.border = draft.border;
        }
        if self.highlight {
            current.highlight = draft.highlight;
        }
        if self.protected {
            current.protected = draft.protected;
        }
    }
}

struct Workbench {
    document: Worksheet,
    load: Option<mpsc::Receiver<Calc<Worksheet>>>,
    pdf_export: Option<mpsc::Receiver<Calc<PathBuf>>>,
    reload_pending: bool,
    command: Option<Open>,
    generation: u64,
    recovery_id: u64,
    selected: Option<usize>,
    selected_ids: Vec<String>,
    jump: Option<usize>,
    entry: String,
    unit_entry: String,
    details: String,
    zoom: f32,
    sheet_width: f32,
    last_inline_caret: Option<(Cursor, egui::Vec2)>,
    fit: bool,
    show_inputs: bool,
    show_toolbar: bool,
    show_format_bar: bool,
    additional_panels: desktop_panels::Layout,
    status: String,
    error: Option<String>,
    editor: Option<FormulaEditor>,
    table_editor: Option<TableEditor>,
    caret: Option<Pos2>,
    insertion: Option<Insertion>,
    undo_stack: Vec<SheetSnapshot>,
    redo_stack: Vec<SheetSnapshot>,
    clipboard: Vec<editing::ClipboardRegion>,
    drag: Option<DragState>,
    resize_drag: Option<ResizeDrag>,
    region_search: Option<RegionSearch>,
    formula_catalog: Option<formula_catalog::Catalog>,
    trace_calculations: bool,
    calculation_trace: Option<CalculationTrace>,
    warn_redefinitions: bool,
    jump_page: Option<f32>,
    marquee: Option<MarqueeState>,
    show_palette: bool,
    ribbon_expanded: bool,
    palette_tab: math_view::PaletteTab,
    tool_search: tool_ribbon::SearchState,
    matrix_rows: usize,
    matrix_cols: usize,
    show_grid: bool,
    show_regions: bool,
    print_preview: bool,
    file_dialog: Option<FilePropertiesDialog>,
    page_dialog: Option<editing::PageSettings>,
    report_dialog: Option<ReportDialog>,
    animation: Option<AnimationState>,
    chart_trace: Option<ChartTrace>,
    chart_zoom: Option<ChartZoom>,
    area_dialog: Option<AreaDialog>,
    area_lock_dialog: Option<AreaLockDialog>,
    region_properties: Option<RegionPropertiesDialog>,
    textures: HashMap<String, Option<egui::TextureHandle>>,
    auto_reload: bool,
    file_stamp: Option<(SystemTime, u64)>,
    last_watch_check: Instant,
}

impl Workbench {
    fn new(ctx: &egui::Context, path: Option<PathBuf>) -> Calc<Self> {
        install_fonts(ctx);
        let (document, error) = match path.map(Worksheet::from_path) {
            Some(Ok(document)) => (document, None),
            Some(Err(error)) => (Worksheet::blank()?, Some(error)),
            None => (Worksheet::blank()?, None),
        };
        Ok(Self::with_document(ctx, document, error))
    }

    fn with_document(ctx: &egui::Context, document: Worksheet, error: Option<String>) -> Self {
        let fit = document.extent.x > 760.;
        let file_stamp = document.path.as_deref().and_then(file_stamp);
        let status = if document.path.is_some() {
            document.calculation_status("Лист открыт")
        } else {
            "Лист открыт".into()
        };
        Self {
            document,
            load: None,
            pdf_export: None,
            reload_pending: false,
            command: None,
            generation: desktop_session::next_id(),
            recovery_id: desktop_session::next_id(),
            selected: None,
            selected_ids: Vec::new(),
            jump: None,
            entry: String::new(),
            unit_entry: String::new(),
            details: String::new(),
            zoom: NORMAL_ZOOM,
            sheet_width: ctx.content_rect().width(),
            last_inline_caret: None,
            fit,
            show_inputs: false,
            show_toolbar: true,
            show_format_bar: true,
            additional_panels: desktop_panels::Layout::default(),
            status,
            error,
            editor: None,
            table_editor: None,
            caret: None,
            insertion: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            clipboard: Vec::new(),
            drag: None,
            resize_drag: None,
            region_search: None,
            formula_catalog: None,
            trace_calculations: false,
            calculation_trace: None,
            warn_redefinitions: true,
            jump_page: None,
            marquee: None,
            show_palette: true,
            ribbon_expanded: false,
            palette_tab: math_view::PaletteTab::Operators,
            tool_search: tool_ribbon::SearchState::default(),
            matrix_rows: 2,
            matrix_cols: 2,
            show_grid: false,
            show_regions: false,
            print_preview: false,
            file_dialog: None,
            page_dialog: None,
            report_dialog: None,
            animation: None,
            chart_trace: None,
            chart_zoom: None,
            area_dialog: None,
            area_lock_dialog: None,
            region_properties: None,
            textures: HashMap::new(),
            auto_reload: true,
            file_stamp,
            last_watch_check: Instant::now(),
        }
    }

    fn request_open(&mut self, action: Open) {
        if self.command.is_none() {
            self.command = Some(action);
        }
    }

    fn load_current_file(&mut self, ctx: &egui::Context) {
        self.reload_pending = false;
        let Some(path) = self.document.path.clone() else {
            return;
        };
        self.error = None;
        self.status = format!("Открывается {}", file_name(&path));
        let (tx, rx) = mpsc::channel();
        self.load = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Worksheet::from_path(path));
            ctx.request_repaint();
        });
    }

    fn replace(&mut self, document: Worksheet) {
        self.document = document;
        self.load = None;
        self.command = None;
        self.reload_pending = false;
        self.generation = desktop_session::next_id();
        self.selected = None;
        self.selected_ids.clear();
        self.jump = None;
        self.entry.clear();
        self.unit_entry.clear();
        self.details.clear();
        self.editor = None;
        self.table_editor = None;
        self.file_dialog = None;
        self.page_dialog = None;
        self.report_dialog = None;
        self.animation = None;
        self.chart_trace = None;
        self.chart_zoom = None;
        self.area_dialog = None;
        self.region_properties = None;
        self.textures.clear();
        self.caret = None;
        self.insertion = None;
        self.last_inline_caret = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.drag = None;
        self.marquee = None;
        self.resize_drag = None;
        self.region_search = None;
        self.formula_catalog = None;
        self.jump_page = None;
        self.error = None;
        self.file_stamp = self.document.path.as_deref().and_then(file_stamp);
        self.last_watch_check = Instant::now();
        self.fit = self.document.extent.x > 760.;
        self.zoom = NORMAL_ZOOM;
        self.status = self.document.calculation_status("Лист открыт");
    }

    fn reload_from_disk_if_changed(&mut self) -> bool {
        let Some(path) = self.document.path.clone() else {
            return false;
        };
        let Some(stamp) = file_stamp(&path) else {
            return false;
        };
        if self.file_stamp == Some(stamp) {
            return false;
        }
        if self.document.unsaved {
            self.status = "Файл изменён на диске (Ctrl+R — перезагрузить)".into();
            return false;
        }
        let Ok(updated) = Worksheet::from_path(path) else {
            return false;
        };
        self.file_stamp = Some(stamp);
        self.document = updated;
        self.generation = desktop_session::next_id();
        self.chart_zoom = None;
        self.jump = None;
        self.textures.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.sync_selection_from_ids();
        self.error = None;
        self.status = self.document.calculation_status("Лист обновлён с диска");
        true
    }

    fn check_external_file_change(&mut self, ctx: &egui::Context) {
        if !self.auto_reload
            || self.document.path.is_none()
            || self.load.is_some()
            || self.reload_pending
            || self.insertion.is_some()
            || self.editor.is_some()
            || self.table_editor.is_some()
            || self.file_dialog.is_some()
            || self.page_dialog.is_some()
            || self.report_dialog.is_some()
            || self.area_dialog.is_some()
            || self.area_lock_dialog.is_some()
            || self.animation.is_some()
            || self.drag.is_some()
            || self.marquee.is_some()
        {
            return;
        }
        if self.last_watch_check.elapsed() >= Duration::from_millis(500) {
            self.last_watch_check = Instant::now();
            if self.reload_from_disk_if_changed() {
                ctx.request_repaint();
            }
        }
        ctx.request_repaint_after(Duration::from_millis(600));
    }

    fn has_draft(&self) -> bool {
        self.insertion.is_some() || self.editor.is_some() || self.table_editor.is_some()
    }

    fn sheet_commands_available(&self, ctx: &egui::Context) -> bool {
        self.load.is_none()
            && !self.has_draft()
            && !self.has_modal()
            && !self.tool_search.is_blocking_sheet(ctx)
    }

    fn selection_is_editable(&self) -> bool {
        !self.selected_ids.is_empty()
            && self.selected_ids.iter().all(|id| {
                self.document
                    .by_id(id)
                    .and_then(|index| self.document.require_region_edit(index))
                    .is_ok()
            })
    }

    fn selected_editable_formula(&self) -> Option<usize> {
        let index = self.selected?;
        self.document.require_region_edit(index).ok()?;
        let edit = self.document.sheet.regions[index].visual.editor.as_ref()?;
        (!edit.native_symbolic_commands).then_some(index)
    }

    fn has_modal(&self) -> bool {
        self.reload_pending
            || self.editor.is_some()
            || self.table_editor.is_some()
            || self.region_search.is_some()
            || self.formula_catalog.is_some()
            || self.file_dialog.is_some()
            || self.page_dialog.is_some()
            || self.report_dialog.is_some()
            || self.area_dialog.is_some()
            || self.area_lock_dialog.is_some()
            || self.region_properties.is_some()
            || self
                .insertion
                .as_ref()
                .is_some_and(|insert| !matches!(insert.draft, DraftRegion::Formula { .. }))
    }

    fn reload_from_disk(&mut self, ctx: &egui::Context) {
        if self.document.path.is_none() || self.load.is_some() {
            return;
        }
        if self.has_draft() {
            self.error = Some("Завершите правку региона перед перезагрузкой.".into());
        } else if self.document.unsaved {
            self.reload_pending = true;
        } else {
            self.load_current_file(ctx);
        }
    }

    fn select(&mut self, index: usize) {
        self.caret = None;
        let id = self.document.sheet.regions[index].source_id.clone();
        self.selected_ids = vec![id];
        if self.selected == Some(index) {
            return;
        }
        self.selected = Some(index);
        self.entry = self
            .document
            .sheet
            .input_value(index)
            .map(|value| value.to_string())
            .unwrap_or_default();
        self.unit_entry = self
            .document
            .sheet
            .display_unit_label(index)
            .unwrap_or_default()
            .to_owned();
        self.refresh_details(index);
    }

    fn toggle_select(&mut self, index: usize) {
        self.caret = None;
        let id = self.document.sheet.regions[index].source_id.clone();
        if let Some(pos) = self
            .selected_ids
            .iter()
            .position(|existing| existing == &id)
        {
            self.selected_ids.remove(pos);
        } else {
            self.selected_ids.push(id);
        }
        self.sync_selection_from_ids();
    }

    fn sync_selection_from_ids(&mut self) {
        self.selected_ids
            .retain(|id| self.document.by_id(id).is_ok());
        self.selected = self
            .selected_ids
            .last()
            .and_then(|id| self.document.by_id(id).ok());
        if let Some(index) = self.selected {
            self.entry = self
                .document
                .sheet
                .input_value(index)
                .map(|value| value.to_string())
                .unwrap_or_default();
            self.unit_entry = self
                .document
                .sheet
                .display_unit_label(index)
                .unwrap_or_default()
                .to_owned();
            self.refresh_details(index);
        } else {
            self.entry.clear();
            self.unit_entry.clear();
            self.details.clear();
        }
    }

    fn is_selected_index(&self, index: usize) -> bool {
        let id = &self.document.sheet.regions[index].source_id;
        self.selected_ids.iter().any(|s| s == id)
    }

    fn record_undo(&mut self, snap: SheetSnapshot) {
        const MAX_HISTORY: usize = 64;
        if self.chart_zoom.is_some() && self.document.xml != snap.xml {
            self.chart_zoom = None;
        }
        if self.undo_stack.len() >= MAX_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(snap);
        self.redo_stack.clear();
    }

    fn undo(&mut self) {
        let Some(prev) = self.undo_stack.pop() else {
            return;
        };
        let current = self.document.snapshot();
        match self.document.restore(prev) {
            Ok(()) => {
                self.chart_zoom = None;
                self.redo_stack.push(current);
                self.sync_selection_from_ids();
                self.error = None;
                self.status = "Изменение отменено".into();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn redo(&mut self) {
        let Some(next) = self.redo_stack.pop() else {
            return;
        };
        let current = self.document.snapshot();
        match self.document.restore(next) {
            Ok(()) => {
                self.chart_zoom = None;
                self.undo_stack.push(current);
                self.sync_selection_from_ids();
                self.error = None;
                self.status = "Изменение возвращено".into();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn copy_selection(&self) -> Calc<(Vec<editing::ClipboardRegion>, String)> {
        let items = editing::copy_regions(&self.document.export()?, &self.selected_ids)?;
        if items.len() != self.selected_ids.len() {
            return Err("Не удалось скопировать все выбранные регионы".into());
        }
        let payload = editing::encode_region_clipboard(&items)?;
        Ok((items, payload))
    }

    fn remove_selected(&mut self, cut: bool, ctx: &egui::Context) {
        if self.selected_ids.is_empty() {
            return;
        }
        let ids = self.selected_ids.clone();
        let cut_items = if cut {
            match self.copy_selection() {
                Ok(data) => Some(data),
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            }
        } else {
            None
        };
        let snap = self.document.snapshot();
        match self.document.delete_regions(&ids) {
            Ok(()) => {
                self.record_undo(snap);
                self.selected = None;
                self.selected_ids.clear();
                self.entry.clear();
                self.details.clear();
                self.error = None;
                self.status = if let Some((items, payload)) = cut_items {
                    self.clipboard = items;
                    ctx.copy_text(payload);
                    format!("Вырезано регионов: {}", ids.len())
                } else {
                    format!("Удалено регионов: {}", ids.len())
                };
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn copy_selected(&mut self, ctx: &egui::Context) {
        if self.selected_ids.is_empty() {
            return;
        }
        match self.copy_selection() {
            Ok((items, payload)) => {
                let count = items.len();
                self.clipboard = items;
                ctx.copy_text(payload);
                self.error = None;
                self.status = format!("Скопировано регионов: {count}");
            }
            Err(error) => self.error = Some(error),
        }
    }

    #[cfg(test)]
    fn paste_clipboard(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let target = if let Some(caret) = self.caret {
            caret
        } else if let Some(first) = self.clipboard.first() {
            Pos2::new(first.old_left + 24., first.old_top + 24.)
        } else {
            self.position_for_insert()
        };
        self.paste_clipboard_at(target);
    }

    fn paste_clipboard_at(&mut self, target: Pos2) {
        if self.clipboard.is_empty() {
            return;
        }
        let before = self.document.snapshot();
        match self
            .document
            .paste_regions(&self.clipboard, target.x, target.y)
        {
            Ok(ids) => self.finish_region_paste(before, ids),
            Err(error) => self.error = Some(error),
        }
    }

    fn finish_region_paste(&mut self, before: SheetSnapshot, ids: Vec<String>) {
        let count = ids.len();
        self.record_undo(before);
        self.selected_ids = ids;
        self.sync_selection_from_ids();
        self.caret = None;
        self.error = None;
        self.status = format!("Вставлено регионов: {count}");
    }

    fn insert_pasted_region(&mut self, at: Pos2, region: editing::NewRegion<'_>) -> Calc<()> {
        let before = self.document.snapshot();
        let index = self.document.insert(at, region)?;
        self.finish_region_paste(
            before,
            vec![self.document.sheet.regions[index].source_id.clone()],
        );
        self.jump = Some(index);
        Ok(())
    }

    fn copy_area_to_clipboard(&mut self, ctx: &egui::Context, id: &str, cut: bool) {
        let result = (|| {
            let payload = editing::encode_area_clipboard(&self.document.export()?, id)?;
            if cut {
                let (xml, ids) = editing::cut_area(&self.document.xml, id)?;
                let candidate = self.document.rebuild_after_removing_regions(&xml, &ids)?;
                let before = self.document.snapshot();
                self.document = candidate;
                self.record_undo(before);
                self.sync_selection_from_ids();
                ctx.memory_mut(|memory| memory.surrender_focus(self.area_toggle_id(id)));
            }
            ctx.copy_text(payload);
            Ok::<_, String>(())
        })();
        match result {
            Ok(()) => {
                self.error = None;
                self.status = if cut {
                    "Область вырезана"
                } else {
                    "Область скопирована"
                }
                .into();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn paste_system_text(&mut self, text: &str, at: Pos2, mode: SheetPaste) -> Calc<()> {
        if text.trim().is_empty() {
            return Err("В буфере нет текста для вставки".into());
        }
        if mode == SheetPaste::Auto && text.lines().next() == Some(editing::AREA_CLIPBOARD_HEADER) {
            let (xml, _) = editing::paste_area_clipboard(&self.document.xml, text, at.x, at.y)?;
            let candidate = self.document.rebuild(&xml, None)?;
            let before = self.document.snapshot();
            self.document = candidate;
            self.record_undo(before);
            self.selected = None;
            self.selected_ids.clear();
            self.caret = None;
            self.error = None;
            self.status = "Область вставлена".into();
            return Ok(());
        }
        if mode == SheetPaste::Auto && text.lines().next() == Some(editing::REGION_CLIPBOARD_HEADER)
        {
            let regions = editing::decode_region_clipboard(text)?;
            let before = self.document.snapshot();
            let ids = self.document.paste_regions(&regions, at.x, at.y)?;
            self.finish_region_paste(before, ids);
            return Ok(());
        }
        let looks_tabular =
            text.contains('\t') || (text.lines().count() > 1 && text.contains([',', ';']));
        let table = if mode == SheetPaste::Table {
            Some(data_io::parse_csv(text)?)
        } else if mode == SheetPaste::Auto && looks_tabular {
            data_io::parse_csv(text).ok()
        } else {
            None
        };
        if let Some(table) = table {
            let name = std::iter::once("Data".to_owned())
                .chain((2..).map(|number| format!("Data{number}")))
                .find(|name| {
                    !self
                        .document
                        .sheet
                        .regions
                        .iter()
                        .any(|region| region.label == *name)
                })
                .expect("worksheet contains finitely many names");
            let formula = table.to_formula(&name)?;
            self.insert_pasted_region(at, editing::NewRegion::Formula(&formula))
        } else {
            self.insert_pasted_region(at, editing::NewRegion::Text(text))
        }
    }

    fn paste_system_clipboard(&mut self, at: Pos2, mode: SheetPaste) {
        let result = (|| {
            let mut clipboard = arboard::Clipboard::new().map_err(|error| error.to_string())?;
            if mode != SheetPaste::Image {
                match clipboard.get_text() {
                    Ok(text) if !text.trim().is_empty() => {
                        return self.paste_system_text(&text, at, mode)
                    }
                    Err(error) if mode != SheetPaste::Auto => return Err(error.to_string()),
                    _ => {}
                }
                if mode != SheetPaste::Auto {
                    return Err("В буфере нет текста для вставки".into());
                }
            }
            let image = clipboard.get_image().map_err(|error| error.to_string())?;
            let spec = clipboard_image_spec(image)?;
            self.insert_pasted_region(at, editing::NewRegion::Image(&spec))
        })();
        if let Err(error) = result {
            self.error = Some(format!(
                "Не удалось вставить из системного буфера · {error}"
            ));
        }
    }

    fn special_paste_menu(&mut self, ui: &mut egui::Ui, at: Pos2) {
        for (label, mode) in [
            ("Текст", SheetPaste::Text),
            ("Таблица CSV/TSV", SheetPaste::Table),
            ("Изображение", SheetPaste::Image),
        ] {
            if ui.button(label).clicked() {
                self.paste_system_clipboard(at, mode);
                ui.close();
            }
        }
        if ui
            .add_enabled(
                !self.clipboard.is_empty(),
                egui::Button::new("Регионы из буфера листа"),
            )
            .clicked()
        {
            self.paste_clipboard_at(at);
            ui.close();
        }
    }

    fn route_area_clipboard(&mut self, ctx: &egui::Context) -> bool {
        let Some(id) = self.focused_area(ctx).map(|area| area.id.clone()) else {
            return false;
        };
        let cut = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Copy => Some(false),
                egui::Event::Cut => Some(true),
                _ => None,
            })
        });
        if let Some(cut) = cut {
            self.copy_area_to_clipboard(ctx, &id, cut);
        }
        cut.is_some()
    }

    fn route_sheet_clipboard(&mut self, ctx: &egui::Context) -> bool {
        let event = ctx.input(|input| {
            input
                .events
                .iter()
                .find(|event| {
                    matches!(
                        event,
                        egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)
                    )
                })
                .cloned()
        });
        match event {
            Some(egui::Event::Copy) => self.copy_selected(ctx),
            Some(egui::Event::Cut) => self.remove_selected(true, ctx),
            Some(egui::Event::Paste(text)) => {
                let at = self.position_for_insert();
                if let Err(error) = self.paste_system_text(&text, at, SheetPaste::Auto) {
                    self.error = Some(error);
                }
            }
            _ => return false,
        }
        true
    }

    fn route_sheet_history(&mut self, ctx: &egui::Context) -> bool {
        let redo = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key {
                    key: Key::Z,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.ctrl => Some(modifiers.shift),
                egui::Event::Key {
                    key: Key::Y,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.ctrl => Some(true),
                _ => None,
            })
        });
        match redo {
            Some(false) => self.undo(),
            Some(true) => self.redo(),
            None => return false,
        }
        true
    }

    fn select_all_regions(&mut self) {
        self.selected_ids = self
            .region_search_results("")
            .into_iter()
            .map(|index| self.document.sheet.regions[index].source_id.clone())
            .collect();
        if !self.selected_ids.is_empty() {
            self.caret = None;
        }
        self.sync_selection_from_ids();
    }

    fn move_selected_to(&mut self, moves: &[(String, f32, f32)]) {
        if moves.is_empty() {
            return;
        }
        let snap = self.document.snapshot();
        match self.document.move_regions(moves) {
            Ok(()) => {
                self.record_undo(snap);
                self.sync_selection_from_ids();
                self.error = None;
                self.status = format!("Перемещено регионов: {}", moves.len());
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn shift_sheet_row(&mut self, top: f32, insert: bool) {
        let change = editing::shift_sheet_rows(&self.document.xml, top, SHEET_ROW_HEIGHT, insert)
            .and_then(|xml| {
                if xml == self.document.xml {
                    return Ok(None);
                }
                self.document.rebuild(&xml, None).map(Some)
            });
        match change {
            Ok(Some(candidate)) => {
                let before = self.document.snapshot();
                self.document = candidate;
                self.record_undo(before);
                self.sync_selection_from_ids();
                self.error = None;
                self.status = if insert {
                    "Добавлена строка листа"
                } else {
                    "Удалена пустая строка"
                }
                .into();
            }
            Ok(None) => {
                self.error = None;
                self.status = "Ниже строки нет регионов или границ областей".into();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn separate_selected_overlaps(&mut self) {
        if self.selected_ids.len() < 2 {
            return;
        }
        const GAP: f32 = 8.;
        let (mut moving, mut occupied): (Vec<_>, Vec<_>) = self
            .document
            .sheet
            .regions
            .iter()
            .filter(|region| !region.imported && !region.is_page_break())
            .map(|region| {
                let v = &region.visual;
                let rect =
                    Rect::from_min_size(Pos2::new(v.left, v.top), vec2(v.width, v.height.max(23.)));
                (&region.source_id, rect)
            })
            .partition(|(id, _)| self.selected_ids.contains(id));
        moving.sort_by(|(_, a), (_, b)| {
            a.top()
                .total_cmp(&b.top())
                .then_with(|| a.left().total_cmp(&b.left()))
        });
        let mut moves = Vec::new();
        for (id, original) in moving {
            let mut rect = original;
            loop {
                let next = occupied
                    .iter()
                    .map(|(_, rect)| rect)
                    .filter(|other| other.intersect(rect).is_positive())
                    .map(|other| other.bottom() + GAP)
                    .max_by(f32::total_cmp);
                let Some(top) = next else { break };
                if top > editing::MAX_REGION_COORDINATE {
                    self.error = Some("Недостаточно места ниже выделенных регионов".into());
                    return;
                }
                rect = rect.translate(vec2(0., top - rect.top()));
            }
            if rect != original {
                moves.push((id.clone(), rect.left(), rect.top()));
            }
            occupied.push((id, rect));
        }
        if moves.is_empty() {
            self.error = None;
            self.status = "Выделенные регионы не перекрываются".into();
        } else {
            self.move_selected_to(&moves);
        }
    }

    fn resize_selected_region(&mut self, id: &str, size: egui::Vec2) {
        let changed = editing::resize_region(&self.document.xml, id, size.x, size.y)
            .and_then(|xml| self.document.rebuild(&xml, None));
        match changed {
            Ok(candidate) => {
                let before = self.document.snapshot();
                self.document = candidate;
                self.record_undo(before);
                self.sync_selection_from_ids();
                self.error = None;
                self.status = "Размер региона изменён".into();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn region_search_results(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        self.document
            .sheet
            .regions
            .iter()
            .enumerate()
            .filter_map(|(index, region)| {
                let top = region.visual.top;
                let hidden = self
                    .document
                    .areas
                    .iter()
                    .any(|area| area.collapsed && top >= area.top && top <= area.bottom);
                if region.imported || hidden {
                    return None;
                }
                let matches = if let Some(id) = query.strip_prefix('#') {
                    region.source_id.eq_ignore_ascii_case(id.trim())
                } else {
                    query.is_empty()
                        || region.label.to_lowercase().contains(&query)
                        || region.visual.properties.tag.to_lowercase().contains(&query)
                        || region.visual.formula.to_lowercase().contains(&query)
                        || region
                            .text
                            .as_ref()
                            .is_some_and(|text| text.to_lowercase().contains(&query))
                };
                matches.then_some(index)
            })
            .collect()
    }

    fn replace_visible_text(&mut self, query: &str, replacement: &str, all: bool) -> Calc<usize> {
        if query.is_empty() || query == replacement {
            return Ok(0);
        }
        let mut xml = self.document.xml.clone();
        let mut count = 0;
        for index in self.region_search_results("") {
            let region = &self.document.sheet.regions[index];
            if self.document.require_region_edit(index).is_err() {
                continue;
            }
            let Some(text) = region.text.as_deref().filter(|text| text.contains(query)) else {
                continue;
            };
            if region.visual.graphical || region.is_page_break() || region.label == "Ссылка" {
                continue;
            }
            if region.visual.rich_text.is_none() && region.visual.text_format.is_none() {
                continue;
            }
            let limit = if all { usize::MAX } else { 1 };
            let matches = text.match_indices(query).take(limit).count();
            let retained = text.len() - matches * query.len();
            if retained.saturating_add(matches.saturating_mul(replacement.len())) > 24_000 {
                return Err("После замены текст региона превышает 24 000 байт".into());
            }
            let id = &region.source_id;
            let style = editing::TextStyle::from_heading_level(region.visual.heading);
            if let Some(mut rich) = region.visual.rich_text.clone() {
                count += rich.replace_matches(query, replacement, all);
                xml = editing::replace_rich_text_region(&xml, id, &rich, style)?;
            } else {
                count += matches;
                xml = editing::replace_text_region(
                    &xml,
                    id,
                    &text.replacen(query, replacement, limit),
                    style,
                )?;
            }
            if !all {
                break;
            }
        }
        if count > 0 {
            let candidate = self.document.rebuild(&xml, None)?;
            let before = self.document.snapshot();
            self.document = candidate;
            self.record_undo(before);
            self.sync_selection_from_ids();
            self.error = None;
            self.status = format!("Заменено совпадений: {count}");
        }
        Ok(count)
    }

    fn open_sheet_search(&mut self, mode: SheetSearchMode) {
        if self.insertion.is_none() {
            self.region_search = Some(RegionSearch {
                mode,
                ..RegionSearch::default()
            });
        }
    }

    fn region_search_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut search) = self.region_search.take() else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("find_region")).show(ctx, |ui| {
            ui.set_width(390.);
            if matches!(search.mode, SheetSearchMode::CalculationTrace) {
                ui.heading("Журнал пересчёта");
                let Some(trace) = self.current_calculation_trace() else {
                    ui.label("Включите режим отладки и нажмите Ctrl+F9 для записи пересчёта.");
                    if ui.button("Закрыть").clicked() {
                        ui.close();
                    }
                    return None;
                };
                let total = self
                    .document
                    .sheet
                    .regions
                    .iter()
                    .filter(|region| region.has_calculation())
                    .count();
                ui.label(format!(
                    "Обработано {} из {total} регионов · {:.2} мс вместе с графиками",
                    trace.steps.len(),
                    trace.duration.as_secs_f64() * 1e3
                ));
                let mut selected = None;
                egui::ScrollArea::vertical().max_height(280.).show_rows(
                    ui,
                    24.,
                    trace.steps.len(),
                    |ui, rows| {
                        for row in rows {
                            let step = &trace.steps[row];
                            let region = &self.document.sheet.regions[step.index];
                            let status = if step.failed {
                                "ошибка"
                            } else {
                                "готово"
                            };
                            let label = format!(
                                "#{} · {} · {status} · {:.3} мс",
                                region.source_id,
                                region.label,
                                step.duration.as_secs_f64() * 1e3
                            );
                            if region.imported {
                                ui.label(format!("{label} · подключённый лист"));
                            } else if ui
                                .add(egui::Button::new(&label).truncate())
                                .on_hover_text(&label)
                                .clicked()
                            {
                                selected = Some(step.index);
                            }
                        }
                    },
                );
                return selected.map(SheetSearchAction::ShowDefinition);
            }
            if matches!(search.mode, SheetSearchMode::Redefinitions) {
                ui.heading("Переопределения");
                ui.label("Формулы используют определение, доступное в их порядке вычисления.");
                let sheet = &self.document.sheet;
                let warnings = sheet.redefinitions();
                let mut selected = None;
                egui::ScrollArea::vertical().max_height(280.).show_rows(
                    ui,
                    26.,
                    warnings.len(),
                    |ui, rows| {
                        for row in rows {
                            let (current, previous) = warnings[row];
                            let region = &sheet.regions[current];
                            let prior = &sheet.regions[previous];
                            let location = if prior.imported {
                                " в подключённом листе"
                            } else {
                                ""
                            };
                            let label = format!(
                                "{} · #{} заменяет #{}{location}",
                                region.label, region.source_id, prior.source_id,
                            );
                            ui.horizontal(|ui| {
                                if !prior.imported && ui.small_button("Предыдущее").clicked()
                                {
                                    selected = Some(previous);
                                }
                                if ui
                                    .add(egui::Button::new(&label).truncate())
                                    .on_hover_text(&label)
                                    .clicked()
                                {
                                    selected = Some(current);
                                }
                            });
                        }
                    },
                );
                return selected.map(SheetSearchAction::ShowDefinition);
            }
            if matches!(search.mode, SheetSearchMode::CalculationErrors) {
                ui.heading("Ошибки формул");
                let sheet = &self.document.sheet;
                let errors: Vec<_> = sheet
                    .regions
                    .iter()
                    .enumerate()
                    .filter(|(index, region)| {
                        !region.imported
                            && !region.calculation_disabled()
                            && sheet.calculation_error(*index).is_some()
                    })
                    .map(|(index, _)| index)
                    .collect();
                let mut selected = None;
                egui::ScrollArea::vertical().max_height(280.).show_rows(
                    ui,
                    24.,
                    errors.len(),
                    |ui, rows| {
                        for row in rows {
                            let index = errors[row];
                            let region = &sheet.regions[index];
                            let (origin, reason) = sheet.calculation_error_origin(index).unwrap();
                            let source = &sheet.regions[origin];
                            let description = if origin == index {
                                reason.to_owned()
                            } else if let Some(path) = &source.source_path {
                                format!(
                                    "{} · #{} · {reason}",
                                    path.file_name()
                                        .unwrap_or(path.as_os_str())
                                        .to_string_lossy(),
                                    source.source_id
                                )
                            } else {
                                format!("Причина в #{} · {reason}", source.source_id)
                            };
                            let label =
                                format!("#{} · {} · {description}", region.source_id, region.label);
                            if ui
                                .add(egui::Button::new(&label).truncate())
                                .on_hover_text(&label)
                                .clicked()
                            {
                                selected = Some(index);
                            }
                        }
                    },
                );
                if errors.is_empty() {
                    ui.label("Ошибок формул нет");
                }
                return selected.map(SheetSearchAction::ShowCalculationError);
            }
            if matches!(search.mode, SheetSearchMode::PageBreaks) {
                ui.heading("Разрывы и страницы");
                let pages = self.document.print_pages();
                let first = self.document.page_settings.first_page;
                let mut action = None;
                egui::ScrollArea::vertical().max_height(280.).show_rows(
                    ui,
                    26.,
                    pages.len(),
                    |ui, rows| {
                        for row in rows {
                            let page = &pages[row];
                            ui.horizontal(|ui| {
                                if ui.button(format!("Страница {}", first + row)).clicked()
                                {
                                    action = Some(SheetSearchAction::Page(page.top_y));
                                }
                                if let Some(index) = page.break_region {
                                    if ui.button("Ручной разрыв").clicked() {
                                        action = Some(SheetSearchAction::ShowDefinition(index));
                                    }
                                    if ui
                                        .add_enabled(
                                            self.document.require_region_edit(index).is_ok(),
                                            egui::Button::new("Удалить разрыв"),
                                        )
                                        .clicked()
                                    {
                                        action = Some(SheetSearchAction::RemovePageBreak(index));
                                    }
                                } else if row + 1 < pages.len() {
                                    ui.label("Автоматический разрыв");
                                }
                            });
                        }
                    },
                );
                return action;
            }
            if let SheetSearchMode::Page(number) = &mut search.mode {
                ui.heading("Перейти на страницу");
                let pages = self.document.print_pages();
                let first = self.document.page_settings.first_page;
                let bounds = first..=(first + pages.len() - 1);
                ui.add(egui::DragValue::new(number).range(bounds.clone()));
                return ui
                    .button("Перейти")
                    .clicked()
                    .then(|| *number)
                    .filter(|number| bounds.contains(number))
                    .map(|number| SheetSearchAction::Page(pages[number - first].top_y));
            }
            let replacing = matches!(search.mode, SheetSearchMode::Replace(_));
            ui.heading(if replacing {
                "Заменить текст"
            } else {
                "Найти регион"
            });
            let field = ui.add(
                TextEdit::singleline(&mut search.query)
                    .hint_text(if replacing {
                        "Текст с учётом регистра"
                    } else {
                        "Формула, текст, тег или #ID"
                    })
                    .desired_width(f32::INFINITY),
            );
            if !search.focused {
                field.request_focus();
                search.focused = true;
            }
            if let SheetSearchMode::Replace(replacement) = &mut search.mode {
                ui.add(
                    TextEdit::singleline(replacement)
                        .hint_text("Заменить на")
                        .desired_width(f32::INFINITY),
                );
                let enabled = !search.query.is_empty();
                let action = ui
                    .horizontal(|ui| {
                        if ui
                            .add_enabled(enabled, egui::Button::new("Заменить первое"))
                            .clicked()
                        {
                            Some(SheetSearchAction::Replace(false))
                        } else if ui
                            .add_enabled(enabled, egui::Button::new("Заменить все"))
                            .clicked()
                        {
                            Some(SheetSearchAction::Replace(true))
                        } else {
                            None
                        }
                    })
                    .inner;
                if let Some(feedback) = &search.feedback {
                    ui.label(feedback);
                }
                return action;
            }
            let results = self.region_search_results(&search.query);
            if results.is_empty() {
                ui.label("Совпадений среди видимых регионов нет");
            }
            let mut target = None;
            egui::ScrollArea::vertical().max_height(260.).show_rows(
                ui,
                24.,
                results.len(),
                |ui, rows| {
                    for row in rows {
                        let index = results[row];
                        let region = &self.document.sheet.regions[index];
                        let preview = region
                            .text
                            .as_deref()
                            .filter(|text| !text.trim().is_empty())
                            .or_else(|| {
                                (!region.visual.formula.is_empty())
                                    .then_some(region.visual.formula.as_str())
                            })
                            .unwrap_or(&region.label);
                        let preview = preview.split_whitespace().collect::<Vec<_>>().join(" ");
                        if ui
                            .add(
                                egui::Button::new(format!("#{}  {preview}", region.source_id))
                                    .truncate(),
                            )
                            .clicked()
                        {
                            target = Some(index);
                        }
                    }
                },
            );
            if (field.has_focus() || field.lost_focus())
                && ui.input(|input| input.key_pressed(Key::Enter))
            {
                target = results.first().copied();
            }
            target.map(SheetSearchAction::Select)
        });
        match response.inner {
            Some(SheetSearchAction::Select(index)) => {
                self.select(index);
                self.jump = Some(index);
                ctx.request_repaint();
            }
            Some(SheetSearchAction::ShowCalculationError(index)) => {
                self.show_calculation_error(index);
                ctx.request_repaint();
            }
            Some(SheetSearchAction::ShowDefinition(index)) => {
                let id = self.document.sheet.regions[index].source_id.clone();
                if let Err(error) = self.follow_region_link(&id) {
                    self.error = Some(error);
                }
                ctx.request_repaint();
            }
            Some(SheetSearchAction::Page(top)) => {
                self.jump = None;
                self.jump_page = Some(top);
                ctx.request_repaint();
            }
            Some(SheetSearchAction::RemovePageBreak(index)) => {
                self.remove_page_break(index);
                self.region_search = Some(search);
                ctx.request_repaint();
            }
            Some(SheetSearchAction::Replace(all)) => {
                if let SheetSearchMode::Replace(replacement) = &search.mode {
                    search.feedback = Some(
                        match self.replace_visible_text(&search.query, replacement, all) {
                            Ok(count) => format!("Заменено совпадений: {count}"),
                            Err(error) => error,
                        },
                    );
                }
                self.region_search = Some(search);
            }
            None if !response.should_close() => self.region_search = Some(search),
            None => {}
        }
    }

    fn align_selected(&mut self, by_top: bool) {
        if self.selected_ids.len() < 2 {
            return;
        }
        let regions: Vec<_> = self
            .selected_ids
            .iter()
            .filter_map(|id| {
                let index = self.document.by_id(id).ok()?;
                Some((id, &self.document.sheet.regions[index].visual))
            })
            .collect();
        let edge = regions
            .iter()
            .map(|(_, v)| if by_top { v.top } else { v.left })
            .fold(f32::INFINITY, f32::min);
        let moves: Vec<_> = regions
            .into_iter()
            .filter_map(|(id, visual)| {
                let (left, top) = if by_top {
                    (visual.left, edge)
                } else {
                    (edge, visual.top)
                };
                ((left, top) != (visual.left, visual.top)).then(|| (id.clone(), left, top))
            })
            .collect();
        self.move_selected_to(&moves);
    }

    fn refresh_details(&mut self, index: usize) {
        let region = &self.document.sheet.regions[index];
        self.details = if let Some(plot) = self.document.plots.get(&index) {
            plot.curves
                .as_ref()
                .map(|_| plot.spec.title())
                .unwrap_or_else(|error| error.clone())
        } else if let Some(plot3d) = self.document.plots3d.get(&index) {
            plot3d
                .grid
                .as_ref()
                .map(|_| plot3d.spec.title())
                .unwrap_or_else(|error| error.clone())
        } else if let Some(text) = &region.text {
            text.clone()
        } else if region.calculation_disabled() {
            "Вычисление отключено".into()
        } else if self.document.sheet.calculation_pending(index) {
            CALCULATION_PENDING.into()
        } else if region.visual.function {
            String::new()
        } else {
            self.document
                .sheet
                .details_with_precision(index, self.document.precision)
                .unwrap_or_else(|error| error)
        };
        const MAX_DETAILS: usize = 24_000;
        if let Some((position, _)) = self.details.char_indices().nth(MAX_DETAILS) {
            self.details.truncate(position);
            self.details.push_str("\n…");
        }
    }

    fn position_for_insert(&self) -> Pos2 {
        self.caret.unwrap_or_else(|| {
            let bottom = self
                .document
                .sheet
                .regions
                .iter()
                .filter(|r| !r.imported)
                .map(|r| r.visual.top + r.visual.height)
                .fold(0., f32::max);
            Pos2::new(12., bottom + 12.)
        })
    }

    fn start_insert(&mut self, mut draft: DraftRegion) {
        if self.insertion.is_some() {
            return;
        }
        if let DraftRegion::Chart(chart) = &mut draft {
            if let Some(options) = &self.document.chart_defaults {
                chart.set_format(options);
            }
        }
        self.insertion = Some(Insertion {
            at: self.position_for_insert(),
            draft,
            error: None,
            focus: true,
            replace_chart: None,
            replace_formula: None,
        });
    }

    fn route_sheet_typing(&mut self, ctx: &egui::Context) {
        if self.caret.is_none()
            || self.insertion.is_some()
            || ctx.wants_keyboard_input()
            || self.tool_search.is_blocking_sheet(ctx)
            || egui::Popup::is_id_open(ctx, self.sheet_menu_id())
        {
            return;
        }
        let typed = ctx.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Text(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect::<String>()
        });
        if !typed.trim().is_empty() {
            self.start_insert(formula_draft(typed));
        }
    }

    fn can_edit_region(&mut self, index: usize) -> bool {
        if let Err(error) = self.document.require_region_edit(index) {
            self.error = Some(error);
            return false;
        }
        true
    }

    fn edit_text(&mut self, index: usize) {
        if !self.can_edit_region(index) {
            return;
        }
        let Some(region) = self.document.sheet.regions.get(index) else {
            return;
        };
        let Some(body) = &region.text else {
            return;
        };
        if region.visual.graphical || region.is_page_break() || region.label == "Ссылка" {
            return;
        }
        let style = editing::TextStyle::from_heading_level(region.visual.heading);
        self.insertion = Some(Insertion {
            at: self.position_for_insert(),
            draft: DraftRegion::Text {
                body: body.clone(),
                style,
                replace_region: Some(index),
                rich: region.visual.rich_text.clone().or_else(|| {
                    region
                        .visual
                        .text_format
                        .map(|format| StyledText::with_style(body, style, format))
                }),
                rich_active: region.visual.rich_text.is_some(),
                selection: None,
                link_input: None,
                spellcheck: Box::default(),
            },
            error: None,
            focus: true,
            replace_chart: None,
            replace_formula: None,
        });
    }

    fn import_rtf(&mut self, path: &Path) -> Calc<()> {
        let rich = list_rs::rich_text::import_rtf_file(path)?;
        self.start_insert(DraftRegion::Text {
            body: rich.body.clone(),
            style: editing::TextStyle::Normal,
            replace_region: None,
            rich: Some(rich),
            rich_active: true,
            selection: None,
            link_input: None,
            spellcheck: Box::default(),
        });
        self.error = None;
        Ok(())
    }

    fn import_rtf_picker(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Форматированный текст RTF", &["rtf"])
            .pick_file()
        {
            if let Err(error) = self.import_rtf(&path) {
                self.error = Some(error);
            }
        }
    }

    fn insert_page_break(&mut self) {
        let before = self.document.snapshot();
        let at = self.position_for_insert();
        match self.document.insert(at, editing::NewRegion::PageBreak) {
            Ok(index) => {
                self.record_undo(before);
                self.select(index);
                self.jump = Some(index);
                self.error = None;
                self.status = "Добавлен разрыв страницы".into();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn remove_page_break(&mut self, index: usize) {
        let id = &self.document.sheet.regions[index].source_id;
        match editing::delete_page_break(&self.document.xml, id)
            .and_then(|xml| self.document.rebuild(&xml, None))
        {
            Ok(candidate) => {
                let before = self.document.snapshot();
                self.document = candidate;
                self.record_undo(before);
                self.sync_selection_from_ids();
                self.error = None;
                self.status = "Разрыв страницы удалён".into();
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn open_report_export(&mut self, format: ReportFormat, ctx: &egui::Context) {
        if !self.calculations_ready_for_export() {
            return;
        }
        let first = self.document.page_settings.first_page;
        let count = self.document.print_pages().len();
        if count == 1 && !matches!(format, ReportFormat::Print) {
            self.dispatch_report(format, None, ctx);
            return;
        }
        self.report_dialog = Some(ReportDialog {
            format,
            selected_pages: false,
            first,
            last: first + count - 1,
        });
    }

    fn report_export_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.report_dialog.take() else {
            return;
        };
        let first = self.document.page_settings.first_page;
        let count = self.document.print_pages().len();
        let last = first + count - 1;
        let response = egui::Modal::new(egui::Id::new("report_export")).show(ctx, |ui| {
            ui.heading(match dialog.format {
                ReportFormat::Html => "Страницы для HTML и печати",
                ReportFormat::Pdf => "Страницы для PDF",
                ReportFormat::Rtf => "Страницы для RTF",
                ReportFormat::Print => "Печать отчёта",
            });
            if matches!(dialog.format, ReportFormat::Print) {
                ui.label("Принтер и количество копий выбираются в открывшемся окне печати.");
            }
            if count > 1 {
                ui.radio_value(&mut dialog.selected_pages, false, "Все страницы");
                ui.radio_value(&mut dialog.selected_pages, true, "Диапазон страниц");
            }
            ui.add_enabled_ui(dialog.selected_pages, |ui| {
                ui.horizontal(|ui| {
                    ui.label("С");
                    ui.add(egui::DragValue::new(&mut dialog.first).range(first..=last));
                    ui.label("по");
                    ui.add(egui::DragValue::new(&mut dialog.last).range(first..=last));
                });
            });
            let valid = !dialog.selected_pages
                || report::printed_page_range(first, count, dialog.first, dialog.last).is_ok();
            ui.horizontal(|ui| {
                (
                    ui.add_enabled(
                        valid,
                        egui::Button::new(if matches!(dialog.format, ReportFormat::Print) {
                            "Открыть печать…"
                        } else {
                            "Продолжить…"
                        }),
                    )
                    .clicked(),
                    ui.button("Отмена").clicked(),
                )
            })
            .inner
        });
        if response.inner.0 {
            let range = dialog
                .selected_pages
                .then(|| report::printed_page_range(first, count, dialog.first, dialog.last))
                .transpose();
            match range {
                Ok(range) => self.dispatch_report(dialog.format, range, ctx),
                Err(error) => self.error = Some(error),
            }
        } else if !response.inner.1 && !response.should_close() {
            self.report_dialog = Some(dialog);
        }
    }

    fn dispatch_report(
        &mut self,
        format: ReportFormat,
        range: Option<std::ops::RangeInclusive<usize>>,
        ctx: &egui::Context,
    ) {
        if matches!(format, ReportFormat::Print) {
            match report::open_print_dialog(&self.document.build_report_range(range, false)) {
                Ok(()) => {
                    self.error = None;
                    self.status = "Отчёт передан в окно печати".into();
                }
                Err(error) => self.error = Some(error),
            }
            return;
        }
        let stem = self.document.name.trim();
        let file_stem = if stem.is_empty() { "Отчёт" } else { stem };
        let (filter, extension, default_name) = match format {
            ReportFormat::Html => (
                "Отчёт HTML (печать / PDF)",
                "html",
                format!("{file_stem}_отчёт.html"),
            ),
            ReportFormat::Pdf => ("Документ PDF", "pdf", format!("{file_stem}.pdf")),
            ReportFormat::Rtf => ("Документ RTF", "rtf", format!("{file_stem}.rtf")),
            ReportFormat::Print => unreachable!(),
        };
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter(filter, &[extension])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(extension);
        }
        if matches!(format, ReportFormat::Html | ReportFormat::Rtf) {
            let contents = self
                .document
                .build_report_range(range, matches!(format, ReportFormat::Rtf));
            match report::write_report(&path, &contents) {
                Ok(()) => {
                    self.error = None;
                    self.status = format!("Отчёт сохранён · {}", file_name(&path));
                }
                Err(error) => self.error = Some(error),
            }
            return;
        }
        let html = self.document.build_report_range(range, false);
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = report::export_pdf_via_browser(&html, &path).map(|()| path);
            let _ = sender.send(result);
            ctx.request_repaint();
        });
        self.pdf_export = Some(receiver);
        self.error = None;
        self.status = "Экспорт PDF…".into();
    }

    fn open_file_properties(&mut self) {
        match editing::FileProperties::read(&self.document.xml) {
            Ok(fields) => {
                self.file_dialog = Some(FilePropertiesDialog {
                    fields,
                    focus_title: true,
                    error: None,
                })
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_file_properties(&mut self, properties: &editing::FileProperties) -> Calc<()> {
        let xml = properties.write(&self.document.xml)?;
        if xml == self.document.xml {
            return Ok(());
        }
        // Editing metadata shifts byte ranges used for later formula and input edits.
        let mut candidate = self.document.rebuild(&xml, None)?;
        candidate.formula_changed = self.document.formula_changed;
        self.record_undo(self.document.snapshot());
        self.document = candidate;
        self.error = None;
        self.status = "Свойства изменены. Сохраните копию листа (Ctrl+S)".into();
        Ok(())
    }

    fn file_properties_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.file_dialog.take() else {
            return;
        };
        let response =
            egui::Modal::new(egui::Id::new(("file_properties", self.generation))).show(ctx, |ui| {
                ui.set_width(470.);
                ui.heading("Свойства файла");
                let path = self
                    .document
                    .path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| format!("{} · без файла", self.document.name));
                let name = self
                    .document
                    .path
                    .as_deref()
                    .map(file_name)
                    .unwrap_or_else(|| path.clone());
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(&path);
                let first = self.document.page_settings.first_page;
                let pages = self.document.print_pages().len();
                ui.label(format!(
                    "Страницы {}–{}   ·   Формул {}",
                    first,
                    first + pages.saturating_sub(1),
                    self.document.formulas
                ));
                ui.separator();
                let fields = &mut dialog.fields;
                let label = |ui: &mut egui::Ui, caption| {
                    ui.add_sized([116., 22.], egui::Label::new(caption).halign(Align::Min));
                };
                for (caption, value) in [
                    ("Название", &mut fields.title),
                    ("Автор", &mut fields.author),
                    ("Организация", &mut fields.company),
                    ("Ключевые слова", &mut fields.keywords),
                ] {
                    ui.horizontal(|ui| {
                        label(ui, caption);
                        let input =
                            ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY));
                        if std::mem::take(&mut dialog.focus_title) {
                            input.request_focus();
                        }
                    });
                }
                ui.horizontal_top(|ui| {
                    label(ui, "Описание");
                    egui::ScrollArea::vertical().max_height(90.).show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(&mut fields.description)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                        );
                    });
                });
                if let Some(message) = &dialog.error {
                    ui.label(RichText::new(message).color(ERROR_DARK));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    (
                        ui.button("Применить").clicked(),
                        ui.button("Отмена").clicked(),
                    )
                })
                .inner
            });
        if response.inner.0 {
            match self.apply_file_properties(&dialog.fields) {
                Ok(()) => return,
                Err(error) => dialog.error = Some(error),
            }
        } else if response.inner.1 || response.should_close() {
            return;
        }
        self.file_dialog = Some(dialog);
    }

    fn page_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut settings) = self.page_dialog.take() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("page_setup")).show(ctx, |ui| {
            ui.set_width(420.);
            ui.heading("Параметры страницы и колонтитулы");
            ui.menu_button("Шаблоны страницы", |ui| {
                for template in editing::PageTemplate::ALL {
                    if ui.button(template.name()).clicked() {
                        template.apply(&mut settings);
                        ui.close();
                    }
                }
            });
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.label("Верхний колонтитул:");
                ui.add(
                    TextEdit::singleline(&mut settings.header)
                        .desired_width(240.)
                        .hint_text("По умолчанию — название листа"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Нижний колонтитул:");
                ui.add(
                    TextEdit::singleline(&mut settings.footer)
                        .desired_width(240.)
                        .hint_text("Например: Инженерный расчёт"),
                );
            });
            ui.checkbox(&mut settings.show_page_numbers, "Показывать номера страниц");
            ui.horizontal(|ui| {
                ui.label("Начать нумерацию с");
                ui.add(egui::DragValue::new(&mut settings.first_page).range(1..=9999));
            });
            ui.label("Поля колонтитулов: {title} — лист, {page} — номер, {pages} — всего страниц.");
            ui.separator();
            let mut use_paper = settings.paper.is_some();
            if ui
                .checkbox(&mut use_paper, "Разбивать лист по размеру бумаги")
                .changed()
            {
                settings.paper = use_paper.then(editing::PaperLayout::default);
            }
            if let Some(paper) = &mut settings.paper {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("paper_size")
                        .selected_text(paper.size.name())
                        .show_ui(ui, |ui| {
                            for size in [editing::PaperSize::A4, editing::PaperSize::Letter] {
                                ui.selectable_value(&mut paper.size, size, size.name());
                            }
                        });
                    ui.selectable_value(&mut paper.landscape, false, "Книжная");
                    ui.selectable_value(&mut paper.landscape, true, "Альбомная");
                });
                egui::Grid::new("paper_margins")
                    .num_columns(2)
                    .show(ui, |ui| {
                        for (label, value) in [
                            ("Сверху", &mut paper.top),
                            ("Справа", &mut paper.right),
                            ("Снизу", &mut paper.bottom),
                            ("Слева", &mut paper.left),
                        ] {
                            ui.label(label);
                            ui.add(
                                egui::DragValue::new(value)
                                    .range(0.0..=45.0)
                                    .speed(0.5)
                                    .suffix(" мм"),
                            );
                            ui.end_row();
                        }
                    });
            } else {
                ui.horizontal(|ui| {
                    ui.label("Высота разбиения");
                    ui.add(
                        egui::DragValue::new(&mut settings.page_height)
                            .range(300.0..=2400.0)
                            .speed(10.0)
                            .suffix(" ед."),
                    );
                });
            }
            ui.add_space(8.);
            ui.horizontal(|ui| {
                apply = ui.button("Применить").clicked();
                cancel = ui.button("Отмена").clicked();
            });
        });
        if apply {
            let before = self.document.snapshot();
            match self.document.set_page_settings(&settings) {
                Ok(()) => {
                    self.record_undo(before);
                    self.error = None;
                    self.status = "Параметры страницы сохранены".into();
                    ctx.request_repaint();
                    return;
                }
                Err(error) => self.error = Some(error),
            }
        } else if cancel || response.should_close() {
            return;
        }
        self.page_dialog = Some(settings);
    }

    fn edit_plot3d(&mut self, index: usize) {
        if !self.can_edit_region(index) {
            return;
        }
        if let Some(graph) = self.document.plots3d.get(&index) {
            self.insertion = Some(Insertion {
                at: self.position_for_insert(),
                draft: DraftRegion::Plot3d(Box::new(plot3d_view::Draft3d::from_spec(&graph.spec))),
                error: None,
                focus: false,
                replace_chart: Some(index),
                replace_formula: None,
            });
        }
    }

    fn insert_image_from_picker(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Изображение", &["png", "bmp", "jpg", "jpeg"])
            .pick_file()
        else {
            return;
        };
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.error = Some(format!("Не удалось прочитать файл: {e}"));
                return;
            }
        };
        if bytes.len() > 4 * 1024 * 1024 {
            self.error = Some("Размер изображения превышает 4 МБ".into());
            return;
        }
        let spec = match image_spec_from_file_bytes(&bytes, &path) {
            Ok(spec) => spec,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let before = self.document.snapshot();
        let at = self.position_for_insert();
        match self.document.insert(at, editing::NewRegion::Image(&spec)) {
            Ok(index) => {
                self.record_undo(before);
                self.select(index);
                self.jump = Some(index);
                self.error = None;
                self.status = format!("Вставлено изображение · {}", spec.name);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn area_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.area_dialog.take() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("area_dialog")).show(ctx, |ui| {
            ui.set_width(380.);
            ui.heading(if dlg.id.is_some() {
                "Свойства области"
            } else {
                "Сворачиваемая область"
            });
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.label("Название:");
                ui.add(
                    TextEdit::singleline(&mut dlg.title)
                        .desired_width(240.)
                        .hint_text("Например: Исходные данные"),
                );
            });
            ui.horizontal(|ui| {
                ui.label("Начало Y:");
                ui.add(egui::DragValue::new(&mut dlg.top).range(0.0..=50000.0));
                ui.label("Высота:");
                ui.add(egui::DragValue::new(&mut dlg.height).range(30.0..=5000.0));
            });
            if dlg.id.is_some() {
                ui.separator();
                ui.checkbox(&mut dlg.display.show_border, "Показывать границы");
                ui.checkbox(&mut dlg.display.show_icon, "Показывать значок");
                ui.checkbox(&mut dlg.display.show_title, "Показывать название");
            }
            if let Some(err) = &dlg.error {
                ui.label(RichText::new(err).color(ERROR_DARK));
            }
            ui.add_space(6.);
            ui.horizontal(|ui| {
                apply = ui
                    .button(if dlg.id.is_some() {
                        "Применить"
                    } else {
                        "Создать"
                    })
                    .clicked();
                cancel = ui.button("Отмена").clicked();
            });
        });
        if apply {
            let before = self.document.snapshot();
            let bottom = dlg.top + dlg.height;
            let changed = if let Some(id) = &dlg.id {
                editing::update_area(&self.document.xml, id, &dlg.title, dlg.top, bottom)
                    .and_then(|xml| editing::set_area_display(&xml, id, dlg.display))
                    .and_then(|xml| self.document.rebuild(&xml, None))
                    .map(|candidate| self.document = candidate)
            } else {
                self.document
                    .insert_area(&dlg.title, dlg.top, bottom)
                    .map(|_| ())
            };
            match changed {
                Ok(()) => {
                    self.record_undo(before);
                    self.error = None;
                    self.status = format!("Область «{}» сохранена", dlg.title.trim());
                    ctx.request_repaint();
                    return;
                }
                Err(error) => dlg.error = Some(error),
            }
        } else if cancel || response.should_close() {
            return;
        }
        self.area_dialog = Some(dlg);
    }

    fn area_lock_setup_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.area_lock_dialog.take() else {
            return;
        };
        let dialog = egui::Modal::new(egui::Id::new("area_lock_dialog")).show(ctx, |ui| {
            ui.set_width(390.);
            let locking = draft.options.is_some();
            ui.heading(if locking {
                "Блокировка области"
            } else {
                "Разблокировка области"
            });
            let field = ui.add(
                TextEdit::singleline(&mut draft.password)
                    .password(true)
                    .char_limit(256)
                    .hint_text(if locking {
                        "Пароль (необязательно)"
                    } else {
                        "Пароль области"
                    }),
            );
            if std::mem::take(&mut draft.focus_password) {
                field.request_focus();
            }
            let submit_field = if let Some(options) = &mut draft.options {
                let confirmation = ui.add(
                    TextEdit::singleline(&mut draft.confirmation)
                        .password(true)
                        .char_limit(256)
                        .hint_text("Повторите пароль"),
                );
                ui.checkbox(&mut options.collapse, "Свернуть при блокировке");
                ui.checkbox(
                    &mut options.allow_toggle,
                    "Разрешить сворачивать и разворачивать",
                );
                confirmation
            } else {
                field
            };
            if let Some(error) = &draft.error {
                ui.label(RichText::new(error).color(ERROR_DARK));
            }
            ui.horizontal(|ui| {
                (
                    ui.button(if locking {
                        "Блокировать"
                    } else {
                        "Разблокировать"
                    })
                    .clicked()
                        || (submit_field.lost_focus()
                            && ui.input(|input| input.key_pressed(Key::Enter))),
                    ui.button("Отмена").clicked(),
                    submit_field.id,
                )
            })
            .inner
        });
        if dialog.inner.0 {
            let result = if draft.options.is_some() && draft.password != draft.confirmation {
                Err("Пароли не совпадают".into())
            } else {
                self.set_area_lock(ctx, &draft.id, draft.options, &draft.password)
            };
            if let Err(error) = result {
                if draft.options.is_some() {
                    draft.confirmation.clear();
                } else {
                    draft.password.clear();
                }
                ctx.memory_mut(|memory| memory.request_focus(dialog.inner.2));
                draft.error = Some(error);
                self.area_lock_dialog = Some(draft);
            }
        } else if dialog.inner.1 || dialog.should_close() {
            ctx.memory_mut(|memory| memory.request_focus(self.area_toggle_id(&draft.id)));
        } else {
            self.area_lock_dialog = Some(draft);
        }
    }

    fn ensure_image_texture(
        &mut self,
        ctx: &egui::Context,
        region_id: &str,
        spec: &editing::ImageSpec,
    ) -> Option<(egui::TextureId, [usize; 2])> {
        if !self.textures.contains_key(region_id) {
            let handle = editing::decode_base64(&spec.data_base64)
                .and_then(|bytes| decode_image_rgba(&bytes))
                .map(|(w, h, rgba)| {
                    let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    ctx.load_texture(
                        format!("img_{}_{}", self.generation, region_id),
                        img,
                        egui::TextureOptions::LINEAR,
                    )
                });
            self.textures.insert(region_id.to_owned(), handle);
        }
        self.textures
            .get(region_id)
            .and_then(|opt| opt.as_ref())
            .map(|texture| (texture.id(), texture.size()))
    }

    fn open_animation(&mut self, input_index: usize) {
        let current = self.document.sheet.input_value(input_index).unwrap_or(1.0);
        let to = if current.abs() < 1e-6 {
            10.0
        } else {
            current * 2.0
        };
        self.animation = Some(AnimationState {
            input_index,
            from: display_number(current),
            to: display_number(to),
            steps: 24,
            fps: 8.0,
            frame: 0,
            playing: false,
            last_tick: Instant::now(),
            error: None,
        });
    }

    fn apply_animation_frame(
        &mut self,
        input_index: usize,
        from: f64,
        to: f64,
        steps: usize,
        frame: usize,
    ) -> Calc<()> {
        let denom = steps.max(1) as f64;
        let t = (frame.min(steps) as f64) / denom;
        let val = from + (to - from) * t;
        self.document.update_input(input_index, Some(val))?;
        if self.selected == Some(input_index) {
            self.entry = val.to_string();
            self.refresh_details(input_index);
        }
        Ok(())
    }

    fn animation_window(&mut self, ctx: &egui::Context) {
        let Some(mut anim) = self.animation.take() else {
            return;
        };
        if !self.document.automatic_recalculation || !self.document.sheet.editable(anim.input_index)
        {
            return;
        }
        let mut keep_open = true;
        let label = self.document.sheet.regions[anim.input_index].label.clone();

        if anim.playing {
            let interval = std::time::Duration::from_secs_f32(1.0 / anim.fps.clamp(1.0, 30.0));
            if anim.last_tick.elapsed() >= interval {
                anim.last_tick = Instant::now();
                anim.frame = (anim.frame + 1) % (anim.steps + 1);
                match (number(anim.from.trim()), number(anim.to.trim())) {
                    (Ok(from), Ok(to)) => {
                        if let Err(e) = self.apply_animation_frame(
                            anim.input_index,
                            from,
                            to,
                            anim.steps,
                            anim.frame,
                        ) {
                            anim.error = Some(e);
                            anim.playing = false;
                        } else {
                            anim.error = None;
                        }
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        anim.error = Some(e);
                        anim.playing = false;
                    }
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }

        let mut step_to: Option<usize> = None;
        egui::Window::new(format!("Анимация · {label}"))
            .open(&mut keep_open)
            .resizable(false)
            .default_width(320.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("От:");
                    ui.add(TextEdit::singleline(&mut anim.from).desired_width(68.));
                    ui.label("До:");
                    ui.add(TextEdit::singleline(&mut anim.to).desired_width(68.));
                    ui.label("Кадров:");
                    ui.add(egui::DragValue::new(&mut anim.steps).range(2..=200));
                });
                ui.horizontal(|ui| {
                    ui.label("Кадр:");
                    let prev = anim.frame;
                    ui.add(egui::Slider::new(&mut anim.frame, 0..=anim.steps));
                    if anim.frame != prev {
                        step_to = Some(anim.frame);
                    }
                });
                ui.horizontal(|ui| {
                    let btn = if anim.playing {
                        "Пауза"
                    } else {
                        "▶ Старт"
                    };
                    if ui.button(btn).clicked() {
                        anim.playing = !anim.playing;
                        anim.last_tick = Instant::now();
                    }
                    if ui.button("Сброс").clicked() {
                        anim.playing = false;
                        anim.frame = 0;
                        step_to = Some(0);
                    }
                    ui.label("FPS:");
                    ui.add(
                        egui::DragValue::new(&mut anim.fps)
                            .range(1.0..=24.0)
                            .speed(0.5),
                    );
                });
                if let Some(err) = &anim.error {
                    ui.label(RichText::new(err).color(ERROR_DARK).size(12.));
                }
            });

        if let Some(frame) = step_to {
            match (number(anim.from.trim()), number(anim.to.trim())) {
                (Ok(from), Ok(to)) => {
                    if let Err(e) =
                        self.apply_animation_frame(anim.input_index, from, to, anim.steps, frame)
                    {
                        anim.error = Some(e);
                    } else {
                        anim.error = None;
                    }
                }
                (Err(e), _) | (_, Err(e)) => anim.error = Some(e),
            }
        }
        if keep_open {
            self.animation = Some(anim);
        }
    }

    fn selected_chart(&self) -> Option<usize> {
        self.selected
            .filter(|index| self.selected_ids.len() == 1 && self.chart_has_curves(*index))
    }

    fn chart_has_curves(&self, index: usize) -> bool {
        self.document
            .plots
            .get(&index)
            .is_some_and(|plot| plot.curves.is_ok())
    }

    fn open_chart_trace(&mut self, index: usize) {
        self.chart_zoom = None;
        self.select_for_menu(index);
        self.chart_trace = Some(ChartTrace {
            region_id: self.document.sheet.regions[index].source_id.clone(),
            snap: true,
            sample: None,
        });
    }

    fn open_chart_zoom(&mut self, index: usize) {
        let Some(plot) = self.document.plots.get(&index) else {
            return;
        };
        let preview = plot.viewport;
        let history = plot.zoom_history.clone();
        let region_id = self.document.sheet.regions[index].source_id.clone();
        self.select(index);
        self.chart_trace = None;
        if self
            .chart_zoom
            .as_ref()
            .is_some_and(|zoom| zoom.region_id == region_id)
        {
            return;
        }
        self.chart_zoom = Some(ChartZoom {
            history,
            region_id,
            preview,
            transform: None,
            selecting: false,
            drag: None,
        });
    }

    fn chart_tools(&mut self, ctx: &egui::Context) {
        if let Some(mut trace) = self.chart_trace.take() {
            if let Some(plot) = self
                .document
                .by_id(&trace.region_id)
                .ok()
                .and_then(|index| self.document.plots.get(&index))
            {
                let mut open = true;
                let mut close = false;
                egui::Window::new("Трассировка графика")
                    .id(egui::Id::new("chart_trace"))
                    .default_pos(Pos2::new((ctx.content_rect().right() - 325.).max(0.), 168.))
                    .collapsible(false)
                    .resizable(false)
                    .open(&mut open)
                    .show(ctx, |ui| {
                        if ui
                            .checkbox(&mut trace.snap, "Отслеживать точки данных")
                            .changed()
                        {
                            trace.sample = None;
                        }
                        if let Some(error) = plot.curves.as_ref().err() {
                            trace.sample = None;
                            ui.label(error);
                        }
                        let axes = if plot.options.secondary_axis(plot.spec.is_polar()).is_some() {
                            3
                        } else {
                            2
                        };
                        for (axis, label) in
                            chart_view::AXIS_NAMES.into_iter().take(axes).enumerate()
                        {
                            let value = trace
                                .sample
                                .and_then(|sample| sample.value(axis))
                                .map(|value| value.to_string());
                            ui.horizontal(|ui| {
                                ui.label(label);
                                ui.add_sized(
                                    [125., 18.],
                                    egui::Label::new(value.as_deref().unwrap_or("—")),
                                );
                                if ui
                                    .add_enabled(
                                        value.is_some(),
                                        egui::Button::new(format!("Копировать {label}")),
                                    )
                                    .clicked()
                                {
                                    if let Some(value) = value {
                                        ctx.copy_text(value);
                                    }
                                }
                            });
                        }
                        if let Some(name) = trace
                            .sample
                            .and_then(|sample| sample.series)
                            .and_then(|series| plot.curves.as_ref().ok()?.get(series))
                            .map(|(name, _)| name)
                        {
                            ui.label(name);
                        }
                        close = ui.button("Закрыть").clicked();
                    });
                if open && !close {
                    self.chart_trace = Some(trace);
                }
            }
        }

        let Some(mut zoom) = self.chart_zoom.take() else {
            return;
        };
        let Some(index) = self
            .selected_chart()
            .filter(|&index| self.document.sheet.regions[index].source_id == zoom.region_id)
        else {
            ctx.request_repaint();
            return;
        };
        if self.reload_pending
            || self.load.is_some()
            || self.insertion.is_some()
            || self.editor.is_some()
            || self.table_editor.is_some()
            || self.file_dialog.is_some()
            || self.page_dialog.is_some()
            || self.report_dialog.is_some()
            || self.area_dialog.is_some()
            || self.area_lock_dialog.is_some()
            || self.animation.is_some()
        {
            ctx.request_repaint();
            return;
        }
        if !self.tool_search.is_blocking_sheet(ctx)
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            ctx.request_repaint();
            return;
        }
        let mut open = true;
        let mut edit = false;
        let mut accept = false;
        let mut save_bounds = false;
        let mut cancel = false;
        let polar = self.document.plots[&index].spec.is_polar();
        egui::Window::new("Масштаб графика")
            .id(egui::Id::new("chart_zoom"))
            .default_pos(Pos2::new((ctx.content_rect().right() - 325.).max(0.), 275.))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (label, change) in [
                        ("Увеличить", PlotZoom::In),
                        ("Уменьшить", PlotZoom::Out),
                        ("Сбросить", PlotZoom::Reset),
                    ] {
                        if ui.button(label).clicked() {
                            zoom.change_zoom(change);
                            ctx.request_repaint();
                        }
                    }
                });
                edit = ui.button("Границы осей…").clicked();
                if ui
                    .add_enabled(
                        zoom.selecting || zoom.transform.is_some(),
                        egui::Button::selectable(zoom.selecting, "Выделить область"),
                    )
                    .clicked()
                {
                    zoom.selecting = !zoom.selecting;
                    zoom.drag = None;
                    ctx.request_repaint();
                }
                if zoom.selecting {
                    ui.label(if polar {
                        "Протяните указатель до границы радиуса."
                    } else {
                        "Протяните рамку внутри графика."
                    });
                }
                let bounds = zoom.transform.map(|transform| transform.data_bounds());
                let plot = &self.document.plots[&index];
                let axes = if plot.options.secondary_axis(plot.spec.is_polar()).is_some() {
                    3
                } else {
                    2
                };
                for (axis, label) in chart_view::AXIS_NAMES.into_iter().take(axes).enumerate() {
                    let range = bounds.map_or_else(
                        || "—".into(),
                        |bounds| {
                            let [min, max] = bounds[axis];
                            format!("{} … {}", display_number(min), display_number(max))
                        },
                    );
                    ui.label(format!("{label}  {range}"));
                }
                ui.horizontal(|ui| {
                    accept = ui
                        .button("ОК")
                        .on_hover_text("Подтвердить только масштаб просмотра")
                        .clicked();
                    cancel = ui.button("Отмена").clicked();
                });
                save_bounds = ui
                    .add_enabled(
                        zoom.transform.is_some() && self.can_edit_region(index),
                        egui::Button::new("Записать как пределы"),
                    )
                    .clicked();
            });
        if !open || cancel {
            ctx.request_repaint();
        } else if edit {
            self.edit_chart(index);
        } else if save_bounds {
            if let Some(transform) = zoom.transform {
                if let Err(error) = self.save_chart_view_bounds(index, transform.data_bounds()) {
                    self.error = Some(error);
                    self.chart_zoom = Some(zoom);
                }
            }
            ctx.request_repaint();
        } else if accept {
            if let Some(plot) = self.document.plots.get_mut(&index) {
                plot.viewport = zoom.preview;
                plot.zoom_history = zoom.history;
            }
            ctx.request_repaint();
        } else {
            self.chart_zoom = Some(zoom);
        }
    }

    fn save_chart_view_bounds(&mut self, index: usize, [x, y, y2]: [[f64; 2]; 3]) -> Calc<()> {
        let plot = self.document.plots.get(&index).ok_or("не найден график")?;
        let spec = plot.spec.clone();
        let mut options = plot.options.clone();
        [options.x_min, options.x_max] = x.map(Some);
        [options.y_min, options.y_max] = y.map(Some);
        if options.secondary_axis(spec.is_polar()).is_some() {
            if let Some(axis) = &mut options.y2 {
                [axis.min, axis.max] = y2.map(Some);
            }
        }
        if options != plot.options {
            let before = self.document.snapshot();
            self.document.change_chart(index, &spec, &options, false)?;
            self.record_undo(before);
        }
        let plot = self
            .document
            .plots
            .get_mut(&index)
            .ok_or("не найден график")?;
        plot.viewport = chart_view::Viewport::default();
        plot.zoom_history.clear();
        self.error = None;
        self.status = "Пределы графика записаны".into();
        Ok(())
    }

    fn edit_chart(&mut self, index: usize) {
        if !self.can_edit_region(index) {
            return;
        }
        if let Some(graph) = self.document.plots.get(&index) {
            self.chart_zoom = None;
            self.insertion = Some(Insertion {
                at: self.position_for_insert(),
                draft: DraftRegion::Chart(Box::new(chart_view::Draft::from_spec(
                    &graph.spec,
                    &graph.options,
                ))),
                error: None,
                focus: false,
                replace_chart: Some(index),
                replace_formula: None,
            });
        }
    }

    fn commit_insert(&mut self, insert: &Insertion, size: Option<egui::Vec2>) -> Calc<()> {
        let before = self.document.snapshot();
        let index = match &insert.draft {
            DraftRegion::Formula {
                math,
                text,
                text_mode,
            } => {
                let source = if *text_mode {
                    text.clone()
                } else {
                    math.to_source()
                };
                if let Some(existing) = insert.replace_formula {
                    self.document
                        .apply_formula_sized(existing, &source, size, None)?;
                    existing
                } else {
                    self.document.insert_sized(
                        insert.at,
                        editing::NewRegion::Formula(&source),
                        size,
                    )?
                }
            }
            DraftRegion::Text {
                body,
                style,
                replace_region,
                rich,
                rich_active,
                ..
            } => {
                let rich = rich.as_ref().filter(|_| *rich_active);
                if let Some(existing) = *replace_region {
                    if let Some(rich) = rich {
                        let region = &self.document.sheet.regions[existing];
                        let xml = editing::replace_rich_text_region(
                            &self.document.xml,
                            &region.source_id,
                            rich,
                            *style,
                        )?;
                        self.document = self.document.rebuild(&xml, None)?;
                    } else {
                        self.document.replace_text(existing, body, *style)?;
                    }
                    existing
                } else if let Some(rich) = rich {
                    let (xml, id) = editing::insert_region(
                        &self.document.xml,
                        insert.at.x,
                        insert.at.y,
                        editing::NewRegion::StyledText(body, *style),
                    )?;
                    let xml = editing::replace_rich_text_region(&xml, &id, rich, *style)?;
                    let candidate = self.document.rebuild(&xml, None)?;
                    let index = candidate.by_id(&id)?;
                    self.document = candidate;
                    index
                } else {
                    self.document
                        .insert(insert.at, editing::NewRegion::StyledText(body, *style))?
                }
            }
            DraftRegion::Chart(value) => {
                let spec = value.spec()?;
                let options = value.options()?;
                if let Some(index) = insert.replace_chart {
                    let unchanged = self
                        .document
                        .plots
                        .get(&index)
                        .is_some_and(|plot| plot.spec == spec && plot.options == options);
                    let save_defaults = value.save_defaults
                        && self.document.chart_defaults.as_ref() != Some(&options);
                    if unchanged && !save_defaults {
                        return Ok(());
                    }
                    self.document
                        .change_chart(index, &spec, &options, save_defaults)?;
                    index
                } else {
                    self.document.insert(
                        insert.at,
                        editing::NewRegion::ChartConfigured(&spec, &options),
                    )?
                }
            }
            DraftRegion::Plot3d(value) => {
                let spec = value.spec()?;
                if let Some(index) = insert.replace_chart {
                    self.document.change_plot3d(index, &spec)?;
                    index
                } else {
                    self.document
                        .insert(insert.at, editing::NewRegion::Plot3d(&spec))?
                }
            }
        };
        self.record_undo(before);
        self.selected = None;
        self.selected_ids.clear();
        if insert.replace_formula.is_some() {
            self.select(index);
        } else if matches!(&insert.draft, DraftRegion::Formula { .. }) {
            self.details.clear();
            let visual = &self.document.sheet.regions[index].visual;
            self.caret = Some(Pos2::new(visual.left, visual.top + visual.height + 9.));
        } else {
            self.select(index);
            self.jump = Some(index);
        }
        self.error = None;
        self.status = if insert.replace_chart.is_some() {
            "График обновлён".into()
        } else if insert.replace_formula.is_some() {
            format!("Формула #{} обновлена", index + 1)
        } else {
            format!("Добавлен регион #{}", index + 1)
        };
        Ok(())
    }

    fn insert_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut insert) = self.insertion.take() else {
            return;
        };
        if matches!(&insert.draft, DraftRegion::Formula { .. }) {
            self.insertion = Some(insert);
            return;
        }
        let chart_dialog = matches!(&insert.draft, DraftRegion::Chart(_));
        let editing_chart = chart_dialog && insert.replace_chart.is_some();
        let defaults = if chart_dialog {
            self.document.chart_defaults.as_ref()
        } else {
            None
        };
        let response = egui::Modal::new(egui::Id::new("add_region")).show(ctx, |ui| {
            let screen = ctx.content_rect().size();
            ui.set_width(if chart_dialog {
                535.0_f32.min((screen.x - 32.).max(200.))
            } else {
                435.
            });
            match &mut insert.draft {
                DraftRegion::Text {
                    body,
                    style,
                    rich,
                    rich_active,
                    selection,
                    link_input,
                    spellcheck,
                    ..
                } => {
                    ui.heading("Текст на листе");
                    desktop_symbols::text_symbols(
                        ui,
                        body,
                        selection,
                        &mut insert.focus,
                        spellcheck,
                    );
                    ui.add_space(4.);
                    let text_id = ui.make_persistent_id("worksheet_note");
                    let menu_id = text_id.with("text_selection_menu");
                    let menu_open = egui::Popup::is_id_open(ui.ctx(), menu_id);
                    let mut layout = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, width: f32| {
                        let color = ui.visuals().text_color();
                        let mut job = egui::text::LayoutJob::default();
                        job.wrap.max_width = width;
                        if let Some(rich) = rich.as_ref() {
                            if rich.body == buffer.as_str() {
                                append_text_runs(&mut job, rich.runs(), color, 1.2);
                            } else {
                                let mut preview = rich.clone();
                                preview.sync(buffer.as_str());
                                append_text_runs(&mut job, preview.runs(), color, 1.2);
                            }
                        } else {
                            job.append(
                                buffer.as_str(),
                                0.,
                                egui::TextFormat::simple(FontId::proportional(14.), color),
                            );
                        }
                        let mut galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                        // Keep the original range visible while the menu owns keyboard input.
                        if let Some(range) = selection.as_ref().filter(|_| menu_open) {
                            egui::text_selection::visuals::paint_text_selection(
                                &mut galley,
                                ui.visuals(),
                                range,
                                None,
                            );
                        }
                        galley
                    };
                    let mut field = TextEdit::multiline(body)
                        .id(text_id)
                        .interactive(!menu_open)
                        .desired_width(435.)
                        .desired_rows(5)
                        .char_limit(24_000)
                        .lock_focus(true)
                        .hint_text("Введите текст")
                        .layouter(&mut layout)
                        .show(ui);
                    desktop_symbols::restore_text_cursor(&mut field);
                    if field.response.changed() {
                        spellcheck.clear_result();
                    }
                    if insert.focus {
                        field.response.request_focus();
                        insert.focus = false;
                    }
                    if field.response.contains_pointer()
                        && ui.input(|input| {
                            input.pointer.button_pressed(egui::PointerButton::Secondary)
                        })
                    {
                        if let Some(selected) = selection.filter(|range| !range.is_empty()) {
                            field.cursor_range = Some(selected);
                            field.state.cursor.set_char_range(Some(selected));
                            field.state.clone().store(ui.ctx(), field.response.id);
                        }
                    }
                    if !menu_open && field.response.has_focus() {
                        *selection = field.cursor_range;
                        *link_input = None;
                    }
                    text_selection_menu(menu_id, &mut field, *selection);
                    if let Some(rich) = rich.as_mut() {
                        rich.sync(body);
                        if ui
                            .checkbox(&mut rich.inline_math, "Формулы в тексте")
                            .changed()
                        {
                            *rich_active = true;
                            spellcheck.clear_result();
                        }
                        if rich.inline_math {
                            ui.label("Например: {{ x^2 }}");
                        }
                        let mut restore_selection = false;
                        let range = selection
                            .map(|range| range.as_sorted_char_range())
                            .unwrap_or(0..0);
                        let before = rich.paragraph_format_at(range.start);
                        let mut paragraph = before;
                        let list = ui
                            .horizontal_wrapped(|ui| paragraph_format_controls(ui, &mut paragraph))
                            .inner;
                        if before != paragraph || list.is_some() {
                            rich.apply_paragraph_format(range.clone(), |format| {
                                if before.style != paragraph.style {
                                    format.style = paragraph.style;
                                }
                                if before.alignment != paragraph.alignment {
                                    format.alignment = paragraph.alignment;
                                }
                                if let Some(list) = list {
                                    format.list = list;
                                }
                            });
                            *rich_active = true;
                            restore_selection = true;
                        }
                        ui.add_enabled_ui(!range.is_empty(), |ui| {
                            let before = rich.format_at(range.start);
                            let mut format = before;
                            ui.horizontal(|ui| fragment_format_controls(ui, &mut format));
                            if before != format {
                                rich.apply(range.clone(), |value| {
                                    if before.font != format.font {
                                        value.font = format.font;
                                    }
                                    if before.size != format.size {
                                        value.size = format.size;
                                    }
                                    if before.bold != format.bold {
                                        value.bold = format.bold;
                                    }
                                    if before.italic != format.italic {
                                        value.italic = format.italic;
                                    }
                                    if before.underline != format.underline {
                                        value.underline = format.underline;
                                    }
                                    if before.script != format.script {
                                        value.script = format.script;
                                    }
                                });
                                *rich_active = true;
                                restore_selection = true;
                            }
                            let mut focus_link = false;
                            ui.horizontal(|ui| {
                                if ui.button("Ссылка…").clicked() {
                                    *link_input = Some(
                                        rich.link_at(range.start)
                                            .map_or_else(String::new, |link| {
                                                link.as_str().to_owned()
                                            }),
                                    );
                                    focus_link = true;
                                }
                                if ui
                                    .add_enabled(
                                        range.clone().any(|index| rich.link_at(index).is_some()),
                                        egui::Button::new("Убрать ссылку"),
                                    )
                                    .clicked()
                                {
                                    rich.set_link(range.clone(), None);
                                    *rich_active = true;
                                    restore_selection = true;
                                    *link_input = None;
                                }
                            });
                            if let Some(address) = link_input {
                                let mut saved = false;
                                ui.horizontal_wrapped(|ui| {
                                    let input = ui.add(
                                        TextEdit::singleline(address)
                                            .hint_text("https://example.com")
                                            .desired_width(240.)
                                            .char_limit(2048),
                                    );
                                    if focus_link {
                                        input.request_focus();
                                    }
                                    if ui.button("Применить ссылку").clicked() {
                                        if let Some(link) = WebLink::parse(address) {
                                            rich.set_link(range, Some(link));
                                            *rich_active = true;
                                            restore_selection = true;
                                            insert.error = None;
                                            saved = true;
                                        } else {
                                            insert.error =
                                                Some("Введите полный адрес HTTP или HTTPS".into());
                                        }
                                    }
                                });
                                if saved {
                                    *link_input = None;
                                }
                            }
                        });
                        if restore_selection {
                            field.state.cursor.set_char_range(*selection);
                            field.state.clone().store(ui.ctx(), field.response.id);
                            field.response.request_focus();
                        }
                    } else {
                        ui.horizontal(|ui| {
                            ui.selectable_value(style, editing::TextStyle::Normal, "Обычный");
                            ui.selectable_value(style, editing::TextStyle::Heading1, "Заголовок 1");
                            ui.selectable_value(style, editing::TextStyle::Heading2, "Заголовок 2");
                        });
                    }
                    let inline_math = rich.as_ref().is_some_and(|rich| rich.inline_math);
                    if let Some((range, replacement)) = spellcheck.show(ui, body, inline_math) {
                        let next = range.start + replacement.len();
                        let changed = if let Some(rich) = rich {
                            let changed = rich.replace_word(range, &replacement);
                            if changed {
                                body.clone_from(&rich.body);
                            }
                            changed
                        } else {
                            body.replace_range(range, &replacement);
                            true
                        };
                        if changed {
                            *selection = None;
                            *link_input = None;
                            field.state.cursor.set_char_range(None);
                            field.state.store(ui.ctx(), field.response.id);
                            spellcheck.continue_from(body, inline_math, next);
                        }
                    }
                }
                DraftRegion::Chart(draft) => {
                    ui.heading(if editing_chart {
                        "Формат графика"
                    } else {
                        "Вставка графика"
                    });
                    egui::ScrollArea::vertical()
                        .max_height((screen.y - 115.).max(96.))
                        .show(ui, |ui| draft.fields(ui, defaults, editing_chart));
                }
                DraftRegion::Plot3d(draft) => {
                    ui.heading("3D-поверхность / Контурный график");
                    draft.fields(ui);
                }
                DraftRegion::Formula { .. } => unreachable!(),
            }
            if let Some(error) = &insert.error {
                ui.label(RichText::new(error).color(ERROR_DARK));
            }
            ui.horizontal(|ui| {
                let ok = (!chart_dialog || editing_chart)
                    && ui
                        .button(if chart_dialog {
                            "ОК"
                        } else {
                            "Применить"
                        })
                        .clicked();
                let cancel = ui.button("Отмена").clicked();
                let apply = chart_dialog && ui.button("Применить").clicked();
                if let DraftRegion::Chart(draft) = &mut insert.draft {
                    if ui.button("Справка").clicked() {
                        draft.toggle_help();
                    }
                }
                (ok, cancel, apply)
            })
            .inner
        });
        let (ok, cancel, apply) = response.inner;
        if ok || apply {
            match self.commit_insert(&insert, None) {
                Ok(()) => {
                    ctx.request_repaint();
                    if ok || !editing_chart {
                        return;
                    }
                    if let (Some(index), DraftRegion::Chart(draft)) =
                        (insert.replace_chart, &mut insert.draft)
                    {
                        if let Some(plot) = self.document.plots.get(&index) {
                            draft.remember_applied_format(&plot.options);
                        }
                    }
                    insert.error = None;
                }
                Err(error) => insert.error = Some(error),
            }
        } else if cancel || response.should_close() {
            return;
        }
        self.insertion = Some(insert);
    }

    fn start_formula_inline(&mut self, index: usize) {
        if !self.can_edit_region(index) {
            return;
        }
        let Some(region) = self.document.sheet.regions.get(index) else {
            return;
        };
        let Some(edit) = region.visual.editor.as_ref() else {
            return;
        };
        if edit.native_symbolic_commands {
            self.error =
                Some("Правка импортированных символьных команд пока не поддерживается".into());
            return;
        }
        let source = if self.document.sheet.edited(index) {
            let label = &region.label;
            let unit = region
                .visual
                .input_unit
                .as_deref()
                .map_or(String::new(), |unit| format!(" * {unit}"));
            let value = self
                .document
                .sheet
                .input_value(index)
                .map(|n| n.to_string())
                .unwrap_or_default();
            format!("{label} := {value}{unit}")
        } else {
            edit.source.clone().unwrap_or_default()
        };
        let math = MathEditor::from_source(&source);
        let at = Pos2::new(region.visual.left, region.visual.top);
        self.insertion = Some(Insertion {
            at,
            draft: DraftRegion::Formula {
                math,
                text: source,
                text_mode: false,
            },
            error: None,
            focus: true,
            replace_chart: None,
            replace_formula: Some(index),
        });
    }

    fn start_formula(&mut self, index: usize) {
        if !self.can_edit_region(index) {
            return;
        }
        let Some(edit) = self.document.sheet.regions[index].visual.editor.as_ref() else {
            return;
        };
        if edit.native_symbolic_commands {
            self.error =
                Some("Правка импортированных символьных команд пока не поддерживается".into());
            return;
        }
        let draft = if self.document.sheet.edited(index) {
            let label = &self.document.sheet.regions[index].label;
            let unit = self.document.sheet.regions[index]
                .visual
                .input_unit
                .as_deref()
                .map_or(String::new(), |unit| format!(" * {unit}"));
            let value = self
                .document
                .sheet
                .input_value(index)
                .map(|n| n.to_string())
                .unwrap_or_default();
            format!("{label} := {value}{unit}")
        } else {
            edit.source.clone().unwrap_or_default()
        };
        let math = MathEditor::from_source(&draft);
        let synced_draft = draft.clone();
        self.editor = Some(FormulaEditor {
            index,
            draft,
            synced_draft,
            math,
            text_mode: false,
            error: None,
            focus: true,
        });
    }

    fn save_copy(&mut self) -> bool {
        let stem = self
            .document
            .path
            .as_ref()
            .and_then(|path| path.file_stem())
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| "Лист".into());
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Лист Mathcad", &["xmcd"])
            .set_file_name(format!("{stem}_копия.xmcd"));
        if let Some(parent) = self.document.path.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(parent);
        }
        let Some(mut path) = dialog.save_file() else {
            return false;
        };
        if path.extension().is_none() {
            path.set_extension("xmcd");
        }
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xmcd"))
        {
            self.error = Some("Для копии выберите расширение .xmcd".into());
            return false;
        }
        match self
            .document
            .export()
            .and_then(|xml| editing::write_copy(&path, &xml))
        {
            Ok(()) => {
                self.document.unsaved = false;
                self.error = None;
                self.status = format!("Копия сохранена · {}", file_name(&path));
                true
            }
            Err(error) => {
                self.error = Some(error);
                false
            }
        }
    }

    fn open_table_for_region(&mut self, index: usize) {
        if !self.can_edit_region(index) {
            return;
        }
        let Some((rows, cols, mixed, cells)) = self.document.sheet.region_table(index) else {
            return;
        };
        let name = self.document.sheet.regions[index].label.clone();
        let headers = &self.document.sheet.regions[index].visual.table_headers;
        self.table_editor = Some(TableEditor {
            name,
            headers: if headers.len() == cols {
                headers.clone()
            } else {
                Vec::new()
            },
            rows,
            cols,
            cells: cells.into_iter().map(|cell| cell.editor_text()).collect(),
            mixed,
            replace_region: Some(index),
            error: None,
            file: None,
        });
    }

    fn import_csv_from_picker(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Таблицы CSV, TSV, PRN и XLSX",
                &["csv", "txt", "tsv", "prn", "xlsx"],
            )
            .pick_file()
        else {
            return;
        };
        let name: String = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let name = if name
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_')
        {
            &name
        } else {
            "Data"
        };
        let mut table = TableEditor::empty(name, 1, 1);
        table.load_file(path);
        self.table_editor = Some(table);
        self.error = None;
    }

    fn export_selected_csv(&mut self) {
        if !self.calculations_ready_for_export() {
            return;
        }
        let Some(index) = self.selected else {
            self.error =
                Some("Выберите регион с матрицей, диапазоном или числом для экспорта".into());
            return;
        };
        let default_name = {
            let lbl = &self.document.sheet.regions[index].label;
            let clean: String = lbl
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if clean.is_empty() {
                "result.csv".into()
            } else {
                format!("{clean}.csv")
            }
        };
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter("CSV или PRN", &["csv", "prn"])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("csv");
        }
        let prn = data_io::is_prn_path(&path);
        let sheet = &self.document.sheet;
        let result = if prn {
            sheet.export_prn(index)
        } else {
            sheet.export_csv_with_headers(index, ',', self.document.precision)
        };
        match result.and_then(|table| data_io::write_csv_file(&path, &table)) {
            Ok(()) => {
                self.error = None;
                let format = if prn { "PRN" } else { "CSV" };
                self.status = format!("Экспортировано в {format} · {}", file_name(&path));
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn commit_table(&mut self, table: &TableEditor) -> Calc<()> {
        let formula = table.to_formula()?;
        let before = self.document.snapshot();
        let index = if let Some(existing) = table.replace_region {
            let region = &self.document.sheet.regions[existing];
            if region.visual.native_input_table {
                let shape = self
                    .document
                    .sheet
                    .region_table(existing)
                    .map(|(rows, cols, _, _)| (rows, cols));
                if shape != Some((table.rows, table.cols))
                    || !table.headers.is_empty()
                    || table.name != region.label
                {
                    return Err(
                        "в нативной таблице допустимо менять только существующие числовые ячейки"
                            .into(),
                    );
                }
                let values = table
                    .cells
                    .iter()
                    .map(|cell| {
                        cell.trim()
                            .parse::<f64>()
                            .map_err(|_| "таблица требует числа".to_owned())
                    })
                    .collect::<Calc<Vec<_>>>()?;
                let xml = editing::set_native_table_values(
                    &self.document.xml,
                    &region.source_id,
                    &values,
                )?;
                self.document = self.document.rebuild(&xml, Some(existing))?;
            } else {
                self.document.apply_formula_sized(
                    existing,
                    &formula,
                    None,
                    Some(&table.headers),
                )?;
            }
            existing
        } else {
            let at = self.position_for_insert();
            self.document
                .insert(at, editing::NewRegion::Table(&formula, &table.headers))?
        };
        self.record_undo(before);
        self.selected = None;
        self.select(index);
        self.jump = Some(index);
        self.error = None;
        self.status = format!(
            "Таблица {} ({}×{}) применена",
            table.name.trim(),
            table.rows,
            table.cols
        );
        Ok(())
    }

    fn table_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut table) = self.table_editor.take() else {
            return;
        };
        let mut load_csv = false;
        let mut read_file = false;
        let mut apply = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("table_editor")).show(ctx, |ui| {
            ui.set_width(540.);
            ui.horizontal(|ui| {
                ui.heading("Таблица данных");
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Загрузить таблицу…").clicked() {
                        load_csv = true;
                    }
                });
            });
            let allow_mixed = table
                .file
                .as_ref()
                .is_none_or(|file| !data_io::is_prn_path(&file.path));
            if ui
                .add_enabled(
                    allow_mixed,
                    egui::Checkbox::new(&mut table.mixed, "Разрешить текст и пустые ячейки"),
                )
                .changed()
            {
                if let Some(file) = &mut table.file {
                    file.needs_read = true;
                }
                table.error = None;
            }
            if let Some(file) = &mut table.file {
                use data_io::TableEncoding::*;
                let encodings = [
                    (Auto, "Авто"),
                    (Utf8, "UTF-8"),
                    (Utf16, "UTF-16 с BOM"),
                    (Windows1251, "Windows-1251"),
                ];
                let delimiters = [
                    (None, "Авто"),
                    (Some(','), "Запятая"),
                    (Some(';'), "Точка с запятой"),
                    (Some('\t'), "Табуляция"),
                ];
                ui.label(file_name(&file.path));
                if data_io::is_xlsx_path(&file.path) {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Лист");
                        let sheet = ui.add(
                            TextEdit::singleline(&mut file.xlsx_sheet)
                                .desired_width(112.)
                                .hint_text("Первый лист"),
                        );
                        ui.label("Диапазон");
                        let range = ui.add(
                            TextEdit::singleline(&mut file.xlsx_range)
                                .desired_width(82.)
                                .hint_text("A1:D8"),
                        );
                        let headers = ui.checkbox(&mut file.headers, "Заголовки");
                        if sheet.changed() || range.changed() || headers.changed() {
                            file.needs_read = true;
                            table.error = None;
                        }
                        read_file = ui.button("Перечитать").clicked();
                    });
                } else {
                    ui.horizontal(|ui| {
                        let before = (file.options.encoding, file.options.delimiter);
                        ui.label("Кодировка");
                        let label = encodings
                            .iter()
                            .find(|(value, _)| *value == before.0)
                            .unwrap()
                            .1;
                        egui::ComboBox::from_id_salt("table_encoding")
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                for (value, label) in encodings {
                                    ui.selectable_value(&mut file.options.encoding, value, label);
                                }
                            });
                        if data_io::is_prn_path(&file.path) {
                            ui.label("Пробелы и табуляция");
                        } else {
                            ui.label("Разделитель");
                            let label = delimiters
                                .iter()
                                .find(|(value, _)| *value == before.1)
                                .unwrap()
                                .1;
                            egui::ComboBox::from_id_salt("table_delimiter")
                                .selected_text(label)
                                .show_ui(ui, |ui| {
                                    for (value, label) in delimiters {
                                        ui.selectable_value(
                                            &mut file.options.delimiter,
                                            value,
                                            label,
                                        );
                                    }
                                });
                        }
                        let headers_changed = table.mixed
                            && !data_io::is_prn_path(&file.path)
                            && ui.checkbox(&mut file.headers, "Заголовки").changed();
                        if headers_changed
                            || before != (file.options.encoding, file.options.delimiter)
                        {
                            file.needs_read = true;
                            table.error = None;
                        }
                        read_file = ui.button("Перечитать").clicked();
                    });
                }
            }
            ui.add_space(4.);
            ui.horizontal(|ui| {
                ui.label("Имя переменной:");
                ui.add(TextEdit::singleline(&mut table.name).desired_width(120.));
                ui.separator();
                let mut rows = table.rows;
                let mut cols = table.cols;
                ui.label("Строк:");
                ui.add(
                    egui::DragValue::new(&mut rows)
                        .range(1..=64)
                        .clamp_existing_to_range(false),
                );
                ui.label("Столб.:");
                ui.add(
                    egui::DragValue::new(&mut cols)
                        .range(1..=32)
                        .clamp_existing_to_range(false),
                );
                if rows != table.rows || cols != table.cols {
                    table.resize(rows, cols);
                }
            });
            ui.label(
                RichText::new(
                    "Используйте col(Имя, 0), col(Имя, 1) в формулах и графиках (нумерация с 0).",
                )
                .size(11.5)
                .color(tool_ribbon::TEXT_MUTED),
            );
            ui.add_space(6.);
            egui::ScrollArea::both()
                .max_height(260.)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new("editable_data_table")
                        .striped(true)
                        .spacing(vec2(4., 4.))
                        .show(ui, |ui| {
                            ui.label(RichText::new("#").color(tool_ribbon::TEXT_MUTED).size(11.));
                            for c in 0..table.cols {
                                let label = format!("col {c}");
                                if let Some(header) = table.headers.get_mut(c) {
                                    ui.add(
                                        TextEdit::singleline(header)
                                            .desired_width(68.)
                                            .hint_text(label),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(label)
                                            .strong()
                                            .size(11.5)
                                            .color(tool_ribbon::BLUE_ACCENT_BORDER),
                                    );
                                }
                            }
                            ui.end_row();
                            for r in 0..table.rows {
                                ui.label(
                                    RichText::new(format!("{r}"))
                                        .color(tool_ribbon::TEXT_MUTED)
                                        .size(11.),
                                );
                                for c in 0..table.cols {
                                    let idx = r * table.cols + c;
                                    ui.add(
                                        TextEdit::singleline(&mut table.cells[idx])
                                            .desired_width(68.)
                                            .font(FontId::monospace(12.)),
                                    );
                                }
                                ui.end_row();
                            }
                        });
                });
            if let Some(error) = &table.error {
                ui.add_space(4.);
                ui.label(RichText::new(error).color(ERROR_DARK));
            }
            ui.add_space(6.);
            ui.horizontal(|ui| {
                let ready = table.file.as_ref().is_none_or(|file| !file.needs_read);
                apply = ui
                    .add_enabled(ready, egui::Button::new("Применить"))
                    .clicked();
                cancel = ui.button("Отмена").clicked();
            });
        });
        if load_csv {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter(
                    "Таблицы CSV, TSV, PRN и XLSX",
                    &["csv", "txt", "tsv", "prn", "xlsx"],
                )
                .pick_file()
            {
                table.load_file(path);
            }
            self.table_editor = Some(table);
            return;
        }
        if read_file {
            table.read_file();
        }
        if apply {
            match self.commit_table(&table) {
                Ok(()) => {
                    ctx.request_repaint();
                    return;
                }
                Err(error) => table.error = Some(error),
            }
        } else if cancel || response.should_close() {
            return;
        }
        self.table_editor = Some(table);
    }

    fn formula_dialog(&mut self, ctx: &egui::Context) {
        if self.formula_catalog.is_some() {
            return;
        }
        let Some(mut editor) = self.editor.take() else {
            return;
        };
        if editor.draft != editor.synced_draft {
            editor.math = MathEditor::from_source(&editor.draft);
            editor.synced_draft = editor.draft.clone();
        }
        let menu_id = egui::Id::new(("dialog_formula_context", self.generation));
        let menu_was_open = egui::Popup::is_id_open(ctx, menu_id);
        let result = egui::Modal::new(egui::Id::new("formula_editor")).show(ctx, |ui| {
            ui.set_width(520.);
            ui.horizontal(|ui| {
                ui.heading(format!("Формула #{}", editor.index + 1));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.selectable_label(editor.text_mode, "Текст").clicked() {
                        editor.text_mode = true;
                    }
                    if ui
                        .selectable_label(!editor.text_mode, "2D-редактор")
                        .clicked()
                    {
                        editor.text_mode = false;
                        editor.math = MathEditor::from_source(&editor.draft);
                        editor.synced_draft = editor.draft.clone();
                    }
                });
            });
            ui.horizontal(|ui| {
                if ui.button("Функции…").clicked() {
                    self.formula_catalog = Some(formula_catalog::Catalog::new(
                        formula_catalog::Kind::Function,
                    ));
                }
                if ui.button("Единицы…").clicked() {
                    self.formula_catalog =
                        Some(formula_catalog::Catalog::new(formula_catalog::Kind::Unit));
                }
            });
            ui.add_space(4.);
            if !editor.text_mode {
                if math_view::palette_buttons(ui, &mut editor.math) {
                    editor.draft = editor.math.to_source();
                    editor.synced_draft = editor.draft.clone();
                }
                ui.add_space(4.);
                let style = math_view::Style {
                    partial_derivative: self.document.sheet.derivative_partial,
                    font_size: 16.0,
                    ink: INK,
                    accent: ACCENT,
                    muted: MUTED,
                    index_color: INDEX_INK,
                    placeholder_bg: PALE,
                };
                let menu_available = !self.tool_search.is_blocking_sheet(ctx);
                if editor.focus {
                    editor.focus = false;
                } else if menu_available
                    && !egui::Popup::is_id_open(ctx, menu_id)
                    && math_view::handle_keyboard(ctx, &mut editor.math)
                {
                    editor.draft = editor.math.to_source();
                    editor.synced_draft = editor.draft.clone();
                }
                let metrics =
                    math_view::measure_slot(ui.painter(), &editor.math.root, style.font_size, true);
                let box_height = (metrics.height() + 22.0).max(58.0);
                let (box_rect, response) =
                    ui.allocate_exact_size(vec2(520.0, box_height), Sense::click_and_drag());
                ui.painter().rect(
                    box_rect,
                    5.0,
                    PAPER,
                    Stroke::new(1.2_f32, ACCENT),
                    StrokeKind::Inside,
                );
                let origin = Pos2::new(
                    box_rect.left() + 10.0,
                    box_rect.center().y - metrics.height() * 0.5,
                );
                let caret = math_view::paint_editor(
                    &ui.painter().with_clip_rect(box_rect.shrink(3.0)),
                    origin,
                    &mut editor.math,
                    style,
                    menu_available.then_some(&response),
                    menu_available,
                );
                if menu_available
                    && math_view::editor_context_menu(&response, &mut editor.math, menu_id, caret)
                {
                    editor.draft = editor.math.to_source();
                    editor.synced_draft = editor.draft.clone();
                }
                ui.add_space(4.);
                ui.label(
                    RichText::new(format!("Запись: {}", editor.draft))
                        .monospace()
                        .size(11.5)
                        .color(tool_ribbon::TEXT_MUTED),
                );
            } else {
                ui.label(
                    RichText::new("p := F / S  или  sqrt(a^2 + b^2) =")
                        .color(tool_ribbon::TEXT_MUTED),
                );
                ui.add_space(4.);
                let response = ui.add(
                    TextEdit::multiline(&mut editor.draft)
                        .code_editor()
                        .desired_width(520.)
                        .desired_rows(4)
                        .char_limit(16_384)
                        .hint_text("Введите формулу целиком"),
                );
                if editor.focus {
                    response.request_focus();
                    editor.focus = false;
                }
                if response.changed() {
                    editor.math = MathEditor::from_source(&editor.draft);
                    editor.synced_draft = editor.draft.clone();
                }
            }
            if let Some(error) = &editor.error {
                ui.label(RichText::new(error).color(ERROR_DARK));
            }
            ui.add_space(4.);
            let mut apply = false;
            let mut cancel = false;
            ui.horizontal(|ui| {
                apply = ui.button("Применить").clicked();
                cancel = ui.button("Отмена").clicked();
            });
            (apply, cancel)
        });
        if self.formula_catalog.is_some() {
            self.editor = Some(editor);
            return;
        }
        let apply = result.inner.0
            || (!menu_was_open
                && !egui::Popup::is_id_open(ctx, menu_id)
                && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Enter)));
        if apply {
            let before = self.document.snapshot();
            match self.document.apply_formula(editor.index, &editor.draft) {
                Ok(()) => {
                    self.record_undo(before);
                    self.selected = None;
                    self.select(editor.index);
                    self.error = None;
                    self.status = format!(
                        "Формула #{} применена · пересчитано {}",
                        editor.index + 1,
                        self.document.formulas
                    );
                    ctx.request_repaint();
                    return;
                }
                Err(error) => editor.error = Some(error),
            }
        } else if result.inner.1 || result.should_close() {
            return;
        }
        self.editor = Some(editor);
    }

    fn apply(&mut self, index: usize, reset: bool) {
        let value = if reset {
            Ok(None)
        } else {
            number(self.entry.trim()).map(Some)
        };
        let value = match value {
            Ok(Some(value)) if self.document.sheet.input_value(index) == Some(value) => return,
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let before = self.document.snapshot();
        let start = Instant::now();
        match self.document.update_input(index, value) {
            Ok(regions) => {
                self.record_undo(before);
                self.refresh_details(index);
                self.entry = self
                    .document
                    .sheet
                    .input_value(index)
                    .map(|value| value.to_string())
                    .unwrap_or_default();
                self.error = None;
                self.status = if self.document.automatic_recalculation {
                    format!(
                        "Пересчитано формул: {regions} · {:.2} мс",
                        start.elapsed().as_secs_f64() * 1e3
                    )
                } else {
                    "Вход изменён · ожидается пересчёт".into()
                };
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn insert_reference_from_picker(&mut self) {
        let mut dialog = rfd::FileDialog::new().add_filter("Лист Mathcad", &["xmcd", "xmcdz"]);
        if let Some(parent) = self.document.path.as_deref().and_then(Path::parent) {
            dialog = dialog.set_directory(parent);
        }
        let Some(picked) = dialog.pick_file() else {
            return;
        };
        let href = if let Some(parent) = self.document.path.as_deref().and_then(Path::parent) {
            picked
                .strip_prefix(parent)
                .map(|rel| rel.to_string_lossy().into_owned())
                .unwrap_or_else(|_| picked.to_string_lossy().into_owned())
        } else {
            picked.to_string_lossy().into_owned()
        };
        let before = self.document.snapshot();
        let at = self.position_for_insert();
        match self
            .document
            .insert(at, editing::NewRegion::Reference(&href))
        {
            Ok(index) => {
                self.record_undo(before);
                self.select(index);
                self.jump = Some(index);
                self.error = None;
                self.status = format!("Подключён лист · {href}");
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn reload_references(&mut self) {
        let snap = self.document.snapshot();
        match self.document.restore(snap) {
            Ok(()) => {
                self.chart_zoom = None;
                self.sync_selection_from_ids();
                self.error = None;
                self.status = self.document.calculation_status("Подключения обновлены");
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn selected_calculation(&self) -> Option<usize> {
        self.selected.filter(|&index| {
            self.selected_ids.len() == 1
                && (self.document.sheet.regions[index].has_calculation()
                    || (!self.document.sheet.regions[index]
                        .visual
                        .plot_calculation_disabled
                        && (self.document.plots.contains_key(&index)
                            || self.document.plots3d.contains_key(&index))))
        })
    }

    fn calculations_ready_for_export(&mut self) -> bool {
        if self.document.calculation_pending() {
            self.error = Some("Перед экспортом результатов пересчитайте лист (Ctrl+F9)".into());
            return false;
        }
        true
    }

    fn set_automatic_recalculation(&mut self, automatic: bool) {
        let before = self.document.snapshot();
        self.document.set_automatic_recalculation(automatic);
        self.record_undo(before);
        self.sync_selection_from_ids();
        self.error = None;
        self.status = if automatic {
            "Авторасчёт включён".into()
        } else {
            self.animation = None;
            "Ручной режим расчёта".into()
        };
    }

    fn region_calculation_toggle(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        available: bool,
    ) -> bool {
        let region = &self.document.sheet.regions[index];
        let plot =
            self.document.plots.contains_key(&index) || self.document.plots3d.contains_key(&index);
        if !region.has_formula() && !plot {
            return false;
        }
        let disabled = !(region.calculation_disabled() || region.visual.plot_calculation_disabled);
        let label = match (plot, disabled) {
            (true, true) => "Отключить вычисление графика",
            (true, false) => "Включить вычисление графика",
            (false, true) => "Отключить вычисление формулы",
            (false, false) => "Включить вычисление формулы",
        };
        if !ui
            .add_enabled(
                available && self.document.require_region_edit(index).is_ok(),
                egui::Button::new(label),
            )
            .on_disabled_hover_text("Завершите текущую правку и проверьте защиту региона")
            .clicked()
        {
            return false;
        }
        let before = self.document.snapshot();
        let result = if plot {
            editing::set_plot_calculation_disabled(&self.document.xml, &region.source_id, disabled)
                .and_then(|xml| self.document.rebuild(&xml, None))
                .map(|candidate| self.document = candidate)
        } else {
            self.document
                .set_formula_calculation_disabled(index, disabled)
        };
        match result {
            Ok(()) => {
                self.record_undo(before);
                self.sync_selection_from_ids();
                self.error = None;
                self.status = match (plot, disabled) {
                    (true, true) => {
                        self.chart_trace = None;
                        self.chart_zoom = None;
                        "Вычисление графика отключено".into()
                    }
                    (true, false) => "Вычисление графика включено".into(),
                    (false, true) => "Вычисление формулы отключено".into(),
                    (false, false) => "Вычисление формулы включено".into(),
                };
            }
            Err(error) => self.error = Some(error),
        }
        ui.close();
        true
    }

    fn current_calculation_trace(&self) -> Option<&CalculationTrace> {
        self.calculation_trace
            .as_ref()
            .filter(|trace| trace.revision == self.document.recovery_revision)
    }

    fn recalculate(&mut self, mode: Recalculation) {
        let started = Instant::now();
        let calculate = |sheet: &mut Sheet| match mode {
            Recalculation::Region(index) if sheet.regions[index].has_calculation() => {
                sheet.recalculate_from(index)
            }
            Recalculation::Region(_) | Recalculation::Pending => sheet.incremental(),
            Recalculation::Full => sheet.full(),
            Recalculation::WithFileWrites => sheet.full_with_file_writes(),
        };
        let (count, trace) = if self.trace_calculations {
            let (count, steps) = self.document.sheet.trace_calculation(calculate);
            (count, Some(steps))
        } else {
            (calculate(&mut self.document.sheet), None)
        };
        self.document.refresh_calculation_results();
        if let Some(steps) = trace {
            self.calculation_trace = Some(CalculationTrace {
                revision: self.document.recovery_revision,
                duration: started.elapsed(),
                steps,
            });
        }
        if let Some(index) = self.selected {
            self.refresh_details(index);
        }
        self.error = None;
        self.status = match mode {
            Recalculation::Region(index)
                if !self.document.sheet.regions[index].has_calculation() =>
            {
                format!(
                    "График #{} обновлён",
                    self.document.sheet.regions[index].source_id
                )
            }
            Recalculation::Region(index) => format!(
                "Регион #{} пересчитан · вычислений {count}",
                self.document.sheet.regions[index].source_id
            ),
            Recalculation::Pending => format!("Очередь пересчитана · регионов {count}"),
            Recalculation::Full => format!("Лист пересчитан · формул {count}"),
            Recalculation::WithFileWrites => {
                format!("Лист пересчитан с записью файлов · формул {count}")
            }
        };
    }

    fn show_calculation_error(&mut self, index: usize) {
        let Some((origin, reason)) = self.document.sheet.calculation_error_origin(index) else {
            return;
        };
        let source = &self.document.sheet.regions[origin];
        let diagnostic = if let Some(path) = &source.source_path {
            format!("{} · #{} · {reason}", path.display(), source.source_id)
        } else {
            format!("#{} · {reason}", source.source_id)
        };
        let target = source.reference_region.unwrap_or(origin);
        let id = self.document.sheet.regions[target].source_id.clone();
        match self.follow_region_link(&id) {
            Ok(()) => self.error = Some(diagnostic),
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_display_unit(&mut self, index: usize, unit: Option<&str>) {
        let before = self.document.snapshot();
        match self.document.set_display_unit(index, unit) {
            Ok(()) => {
                self.record_undo(before);
                self.unit_entry = self
                    .document
                    .sheet
                    .display_unit_label(index)
                    .unwrap_or_default()
                    .to_owned();
                self.refresh_details(index);
                self.error = None;
                self.status = match unit.map(str::trim).filter(|s| !s.is_empty()) {
                    Some(u) => format!("Единица вывода: {u}"),
                    None => "Единица вывода сброшена".into(),
                };
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_precision(&mut self, precision: Option<usize>) {
        if self.document.precision == precision {
            return;
        }
        let before = self.document.snapshot();
        match self.document.set_precision(precision) {
            Ok(()) => {
                self.record_undo(before);
                if let Some(index) = self.selected {
                    self.refresh_details(index);
                }
                self.error = None;
                self.status = match precision {
                    Some(p) => format!("Разрядность вывода: {p}"),
                    None => "Точность вывода: авто (12 цифр)".into(),
                };
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_result_display(&mut self, index: Option<usize>, change: editing::ResultDisplayEdit) {
        use editing::ResultDisplayEdit;
        let id = index.map(|index| self.document.sheet.regions[index].source_id.as_str());
        let patch =
            editing::result_display_edit(&self.document.xml, id, &change).and_then(|edit| {
                let old_end = edit.0.end;
                let delta = edit.1.len() as isize - edit.0.len() as isize;
                editing::patch(&self.document.xml, vec![edit]).map(|xml| (xml, old_end, delta))
            });
        let (xml, old_end, delta) = match patch {
            Ok(change) => change,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        let before = self.document.snapshot();
        self.document.xml = xml;
        self.document.unsaved = true;
        self.document.recovery_revision = desktop_session::next_id();
        for region in &mut self.document.sheet.regions {
            if !region.imported {
                if let Some(editor) = &mut region.visual.editor {
                    editor.shift_after_opening_tag(old_end, delta);
                }
            }
        }
        if let Some(index) = index {
            let region = &mut self.document.sheet.regions[index];
            match change {
                ResultDisplayEdit::Format(format) => region.result_format = format,
                ResultDisplayEdit::Radix(radix) => region.result_radix = radix,
                ResultDisplayEdit::RegionPrecision(precision) => {
                    region.result_precision = precision;
                    region.native_result_decimal_places = None;
                }
                ResultDisplayEdit::TrailingZeros(zeros) => region.result_trailing_zeros = zeros,
                ResultDisplayEdit::ExponentThreshold(threshold) => {
                    region.result_exponent_threshold = threshold
                }
                ResultDisplayEdit::ImaginaryUnit(unit) => region.result_imaginary_unit = unit,
                ResultDisplayEdit::ZeroThreshold(value) => region.result_zero_threshold = value,
                ResultDisplayEdit::ExpandNestedArrays(value) => region.result_expand_nested = value,
                ResultDisplayEdit::FractionalUnitExponents(value) => {
                    region.result_fractional_unit_exponents = value
                }
                ResultDisplayEdit::FormatUnits(value) => region.result_format_units = value,
                ResultDisplayEdit::SimplifyUnits(value) => region.result_simplify_units = value,
                ResultDisplayEdit::ComplexThreshold(value) => {
                    region.result_complex_threshold = value
                }
            }
        } else {
            match change {
                ResultDisplayEdit::Format(format) => {
                    self.document.sheet.result_format = format.unwrap_or_default()
                }
                ResultDisplayEdit::Radix(radix) => self.document.sheet.result_radix = radix,
                ResultDisplayEdit::TrailingZeros(zeros) => {
                    self.document.sheet.result_trailing_zeros = zeros
                }
                ResultDisplayEdit::ExponentThreshold(threshold) => {
                    self.document.sheet.result_exponent_threshold = threshold
                }
                ResultDisplayEdit::ImaginaryUnit(unit) => {
                    self.document.sheet.result_imaginary_unit = unit
                }
                ResultDisplayEdit::ZeroThreshold(value) => {
                    self.document.sheet.result_zero_threshold = value
                }
                ResultDisplayEdit::ComplexThreshold(value) => {
                    self.document.sheet.result_complex_threshold = value
                }
                ResultDisplayEdit::RegionPrecision(_) => {
                    unreachable!("region precision requires a region")
                }
                ResultDisplayEdit::ExpandNestedArrays(value) => {
                    self.document.sheet.result_expand_nested = value
                }
                ResultDisplayEdit::FractionalUnitExponents(value) => {
                    self.document.sheet.result_fractional_unit_exponents = value
                }
                ResultDisplayEdit::FormatUnits(value) => {
                    self.document.sheet.result_format_units = value
                }
                ResultDisplayEdit::SimplifyUnits(value) => {
                    self.document.sheet.result_simplify_units = value
                }
            }
        }
        self.record_undo(before);
        if let Some(index) = self.selected {
            self.refresh_details(index);
        }
        self.error = None;
        self.status = "Формат вывода обновлён".into();
    }

    fn apply_math_settings(&mut self, xml: Calc<String>) {
        match xml.and_then(|xml| self.document.rebuild(&xml, None)) {
            Ok(document) => {
                let before = self.document.snapshot();
                self.document = document;
                self.record_undo(before);
                if let Some(index) = self.selected {
                    self.refresh_details(index);
                }
                self.error = None;
                self.status = self
                    .document
                    .calculation_status("Настройки математики обновлены");
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn math_settings_menu(&mut self, ui: &mut egui::Ui) {
        use list_rs::UnitSystem;
        let systems = [
            (UnitSystem::Si, "СИ"),
            (UnitSystem::Mks, "МКС"),
            (UnitSystem::Cgs, "СГС"),
            (UnitSystem::Us, "США"),
            (UnitSystem::None, "Без системы"),
        ];
        for (system, label) in systems {
            let current = self.document.sheet.unit_system;
            if ui
                .selectable_label(
                    current == system
                        || (current == UnitSystem::Legacy && system == UnitSystem::Si),
                    label,
                )
                .clicked()
            {
                let xml = editing::set_unit_system(&self.document.xml, system);
                self.apply_math_settings(xml);
                ui.close();
                return;
            }
        }
        ui.add_enabled_ui(self.document.sheet.unit_system != UnitSystem::None, |ui| {
            ui.menu_button("Свои базовые единицы", |ui| {
                let choices: [(&str, &str, &[(&str, &str)]); 3] = [
                    (
                        "Длина",
                        "length",
                        &[
                            ("m", "meter"),
                            ("cm", "centimeter"),
                            ("mm", "millimeter"),
                            ("ft", "foot"),
                            ("in", "inch"),
                        ],
                    ),
                    (
                        "Масса",
                        "mass",
                        &[("kg", "kilogram"), ("g", "gram"), ("lb", "pound")],
                    ),
                    (
                        "Время",
                        "time",
                        &[("s", "second"), ("min", "minute"), ("hr", "hour")],
                    ),
                ];
                for (title, quantity, units) in choices {
                    ui.menu_button(title, |ui| {
                        for &(label, name) in units {
                            if ui.button(label).clicked() {
                                let xml = editing::set_custom_base_unit(
                                    &self.document.xml,
                                    self.document.sheet.unit_system,
                                    quantity,
                                    name,
                                );
                                self.apply_math_settings(xml);
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
        ui.separator();
        let mut partial = self.document.sheet.derivative_partial;
        if ui
            .checkbox(&mut partial, "Знак частной производной ∂")
            .changed()
        {
            let xml = editing::set_derivative_notation(&self.document.xml, partial);
            self.apply_math_settings(xml);
        }
    }

    fn apply_palette_action(&mut self, action: math_view::PaletteAction) {
        if let Some(editor) = &mut self.editor {
            if editor.text_mode {
                editor.math = MathEditor::from_source(&editor.draft);
                editor.text_mode = false;
            }
            action.apply(&mut editor.math);
            editor.draft = editor.math.to_source();
            editor.synced_draft = editor.draft.clone();
            return;
        }
        if let Some(insert) = &mut self.insertion {
            if let DraftRegion::Formula {
                math,
                text,
                text_mode,
            } = &mut insert.draft
            {
                if *text_mode {
                    *math = MathEditor::from_source(text);
                    *text_mode = false;
                }
                action.apply(math);
                *text = math.to_source();
                return;
            }
        }
        let mut math = MathEditor::empty();
        action.apply(&mut math);
        let text = math.to_source();
        self.start_insert(DraftRegion::Formula {
            math,
            text,
            text_mode: false,
        });
    }

    fn catalog_available(&self) -> bool {
        self.load.is_none()
            && self.formula_catalog.is_none()
            && (self.editor.is_some() || !self.has_modal())
    }

    fn catalog_help_token(&self) -> String {
        let editor = self.editor.as_ref().map(|editor| &editor.math).or_else(|| {
            if let DraftRegion::Formula { math, .. } = &self.insertion.as_ref()?.draft {
                Some(math)
            } else {
                None
            }
        });
        if let Some(editor) = editor {
            if let Some(selected) = editor.selected_items() {
                return selected.to_source().trim().to_owned();
            }
            if let Some(slot) = editor.slot_at(&editor.cursor.path) {
                let offset = editor.cursor.offset.min(slot.items.len());
                let identifier_char = |item: &list_rs::math_editor::MathItem| match item {
                    list_rs::math_editor::MathItem::Char(c)
                        if c.is_alphanumeric() || matches!(c, '_' | '°') =>
                    {
                        Some(*c)
                    }
                    _ => None,
                };
                let mut left: Vec<_> = slot.items[..offset]
                    .iter()
                    .rev()
                    .map_while(identifier_char)
                    .collect();
                left.reverse();
                left.extend(slot.items[offset..].iter().map_while(identifier_char));
                let token: String = left.into_iter().collect();
                if formula_catalog::Catalog::recognizes(&token) {
                    return token;
                }
            }
        }
        let selected = self
            .selected
            .map(|index| self.document.sheet.regions[index].visual.formula.as_str());
        selected
            .into_iter()
            .flat_map(|source| {
                source.split(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '°'))
            })
            .find(|token| formula_catalog::Catalog::recognizes(token))
            .unwrap_or_default()
            .to_owned()
    }

    fn formula_catalog_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut catalog) = self.formula_catalog.take() else {
            return;
        };
        let (action, close) = catalog.show(ctx);
        if let Some(action) = action {
            self.apply_palette_action(action);
            ctx.request_repaint();
        }
        if !close {
            self.formula_catalog = Some(catalog);
        } else if let Some(insert) = &mut self.insertion {
            insert.focus = true;
        }
    }

    fn open_command_help(&mut self) {
        let command = self
            .show_palette
            .then(|| {
                self.tool_search.context_item.or_else(|| {
                    let Some(tool_ribbon::SearchHighlight::Item { item_id, .. }) =
                        self.tool_search.highlight
                    else {
                        return None;
                    };
                    tool_ribbon::TOOLS.iter().find(|item| item.id == item_id)
                })
            })
            .flatten();
        self.formula_catalog = Some(match command {
            Some(command) => formula_catalog::Catalog::command_help(command),
            None => formula_catalog::Catalog::help(&self.catalog_help_token()),
        });
    }

    fn apply_tool_action(&mut self, action: tool_ribbon::ToolAction) {
        match action {
            tool_ribbon::ToolAction::Math(act) => self.apply_palette_action(act),
            tool_ribbon::ToolAction::CustomMatrix => {
                let (rows, cols) = (self.matrix_rows, self.matrix_cols);
                self.apply_palette_action(math_view::PaletteAction::Matrix(rows, cols));
            }
            tool_ribbon::ToolAction::ChartXY => {
                self.start_insert(DraftRegion::Chart(Box::default()));
            }
            tool_ribbon::ToolAction::ChartZoom => {
                if let Some(index) = self.selected_chart() {
                    self.open_chart_zoom(index);
                }
            }
            tool_ribbon::ToolAction::ChartTrace => {
                if let Some(index) = self.selected_chart() {
                    self.open_chart_trace(index);
                }
            }
            tool_ribbon::ToolAction::ChartVectors => {
                self.start_insert(DraftRegion::Chart(Box::new(
                    chart_view::Draft::vectors_preset(),
                )));
            }
            tool_ribbon::ToolAction::ChartParametric => {
                self.start_insert(DraftRegion::Chart(Box::new(
                    chart_view::Draft::parametric_preset(),
                )));
            }
            tool_ribbon::ToolAction::ChartPolar => {
                self.start_insert(DraftRegion::Chart(Box::new(
                    chart_view::Draft::polar_preset(),
                )));
            }
            tool_ribbon::ToolAction::Plot3dSurface => {
                self.start_insert(DraftRegion::Plot3d(Box::new(
                    plot3d_view::Draft3d::default_surface(),
                )));
            }
            tool_ribbon::ToolAction::Plot3dContour => {
                self.start_insert(DraftRegion::Plot3d(Box::new(
                    plot3d_view::Draft3d::default_contour(),
                )));
            }
            tool_ribbon::ToolAction::Table => {
                if !self.has_draft() {
                    self.table_editor = Some(TableEditor::empty("Data", 3, 2));
                }
            }
        }
    }

    fn tool_ribbon_panel(&mut self, ctx: &egui::Context) {
        if !self.show_palette {
            return;
        }
        let selected_chart = self.selected_chart().is_some();
        let region_available = self.load.is_none() && !self.has_draft() && !self.has_modal();
        if let Some(action) = tool_ribbon::show_ribbon(
            ctx,
            &mut self.palette_tab,
            &mut self.ribbon_expanded,
            &mut self.matrix_rows,
            &mut self.matrix_cols,
            &mut self.tool_search,
            selected_chart,
            region_available,
        ) {
            self.apply_tool_action(action);
            ctx.request_repaint();
        }
    }

    fn insert_region_menu(&mut self, ui: &mut egui::Ui, at: Option<Pos2>) {
        use tool_ribbon::ToolAction;
        for (label, command) in [
            ("Формула", InsertCommand::Formula),
            ("Текстовый регион", InsertCommand::Text),
            ("Таблица данных…", InsertCommand::Tool(ToolAction::Table)),
            ("Ввод таблицы из файла…", InsertCommand::Csv),
            ("Подключить лист XMCD…", InsertCommand::Reference),
            ("Сворачиваемая область…", InsertCommand::Area),
            ("Разрыв страницы", InsertCommand::PageBreak),
            ("Изображение (PNG / BMP / JPEG)…", InsertCommand::Image),
            ("График X–Y", InsertCommand::Tool(ToolAction::ChartXY)),
            (
                "Параметрический график",
                InsertCommand::Tool(ToolAction::ChartParametric),
            ),
            (
                "Полярный график",
                InsertCommand::Tool(ToolAction::ChartPolar),
            ),
            (
                "3D-поверхность",
                InsertCommand::Tool(ToolAction::Plot3dSurface),
            ),
            (
                "Контурный график",
                InsertCommand::Tool(ToolAction::Plot3dContour),
            ),
        ] {
            if !ui.button(label).clicked() {
                continue;
            }
            if let Some(at) = at {
                self.caret = Some(at);
            }
            ui.close();
            match command {
                InsertCommand::Formula => self.start_insert(formula_draft(String::new())),
                InsertCommand::Text => self.start_insert(new_text_draft()),
                InsertCommand::Tool(action) => self.apply_tool_action(action),
                InsertCommand::Csv => self.import_csv_from_picker(),
                InsertCommand::Reference => self.insert_reference_from_picker(),
                InsertCommand::PageBreak => self.insert_page_break(),
                InsertCommand::Area => {
                    self.area_dialog = Some(AreaDialog {
                        id: None,
                        title: "Область расчёта".into(),
                        top: self.position_for_insert().y,
                        height: 180.0,
                        display: editing::AreaDisplay::default(),
                        error: None,
                    });
                }
                InsertCommand::Image => self.insert_image_from_picker(),
            }
            break;
        }
    }

    fn menu_bar(&mut self, ctx: &egui::Context, recent: &[PathBuf]) {
        egui::TopBottomPanel::top("menu_bar")
            .exact_height(26.)
            .frame(
                Frame::new()
                    .fill(MENU_BG)
                    .stroke(Stroke::new(1.0_f32, tool_ribbon::BORDER_DARK))
                    .inner_margin(Margin::symmetric(10, 3)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.menu_button("Файл", |ui| {
                        if ui.button("Новый лист (Ctrl+N)").clicked() {
                            self.request_open(Open::Blank);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.load.is_none(),
                                egui::Button::new("Открыть… (Ctrl+O)"),
                            )
                            .clicked()
                        {
                            self.request_open(Open::Picker);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.load.is_none(),
                                egui::Button::new("Пример с графиком"),
                            )
                            .clicked()
                        {
                            self.request_open(Open::Demo);
                            ui.close();
                        }
                        ui.add_enabled_ui(!recent.is_empty(), |ui| {
                            ui.menu_button("Недавние листы", |ui| {
                                for path in recent {
                                    if ui
                                        .button(file_name(path))
                                        .on_hover_text(path.display().to_string())
                                        .clicked()
                                    {
                                        self.request_open(Open::File(path.clone()));
                                        ui.close();
                                    }
                                }
                            });
                        });
                        if ui.button("Восстановление листов…").clicked() {
                            self.request_open(Open::Recovery);
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(
                                self.load.is_none(),
                                egui::Button::new("Сохранить копию… (Ctrl+S)"),
                            )
                            .clicked()
                        {
                            self.save_copy();
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(
                                self.document.path.is_some() && self.load.is_none(),
                                egui::Button::new("Перезагрузить с диска (Ctrl+R)"),
                            )
                            .clicked()
                        {
                            self.reload_from_disk(ctx);
                            ui.close();
                        }
                        if ui.button("Обновить подключения (F5)").clicked() {
                            self.reload_references();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Импорт таблицы…").clicked() {
                            self.import_csv_from_picker();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.selected.is_some(),
                                egui::Button::new("Экспорт результата в CSV или PRN…"),
                            )
                            .clicked()
                        {
                            self.export_selected_csv();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Параметры страницы и колонтитулы…").clicked()
                        {
                            self.page_dialog = Some(self.document.page_settings.clone());
                            ui.close();
                        }
                        if ui.add_enabled(
                            self.sheet_commands_available(ctx),
                            egui::Button::new("Печать… (Ctrl+P)"),
                        ).clicked() {
                            self.open_report_export(ReportFormat::Print, ctx);
                            ui.close();
                        }
                        if ui.button("Экспорт отчёта (HTML / Печать)…").clicked()
                        {
                            self.open_report_export(ReportFormat::Html, ctx);
                            ui.close();
                        }
                        if ui.button("Экспорт в RTF…").clicked() {
                            self.open_report_export(ReportFormat::Rtf, ctx);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.pdf_export.is_none(),
                                egui::Button::new("Экспорт в PDF…"),
                            )
                            .clicked()
                        {
                            self.open_report_export(ReportFormat::Pdf, ctx);
                            ui.close();
                        }
                        ui.separator();
                        if ui.add_enabled(
                            self.sheet_commands_available(ctx),
                            egui::Button::new("Свойства файла…"),
                        ).clicked() {
                            self.open_file_properties();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Закрыть лист (Ctrl+W)").clicked() {
                            self.request_open(Open::CloseTab);
                            ui.close();
                        }
                        if ui.button("Выход").clicked() {
                            self.request_open(Open::Exit);
                            ui.close();
                        }
                    });
                    ui.menu_button("Правка", |ui| {
                        let sheet = self.sheet_commands_available(ctx);
                        let editable = sheet && self.selection_is_editable();
                        if ui
                            .add_enabled(
                                sheet && !self.undo_stack.is_empty(),
                                egui::Button::new("Отменить (Ctrl+Z)"),
                            )
                            .clicked()
                        {
                            self.undo();
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                sheet && !self.redo_stack.is_empty(),
                                egui::Button::new("Повторить (Ctrl+Y)"),
                            )
                            .clicked()
                        {
                            self.redo();
                            ui.close();
                        }
                        ui.separator();
                        if ui
                            .add_enabled(
                                self.insertion.is_none(),
                                egui::Button::new("Найти регион… (Ctrl+F)"),
                            )
                            .clicked()
                        {
                            self.open_sheet_search(SheetSearchMode::Find);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.insertion.is_none(),
                                egui::Button::new("Заменить текст… (Ctrl+H)"),
                            )
                            .clicked()
                        {
                            self.open_sheet_search(SheetSearchMode::Replace(String::new()));
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.insertion.is_none(),
                                egui::Button::new("Перейти на страницу… (Ctrl+G)"),
                            )
                            .clicked()
                        {
                            self.open_sheet_search(SheetSearchMode::Page(self.document.page_settings.first_page));
                            ui.close();
                        }
                        if ui
                            .add_enabled(sheet, egui::Button::new("Выделить все регионы (Ctrl+A)"))
                            .clicked()
                        {
                            self.select_all_regions();
                            ui.close();
                        }
                        if ui
                            .add_enabled(editable, egui::Button::new("Вырезать (Ctrl+X)"))
                            .clicked()
                        {
                            self.remove_selected(true, ctx);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                sheet && !self.selected_ids.is_empty(),
                                egui::Button::new("Копировать (Ctrl+C)"),
                            )
                            .clicked()
                        {
                            self.copy_selected(ctx);
                            ui.close();
                        }
                        if ui
                            .add_enabled(sheet, egui::Button::new("Вставить (Ctrl+V)"))
                            .clicked()
                        {
                            self.paste_system_clipboard(
                                self.position_for_insert(),
                                SheetPaste::Auto,
                            );
                            ui.close();
                        }
                        ui.add_enabled_ui(sheet, |ui| {
                            let at = self.position_for_insert();
                            ui.menu_button("Специальная вставка", |ui| {
                                self.special_paste_menu(ui, at)
                            });
                        });
                        if ui
                            .add_enabled(editable, egui::Button::new("Удалить (Del)"))
                            .clicked()
                        {
                            self.remove_selected(false, ctx);
                            ui.close();
                        }
                        ui.separator();
                        let formula = self.selected_editable_formula().filter(|_| sheet);
                        let edit = ui.add_enabled(
                            formula.is_some(),
                            egui::Button::new("Править формулу в диалоге…"),
                        );
                        if let Some(index) = formula.filter(|_| edit.clicked()) {
                            self.start_formula(index);
                            ui.close();
                        }
                    });
                    ui.menu_button("Вид", |ui| {
                        ui.menu_button("Панели инструментов",|ui|self.panels_menu(ui));
                        ui.separator();
                        ui.checkbox(&mut self.show_grid, "Сетка листа");
                        ui.checkbox(&mut self.show_regions, "Границы регионов");
                        ui.checkbox(&mut self.print_preview, "Предпросмотр печати (страницы)");
                        if ui.add_enabled(
                            self.sheet_commands_available(ctx),
                            egui::Button::new("Разрывы и страницы…"),
                        ).clicked() {
                            self.print_preview = true;
                            self.open_sheet_search(SheetSearchMode::PageBreaks);
                            ui.close();
                        }
                        ui.checkbox(&mut self.auto_reload, "Автообновление файла с диска");
                        if ui
                            .add_enabled(
                                self.document.automatic_recalculation && !self.document.input_indices.is_empty(),
                                egui::Button::new("Анимация параметра…"),
                            )
                            .clicked()
                        {
                            let idx = self
                                .selected
                                .filter(|&i| self.document.sheet.editable(i))
                                .unwrap_or(self.document.input_indices[0]);
                            self.open_animation(idx);
                            ui.close();
                        }
                        ui.separator();
                        ui.checkbox(&mut self.show_inputs, "Панель входов и инспектор");
                        ui.separator();
                        if ui.button("Масштаб 100 %").clicked() {
                            self.fit = false;
                            self.zoom = NORMAL_ZOOM;
                            ui.close();
                        }
                        if ui.checkbox(&mut self.fit, "По ширине листа").clicked() {
                            ui.close();
                        }
                    });
                    ui.menu_button("Вставка", |ui| {
                        for (label, kind) in [
                            ("Функции… (Ctrl+E)", formula_catalog::Kind::Function),
                            ("Единицы… (Ctrl+U)", formula_catalog::Kind::Unit),
                            ("Операторы…", formula_catalog::Kind::Operator),
                        ] {
                            if ui.add_enabled(self.catalog_available(), egui::Button::new(label)).clicked() {
                                self.formula_catalog = Some(formula_catalog::Catalog::new(kind));
                                ui.close();
                            }
                        }
                        ui.separator();
                        self.insert_region_menu(ui, None);
                        if ui
                            .add_enabled(
                                self.insertion.is_none(),
                                egui::Button::new("Импорт текста RTF…"),
                            )
                            .clicked()
                        {
                            self.import_rtf_picker();
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Квадратный корень √x").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Sqrt);
                            ui.close();
                        }
                        if ui.button("Матрица 2×2").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Matrix(2, 2));
                            ui.close();
                        }
                        if ui.button("Вектор 3×1").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Matrix(3, 1));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Производная diff(f, x0)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Derivative);
                            ui.close();
                        }
                        if ui.button("Интеграл integ(f, a, b)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::BigOp(
                                list_rs::math_editor::BigOpKind::Integral,
                            ));
                            ui.close();
                        }
                        if ui.button("Сумма isum(f, k0, k1)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::BigOp(
                                list_rs::math_editor::BigOpKind::Sum,
                            ));
                            ui.close();
                        }
                        if ui.button("Произведение iprod(f, k0, k1)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::BigOp(
                                list_rs::math_editor::BigOpKind::Product,
                            ));
                            ui.close();
                        }
                        if ui.button("Поиск корня root(f, x0)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("root"));
                            ui.close();
                        }
                        if ui.button("Корни полинома polyroots(v)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("polyroots"));
                            ui.close();
                        }
                        if ui.button("Система уравнений nsolve(F, x0)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("nsolve"));
                            ui.close();
                        }
                        if ui.button("Минимизация minimize(f, x0)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("minimize"));
                            ui.close();
                        }
                        if ui.button("Максимизация maximize(f, x0)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("maximize"));
                            ui.close();
                        }
                        if ui.button("Блок решения Given … Find").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Raw("Given"));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Программный блок prog(…)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Program(2));
                            ui.close();
                        }
                        if ui.button("Решатель ОДУ odesolve(f, x0, y0, x1)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("odesolve"));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Символьное упрощение simplify(…) ->").clicked()
                        {
                            self.apply_palette_action(math_view::PaletteAction::Call("simplify"));
                            ui.close();
                        }
                        if ui.button("Символьная производная sdiff(f, x) ->").clicked()
                        {
                            self.apply_palette_action(math_view::PaletteAction::Call("sdiff"));
                            ui.close();
                        }
                        if ui.button("Символьное решение ssolve(eq, x) ->").clicked()
                        {
                            self.apply_palette_action(math_view::PaletteAction::Call("ssolve"));
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Собственные значения eigenvals(M)").clicked()
                        {
                            self.apply_palette_action(math_view::PaletteAction::Call("eigenvals"));
                            ui.close();
                        }
                        if ui.button("QR-разложение qr(M)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("qr"));
                            ui.close();
                        }
                        if ui.button("БПФ сигнала fft(v) / ifft(v)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("fft"));
                            ui.close();
                        }
                        if ui.button("Кубический сплайн cspline(vx, vy)").clicked()
                        {
                            self.apply_palette_action(math_view::PaletteAction::Call("cspline"));
                            ui.close();
                        }
                        if ui
                            .button("Полиномиальная регрессия regress(vx, vy, k)")
                            .clicked()
                        {
                            self.apply_palette_action(math_view::PaletteAction::Call("regress"));
                            ui.close();
                        }
                        if ui
                            .button("Нормальное распределение pnorm(x, μ, σ)")
                            .clicked()
                        {
                            self.apply_palette_action(math_view::PaletteAction::Call("pnorm"));
                            ui.close();
                        }
                        if ui.button("Температура Цельсия C(t)").clicked() {
                            self.apply_palette_action(math_view::PaletteAction::Call("C"));
                            ui.close();
                        }
                    });
                    ui.menu_button("Формат", |ui| {
                        if ui.button("Параметры страницы и колонтитулы…").clicked()
                        {
                            self.page_dialog = Some(self.document.page_settings.clone());
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                self.sheet_commands_available(ctx)
                                    && self.selected_text().is_some(),
                                egui::Button::new("Текст и стиль…"),
                            )
                            .clicked()
                        {
                            if let Some((index, _)) = self.selected_text() {
                                self.edit_text(index);
                            }
                            ui.close();
                        }
                        ui.menu_button("Точность результата", |ui| {
                            self.precision_options(ui)
                        });
                        let available = self.sheet_commands_available(ctx);
                        ui.add_enabled_ui(available, |ui| {
                            ui.menu_button("Вывод результатов листа", |ui| self.result_format_options(ui, None));
                            ui.menu_button("Единицы и производные", |ui| self.math_settings_menu(ui));
                        });
                        let formula = self.selected.filter(|&index| {
                            self.selected_ids.len() == 1
                                && self.document.sheet.regions[index].has_formula()
                                && !self.document.sheet.regions[index].visual.properties.protected
                        });
                        ui.add_enabled_ui(available && formula.is_some(), |ui| {
                            ui.menu_button("Вывод выбранного региона", |ui| {
                                if let Some(index) = formula {
                                    self.result_format_options(ui, Some(index));
                                }
                            });
                        });
                    });
                    ui.menu_button("Инструменты", |ui| {
                        let available = self.sheet_commands_available(ctx);
                        let mut automatic = self.document.automatic_recalculation;
                        if ui
                            .add_enabled(available, egui::Checkbox::new(&mut automatic, "Авторасчёт листа"))
                            .on_hover_text("В ручном режиме пересчитывайте регионы клавишей F9 или весь лист через Ctrl+F9")
                            .changed()
                        {
                            self.set_automatic_recalculation(automatic);
                            ui.close();
                        }
                        let selected = self.selected_calculation().filter(|_| available);
                        let region = ui.add_enabled(
                            selected.is_some(),
                            egui::Button::new("Пересчитать регион (F9)"),
                        );
                        if let Some(index) = selected.filter(|_| region.clicked()) {
                            self.recalculate(Recalculation::Region(index));
                            ui.close();
                        }
                        if ui
                            .add_enabled(available, egui::Button::new("Пересчитать лист (Ctrl+F9)"))
                            .clicked()
                        {
                            self.recalculate(Recalculation::Full);
                            ui.close();
                        }
                        if ui
                            .add_enabled(available, egui::Button::new("Пересчитать с записью файлов"))
                            .on_hover_text("WRITECSV, WRITEPRN и APPENDPRN изменяют файлы по путям из формул")
                            .clicked()
                        {
                            self.recalculate(Recalculation::WithFileWrites);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                available && self.document.calculation_pending(),
                                egui::Button::new("Пересчитать ожидающие регионы"),
                            )
                            .on_hover_text("Обновить очередь вычислений и графики")
                            .clicked()
                        {
                            self.recalculate(Recalculation::Pending);
                            ui.close();
                        }
                        ui.checkbox(&mut self.trace_calculations, "Записывать ход пересчёта");
                        if ui
                            .add_enabled(
                                available && self.current_calculation_trace().is_some(),
                                egui::Button::new("Журнал пересчёта…"),
                            )
                            .clicked()
                        {
                            self.open_sheet_search(SheetSearchMode::CalculationTrace);
                            ui.close();
                        }
                        if let Some(index) = self.selected.filter(|_| self.selected_ids.len() == 1)
                        {
                            self.region_calculation_toggle(ui, index, available);
                        }
                        if ui
                            .add_enabled(
                                available && self.document.errors > 0,
                                egui::Button::new("Ошибки формул…"),
                            )
                            .clicked()
                        {
                            self.open_sheet_search(SheetSearchMode::CalculationErrors);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                available && !self.document.sheet.redefinitions().is_empty(),
                                egui::Button::new("Переопределения…"),
                            )
                            .clicked()
                        {
                            self.open_sheet_search(SheetSearchMode::Redefinitions);
                            ui.close();
                        }
                        ui.checkbox(&mut self.warn_redefinitions, "Предупреждать о переопределениях (Ctrl+Shift+R)");
                        ui.separator();
                        if ui.button("Поиск инструментов (Ctrl+K)").clicked() {
                            self.show_palette = true;
                            self.tool_search.request_focus(ctx);
                            ui.close();
                        }
                        ui.separator();
                        for group in tool_ribbon::GROUPS {
                            if ui
                                .button(group.title)
                                .on_hover_text(group.tooltip)
                                .clicked()
                            {
                                self.show_palette = true;
                                self.palette_tab = group.tab;
                                self.ribbon_expanded = true;
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("Символьные операции", |ui| {
                        for item in tool_ribbon::tools_in_group(math_view::PaletteTab::Symbolic) {
                            if item.id.starts_with("sym.")
                                && ui.button(item.name).on_hover_text(item.tooltip).clicked()
                            {
                                self.apply_tool_action(item.action);
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button("Справка", |ui| {
                        self.help_menu(ui);
                    });
                });
            });
    }

    fn help_menu(&mut self, ui: &mut egui::Ui) {
        ui.label(format!("Лист {}", env!("CARGO_PKG_VERSION")));
        ui.separator();
        if ui
            .add_enabled(
                self.catalog_available(),
                egui::Button::new("Справка по формуле (F1)"),
            )
            .clicked()
        {
            self.formula_catalog = Some(formula_catalog::Catalog::help(&self.catalog_help_token()));
            ui.close();
        }
        ui.label("Ctrl+K — поиск инструмента");
        ui.label("Shift+F1 — справка по кнопке математической полосы");
        ui.label("Ctrl+R — перечитать лист с диска, F5 — перечитать подключения");
        ui.label("F2 — правка выбранной формулы");
        ui.label("F9 — пересчёт региона, Ctrl+F9 — пересчёт листа");
        ui.label("Tab и Shift+Tab — переход между полями формулы");
        if ui.button("Открыть пример с графиком").clicked() {
            self.request_open(Open::Demo);
            ui.close();
        }
    }

    fn selected_text(&self) -> Option<(usize, editing::TextStyle)> {
        let index = self.selected?;
        let region = self.document.sheet.regions.get(index)?;
        if region.imported
            || region.visual.graphical
            || self.document.require_region_edit(index).is_err()
            || region.is_page_break()
            || region.label == "Ссылка"
        {
            return None;
        }
        region.text.as_ref()?;
        Some((
            index,
            editing::TextStyle::from_heading_level(region.visual.heading),
        ))
    }

    fn apply_text_format(&mut self, index: usize, format: TextFormat) -> Calc<()> {
        self.document.require_region_edit(index)?;
        let region = &self.document.sheet.regions[index];
        if region.visual.text_format == Some(format) {
            return Ok(());
        }
        let xml = editing::format_text_region(&self.document.xml, &region.source_id, format)?;
        let candidate = self.document.rebuild(&xml, None)?;
        self.record_undo(self.document.snapshot());
        self.document = candidate;
        self.sync_selection_from_ids();
        self.error = None;
        self.status = "Формат текста обновлён".into();
        Ok(())
    }

    fn precision_options(&mut self, ui: &mut egui::Ui) {
        for value in RESULT_PRECISIONS {
            let label =
                value.map_or_else(|| "Авто (12 цифр)".to_owned(), |digits| digits.to_string());
            if ui
                .selectable_label(self.document.precision == value, label)
                .clicked()
            {
                self.apply_precision(value);
                ui.close();
            }
        }
        ui.label("Общий формат — значащие цифры. Десятичный, научный и инженерный — знаки после запятой.");
    }

    fn result_format_options(&mut self, ui: &mut egui::Ui, index: Option<usize>) {
        use editing::ResultDisplayEdit;
        use list_rs::{ResultFormat, ResultRadix};
        let current = if let Some(index) = index {
            self.document.sheet.regions[index].result_format
        } else {
            Some(self.document.sheet.result_format)
        };
        if index.is_some()
            && ui
                .selectable_label(current.is_none(), "Как на листе")
                .clicked()
        {
            if current.is_some() {
                self.apply_result_display(index, ResultDisplayEdit::Format(None));
            }
            ui.close();
            return;
        }
        for mode in ResultFormat::ALL {
            let label = match mode {
                ResultFormat::General => "Общий",
                ResultFormat::Fixed => "Десятичный",
                ResultFormat::Scientific => "Научный",
                ResultFormat::Engineering => "Инженерный",
                ResultFormat::Fraction => "Дробный",
            };
            if ui.selectable_label(current == Some(mode), label).clicked() {
                if current != Some(mode) {
                    self.apply_result_display(index, ResultDisplayEdit::Format(Some(mode)));
                }
                ui.close();
                return;
            }
        }
        ui.separator();
        if let Some(index) = index {
            let region = &self.document.sheet.regions[index];
            let precision = region.result_precision;
            let native_places = region.native_result_decimal_places;
            let menu_label = native_places.map_or_else(
                || "Разрядность региона".to_owned(),
                |digits| format!("Разрядность региона (Mathcad, {digits})"),
            );
            ui.menu_button(menu_label, |ui| {
                for value in std::iter::once(None).chain((1..=15).map(Some)) {
                    let label =
                        value.map_or_else(|| "Как на листе".into(), |digits| digits.to_string());
                    let already_selected = value == precision && native_places.is_none();
                    if ui.selectable_label(already_selected, label).clicked() {
                        if !already_selected {
                            self.apply_result_display(
                                Some(index),
                                ResultDisplayEdit::RegionPrecision(value),
                            );
                        }
                        ui.close();
                        break;
                    }
                }
            });
        }
        let radix = index.map_or(
            Some(self.document.sheet.result_radix.unwrap_or_default()),
            |index| self.document.sheet.regions[index].result_radix,
        );
        ui.menu_button("Основание счисления", |ui| {
            let options = index
                .is_some()
                .then_some(None)
                .into_iter()
                .chain(ResultRadix::ALL.map(Some));
            for value in options {
                let label = match value {
                    None => "Как на листе",
                    Some(ResultRadix::Decimal) => "Десятичное",
                    Some(ResultRadix::Binary) => "Двоичное",
                    Some(ResultRadix::Octal) => "Восьмеричное",
                    Some(ResultRadix::Hexadecimal) => "Шестнадцатеричное",
                };
                if ui.selectable_label(value == radix, label).clicked() {
                    if value != radix {
                        self.apply_result_display(index, ResultDisplayEdit::Radix(value));
                    }
                    ui.close();
                    break;
                }
            }
        });
        let zeros = index.map_or(self.document.sheet.result_trailing_zeros, |index| {
            self.document.sheet.regions[index].result_trailing_zeros
        });
        ui.menu_button("Конечные нули", |ui| {
            for (value, label) in [
                (
                    None,
                    if index.is_some() {
                        "Как на листе"
                    } else {
                        "По формату"
                    },
                ),
                (Some(true), "Показывать"),
                (Some(false), "Убирать"),
            ] {
                if ui.selectable_label(value == zeros, label).clicked() {
                    if value != zeros {
                        self.apply_result_display(index, ResultDisplayEdit::TrailingZeros(value));
                    }
                    ui.close();
                    break;
                }
            }
        });
        let threshold = index.map_or(self.document.sheet.result_exponent_threshold, |index| {
            self.document.sheet.regions[index].result_exponent_threshold
        });
        ui.menu_button("Порог показателя (Общий)", |ui| {
            for value in std::iter::once(None).chain((0..=15).map(Some)) {
                let label = match value {
                    Some(0) => "Научная запись для ненулевых".into(),
                    Some(limit) => format!("|показатель| ≥ {limit}"),
                    None if index.is_some() => "Как на листе".into(),
                    None => "Авто".into(),
                };
                if ui.selectable_label(value == threshold, label).clicked() {
                    if value != threshold {
                        self.apply_result_display(
                            index,
                            ResultDisplayEdit::ExponentThreshold(value),
                        );
                    }
                    ui.close();
                    break;
                }
            }
        });
        let unit = index.map_or(self.document.sheet.result_imaginary_unit, |index| {
            self.document.sheet.regions[index].result_imaginary_unit
        });
        ui.menu_button("Мнимая единица", |ui| {
            let options = if index.is_some() {
                &[(None, "Как на листе"), (Some('i'), "i"), (Some('j'), "j")][..]
            } else {
                &[(Some('i'), "i"), (Some('j'), "j")][..]
            };
            for &(value, label) in options {
                let current = if index.is_some() {
                    unit
                } else {
                    unit.or(Some('i'))
                };
                if ui.selectable_label(value == current, label).clicked() {
                    if value != current {
                        self.apply_result_display(index, ResultDisplayEdit::ImaginaryUnit(value));
                    }
                    ui.close();
                    break;
                }
            }
        });
        let sheet = &self.document.sheet;
        let region = index.map(|index| &sheet.regions[index]);
        let zero = region.map_or(sheet.result_zero_threshold, |region| {
            region.result_zero_threshold
        });
        let complex = region.map_or(sheet.result_complex_threshold, |region| {
            region.result_complex_threshold
        });
        let flags: [(&str, Option<bool>, fn(Option<bool>) -> ResultDisplayEdit); 4] = [
            (
                "Раскрывать вложенные массивы",
                region.map_or(sheet.result_expand_nested, |r| r.result_expand_nested),
                ResultDisplayEdit::ExpandNestedArrays,
            ),
            (
                "Дробные показатели единиц",
                region.map_or(sheet.result_fractional_unit_exponents, |r| {
                    r.result_fractional_unit_exponents
                }),
                ResultDisplayEdit::FractionalUnitExponents,
            ),
            (
                "Единицы в виде дроби",
                region.map_or(sheet.result_format_units, |r| r.result_format_units),
                ResultDisplayEdit::FormatUnits,
            ),
            (
                "Упрощать единицы",
                region.map_or(sheet.result_simplify_units, |r| r.result_simplify_units),
                ResultDisplayEdit::SimplifyUnits,
            ),
        ];
        for (label, current, action) in flags {
            ui.menu_button(label, |ui| {
                for (value, label) in [
                    (None, "По умолчанию"),
                    (Some(true), "Да"),
                    (Some(false), "Нет"),
                ] {
                    if ui.selectable_label(current == value, label).clicked() {
                        self.apply_result_display(index, action(value));
                        ui.close();
                    }
                }
            });
        }
        if let Some(value) = Self::result_threshold_option(ui, "Порог нуля", index.is_some(), zero)
        {
            self.apply_result_display(index, ResultDisplayEdit::ZeroThreshold(value));
        }
        if let Some(value) = Self::result_threshold_option(
            ui,
            "Порог для комплексных чисел",
            index.is_some(),
            complex,
        ) {
            self.apply_result_display(index, ResultDisplayEdit::ComplexThreshold(value));
        }
    }

    fn result_threshold_option(
        ui: &mut egui::Ui,
        label: &str,
        has_parent: bool,
        current: Option<list_rs::ResultThreshold>,
    ) -> Option<Option<list_rs::ResultThreshold>> {
        use list_rs::ResultThreshold;
        let current = if has_parent {
            current
        } else {
            current.or(Some(ResultThreshold::Off))
        };
        ui.menu_button(label, |ui| {
            let imported = current
                .filter(|value| matches!(value, ResultThreshold::Exponent(power) if *power > 15));
            let options = has_parent
                .then_some(None)
                .into_iter()
                .chain([Some(ResultThreshold::Off)])
                .chain((0..=15).map(|value| Some(ResultThreshold::Exponent(value))))
                .chain(imported.map(Some));
            for value in options {
                let label = match value {
                    None => "Как на листе".into(),
                    Some(ResultThreshold::Off) => "Отключён".into(),
                    Some(ResultThreshold::Exponent(value)) => format!("10^−{value}"),
                };
                if ui.selectable_label(value == current, label).clicked() {
                    ui.close();
                    return (value != current).then_some(value);
                }
            }
            None
        })
        .inner
        .flatten()
    }

    fn toolbar(&mut self, ctx: &egui::Context) {
        use command_icons::{button, Icon};

        if !self.show_toolbar {
            return;
        }
        egui::TopBottomPanel::top("toolbar")
            .frame(
                Frame::new()
                    .fill(tool_ribbon::PANEL_DARK)
                    .inner_margin(Margin::symmetric(10, 3)),
            )
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let ready = self.load.is_none();
                    let sheet = self.sheet_commands_available(ctx);
                    if button(ui, Icon::New, "Новый лист (Ctrl+N)", ready) {
                        self.request_open(Open::Blank);
                    }
                    ui.add_enabled_ui(ready, |ui| {
                        ui.menu_button("▾", |ui| {
                            if ui.button("Пустой лист (Ctrl+N)").clicked() {
                                self.request_open(Open::Blank);
                                ui.close();
                            }
                            if ui.button("Пример с графиком").clicked() {
                                self.request_open(Open::Demo);
                                ui.close();
                            }
                        })
                        .response
                        .on_hover_text("Выбрать пустой лист или встроенный пример");
                    });
                    if button(ui, Icon::Open, "Открыть лист (Ctrl+O)", ready) {
                        self.request_open(Open::Picker);
                    }
                    if button(ui, Icon::Save, "Сохранить копию XMCD (Ctrl+S)", ready)
                    {
                        self.save_copy();
                    }
                    if button(ui, Icon::Print, "Печать… (Ctrl+P)", sheet) {
                        self.open_report_export(ReportFormat::Print, ctx);
                    }
                    if button(
                        ui,
                        Icon::ExportPdf,
                        "Экспорт в PDF",
                        ready && self.pdf_export.is_none(),
                    ) {
                        self.open_report_export(ReportFormat::Pdf, ctx);
                    }
                    if button(ui, Icon::Preview, "Предпросмотр печати", ready) {
                        self.print_preview = !self.print_preview;
                    }
                    let text = self.selected_text().filter(|_| sheet);
                    let spell = button(
                        ui,
                        Icon::Spelling,
                        "Орфография выбранного текста",
                        text.is_some(),
                    );
                    if let Some((index, _)) = text.filter(|_| spell) {
                        self.edit_text(index);
                        if let Some(DraftRegion::Text { spellcheck, .. }) =
                            self.insertion.as_mut().map(|insert| &mut insert.draft)
                        {
                            spellcheck.request_open();
                        }
                    }
                    ui.separator();
                    let selected = sheet && !self.selected_ids.is_empty();
                    let editable = sheet && self.selection_is_editable();
                    if button(ui, Icon::Cut, "Вырезать регионы (Ctrl+X)", editable) {
                        self.remove_selected(true, ctx);
                    }
                    if button(ui, Icon::Copy, "Копировать регионы (Ctrl+C)", selected)
                    {
                        self.copy_selected(ctx);
                    }
                    if button(
                        ui,
                        Icon::Paste,
                        "Вставить из системного буфера (Ctrl+V)",
                        sheet,
                    ) {
                        self.paste_system_clipboard(self.position_for_insert(), SheetPaste::Auto);
                    }
                    ui.separator();
                    if button(
                        ui,
                        Icon::Undo,
                        "Отменить (Ctrl+Z)",
                        sheet && !self.undo_stack.is_empty(),
                    ) {
                        self.undo();
                    }
                    if button(
                        ui,
                        Icon::Redo,
                        "Повторить (Ctrl+Y)",
                        sheet && !self.redo_stack.is_empty(),
                    ) {
                        self.redo();
                    }
                    ui.separator();
                    let group_selected = editable && self.selected_ids.len() > 1;
                    if button(
                        ui,
                        Icon::AlignTop,
                        "Выровнять по верхнему краю",
                        group_selected,
                    ) {
                        self.align_selected(true);
                    }
                    if button(
                        ui,
                        Icon::AlignLeft,
                        "Выровнять по левому краю",
                        group_selected,
                    ) {
                        self.align_selected(false);
                    }
                    ui.separator();
                    if button(ui, Icon::Formula, "Вставить формулу", sheet) {
                        self.start_insert(formula_draft(String::new()));
                    }
                    if button(ui, Icon::Text, "Вставить текстовый регион", sheet)
                    {
                        self.start_insert(new_text_draft());
                    }
                    if button(ui, Icon::Graph, "Вставить график X–Y", sheet) {
                        self.apply_tool_action(tool_ribbon::ToolAction::ChartXY);
                    }
                    if button(ui, Icon::Calculate, "Пересчитать лист (Ctrl+F9)", sheet)
                    {
                        self.recalculate(Recalculation::Full);
                    }
                    if button(ui, Icon::Reference, "Подключить лист XMCD", sheet) {
                        self.insert_reference_from_picker();
                    }
                    if button(ui, Icon::Table, "Вставить таблицу данных", sheet)
                    {
                        self.apply_tool_action(tool_ribbon::ToolAction::Table);
                    }
                    if ui.available_size_before_wrap().x < 220. {
                        ui.end_row();
                    } else {
                        ui.separator();
                    }
                    let zoom = self.effective_zoom(self.sheet_width);
                    let caption = if self.fit {
                        "По ширине".to_owned()
                    } else {
                        format!("{:.0} %", zoom / NORMAL_ZOOM * 100.)
                    };
                    egui::ComboBox::from_id_salt("worksheet_zoom")
                        .width(98.)
                        .selected_text(caption)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(self.fit, "По ширине").clicked() {
                                self.fit = true;
                            }
                            ui.separator();
                            for percent in [50, 75, 100, 125, 150, 200] {
                                let value = NORMAL_ZOOM * (percent as f32 / 100.);
                                if ui
                                    .selectable_label(
                                        !self.fit && self.zoom == value,
                                        format!("{percent} %"),
                                    )
                                    .clicked()
                                {
                                    self.fit = false;
                                    self.zoom = value;
                                }
                            }
                            ui.separator();
                            for (label, value) in [
                                ("Уменьшить", (zoom / 1.17).max(0.50)),
                                ("Увеличить", (zoom * 1.17).min(2.8)),
                            ] {
                                if ui.button(label).clicked() {
                                    self.fit = false;
                                    self.zoom = value;
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text("Масштаб листа");
                    ui.menu_button("Справка", |ui| self.help_menu(ui))
                        .response
                        .on_hover_text("Сочетания клавиш и пример с графиком");
                    ui.separator();
                    ui.add(
                        egui::Label::new(
                            RichText::new(&self.document.name).color(tool_ribbon::TEXT_MUTED),
                        )
                        .truncate(),
                    )
                    .on_hover_text(self.document.path.as_deref().map_or_else(
                        || self.document.name.clone(),
                        |path| path.display().to_string(),
                    ));
                });
            });
    }

    fn format_bar(&mut self, ctx: &egui::Context) {
        if !self.show_format_bar {
            return;
        }
        egui::TopBottomPanel::top("format_bar")
            .frame(
                Frame::new()
                    .fill(tool_ribbon::PANEL_SURFACE)
                    .stroke(Stroke::new(1.0_f32, tool_ribbon::BORDER_DARK))
                    .inner_margin(Margin::symmetric(10, 3)),
            )
            .show(ctx, |ui| {
                let show_view_toggles = ui.available_width() >= 780.;
                ui.horizontal_wrapped(|ui| {
                    let text = self
                        .selected_text()
                        .filter(|_| self.sheet_commands_available(ctx));
                    let label = match text.map(|(_, style)| style) {
                        Some(editing::TextStyle::Normal) => "Обычный",
                        Some(editing::TextStyle::Heading1) => "Заголовок 1",
                        Some(editing::TextStyle::Heading2) => "Заголовок 2",
                        None => "Текст и стиль…",
                    };
                    if ui
                        .add_enabled(text.is_some(), egui::Button::new(label))
                        .on_hover_text("Изменить стиль и текст выбранного региона")
                        .on_disabled_hover_text("Выберите текстовый регион на листе")
                        .clicked()
                    {
                        if let Some((index, _)) = text {
                            self.edit_text(index);
                        }
                    }
                    ui.separator();
                    let target = text.and_then(|(index, _)| {
                        self.document.sheet.regions[index]
                            .visual
                            .text_format
                            .map(|format| (index, format))
                    });
                    let mut format = target.map(|(_, format)| format);
                    ui.add_enabled_ui(format.is_some(), |ui| {
                        let font_label = format.map_or("Шрифт", |value| value.font.name());
                        egui::ComboBox::from_id_salt("region_text_font")
                            .width(128.)
                            .selected_text(font_label)
                            .show_ui(ui, |ui| {
                                if let Some(format) = &mut format {
                                    for font in TextFont::OPTIONS {
                                        ui.selectable_value(&mut format.font, font, font.name());
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Шрифт выбранного текста");
                        egui::ComboBox::from_id_salt("region_text_size")
                            .width(48.)
                            .selected_text(
                                format.map_or_else(
                                    || "пт".to_owned(),
                                    |value| value.size.to_string(),
                                ),
                            )
                            .show_ui(ui, |ui| {
                                if let Some(format) = &mut format {
                                    for size in
                                        [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 48, 72]
                                    {
                                        ui.selectable_value(
                                            &mut format.size,
                                            size,
                                            format!("{size} пт"),
                                        );
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Размер шрифта");
                        for (index, label, tip) in [
                            (0, RichText::new("B").strong(), "Полужирный"),
                            (1, RichText::new("I").italics(), "Курсив"),
                            (2, RichText::new("U").underline(), "Подчёркивание"),
                        ] {
                            let selected = format.is_some_and(|value| {
                                [value.bold, value.italic, value.underline][index]
                            });
                            if ui
                                .selectable_label(selected, label)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                if let Some(value) = &mut format {
                                    let field = match index {
                                        0 => &mut value.bold,
                                        1 => &mut value.italic,
                                        _ => &mut value.underline,
                                    };
                                    *field = !*field;
                                }
                            }
                        }
                        ui.separator();
                        for (alignment, label, tip) in [
                            (
                                TextAlignment::Left,
                                "Влево",
                                "Выровнять текст по левому краю",
                            ),
                            (TextAlignment::Center, "Центр", "Выровнять текст по центру"),
                            (
                                TextAlignment::Right,
                                "Вправо",
                                "Выровнять текст по правому краю",
                            ),
                        ] {
                            if ui
                                .selectable_label(
                                    format.is_some_and(|value| value.alignment == alignment),
                                    label,
                                )
                                .on_hover_text(tip)
                                .clicked()
                            {
                                if let Some(value) = &mut format {
                                    value.alignment = alignment;
                                }
                            }
                        }
                    })
                    .response
                    .on_disabled_hover_text("Выберите текстовый регион с однородным оформлением");
                    if let (Some((index, previous)), Some(format)) = (target, format) {
                        if format != previous {
                            if let Err(error) = self.apply_text_format(index, format) {
                                self.error = Some(error);
                            }
                        }
                    }
                    ui.separator();
                    ui.label("Точность");
                    egui::ComboBox::from_id_salt("result_precision")
                        .width(80.)
                        .selected_text(
                            self.document.precision.map_or_else(
                                || "Авто".to_owned(),
                                |digits| format!("{digits} цифр"),
                            ),
                        )
                        .show_ui(ui, |ui| self.precision_options(ui))
                        .response
                        .on_hover_text("Разрядность вывода чисел");
                    if show_view_toggles {
                        ui.separator();
                        ui.toggle_value(&mut self.show_grid, "Сетка")
                            .on_hover_text("Показать сетку листа");
                        ui.toggle_value(&mut self.show_regions, "Регионы")
                            .on_hover_text("Показать границы регионов");
                    }
                });
            });
    }

    fn footer(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status")
            .frame(
                Frame::new()
                    .fill(MENU_BG)
                    .stroke(Stroke::new(1.0_f32, tool_ribbon::BORDER_DARK))
                    .inner_margin(Margin::symmetric(14, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(error) = &self.error {
                        ui.add(
                            egui::Label::new(RichText::new(error).color(ERROR_DARK).size(12.))
                                .truncate(),
                        )
                        .on_hover_text(error);
                    } else {
                        ui.label(
                            RichText::new(&self.status)
                                .color(tool_ribbon::TEXT_MUTED)
                                .size(12.),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let mode = if self.document.automatic_recalculation {
                            "Авто"
                        } else if self.document.calculation_pending() {
                            "Ручной · ждёт пересчёта"
                        } else {
                            "Ручной"
                        };
                        let summary = if self.document.skipped_visual > 0 {
                            format!(
                                "{mode} · {} формул · {} входов · {} ошибок · {} пропущ.",
                                self.document.formulas,
                                self.document.input_indices.len(),
                                self.document.errors,
                                self.document.skipped_visual
                            )
                        } else {
                            format!(
                                "{mode} · {} формул · {} входов · {} ошибок",
                                self.document.formulas,
                                self.document.input_indices.len(),
                                self.document.errors
                            )
                        };
                        ui.label(
                            RichText::new(summary)
                                .color(tool_ribbon::TEXT_MUTED)
                                .size(12.),
                        );
                        if self.document.unsaved {
                            ui.separator();
                            ui.label(
                                RichText::new("Есть изменения")
                                    .color(tool_ribbon::BLUE_ACCENT_BORDER)
                                    .size(12.),
                            );
                        }
                    });
                });
            });
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        if !self.show_inputs {
            return;
        }
        egui::SidePanel::right("inputs")
            .resizable(true)
            .default_width(270.)
            .min_width(215.)
            .frame(
                Frame::new()
                    .fill(tool_ribbon::PANEL_DARK)
                    .stroke(Stroke::new(1.0_f32, tool_ribbon::BORDER_DARK))
                    .inner_margin(Margin::same(12)),
            )
            .show(ctx, |ui| {
                ui.heading(RichText::new("Входные значения").size(16.5));
                ui.add_space(5.);
                if self.document.input_indices.is_empty() {
                    ui.label(
                        RichText::new("В листе нет доступных для изменения входов.")
                            .color(tool_ribbon::TEXT_MUTED)
                            .size(12.),
                    );
                } else {
                    let mut action = None;
                    let item_height = 25.;
                    egui::ScrollArea::vertical()
                        .id_salt(("input_listing", self.generation))
                        .max_height(190.)
                        .auto_shrink([false, true])
                        .show_rows(
                            ui,
                            item_height,
                            self.document.input_indices.len(),
                            |ui, rows| {
                                for row in rows {
                                    let index = self.document.input_indices[row];
                                    let region = &self.document.sheet.regions[index];
                                    let value = self
                                        .document
                                        .sheet
                                        .input_value(index)
                                        .map(display_number)
                                        .unwrap_or_else(|| "—".into());
                                    let unit =
                                        region.visual.input_unit.as_deref().unwrap_or_default();
                                    let label = format!("{}   {} {}", region.label, value, unit);
                                    if ui
                                        .add_sized(
                                            [ui.available_width(), item_height],
                                            egui::Button::selectable(
                                                self.selected == Some(index),
                                                RichText::new(label).size(13.),
                                            ),
                                        )
                                        .clicked()
                                    {
                                        action = Some(index);
                                    }
                                }
                            },
                        );
                    if let Some(index) = action {
                        self.select(index);
                        self.jump = Some(index);
                    }
                }
                ui.add_space(11.);
                ui.separator();
                ui.add_space(8.);
                ui.heading(RichText::new("Выбранный регион").size(16.));
                let Some(index) = self.selected else {
                    ui.label(
                        RichText::new("Выберите формулу или значение на листе.")
                            .size(12.)
                            .color(tool_ribbon::TEXT_MUTED),
                    );
                    return;
                };
                let region = &self.document.sheet.regions[index];
                ui.label(
                    RichText::new(format!("#{} · XMCD {}", index + 1, region.source_id))
                        .size(11.)
                        .color(tool_ribbon::TEXT_MUTED),
                );
                let input = self.document.sheet.editable(index);
                if !region.visual.formula.is_empty() && !input {
                    ui.add_space(7.);
                    ui.label(RichText::new(&region.visual.formula).size(14.));
                }
                let has_formula_editor = region.visual.editor.is_some();
                let can_set_unit = has_formula_editor && !region.visual.function && !input;
                let can_edit_text = region.text.is_some()
                    && !region.visual.graphical
                    && !region.is_page_break()
                    && region.label != "Ссылка";
                if has_formula_editor && ui.button("Править формулу…").on_hover_text("F2").clicked()
                {
                    self.start_formula(index);
                }
                if can_edit_text && ui.button("Править текст…").clicked() {
                    self.edit_text(index);
                }
                if has_formula_editor
                    && self.document.sheet.region_real_matrix(index).is_some()
                    && ui.button("Редактировать таблицу…").clicked()
                {
                    self.open_table_for_region(index);
                }
                if self
                    .document
                    .sheet
                    .export_csv(index, ',', self.document.precision)
                    .is_ok()
                    && ui.button("Экспорт в CSV или PRN…").clicked()
                {
                    self.export_selected_csv();
                }
                if can_set_unit {
                    ui.add_space(6.);
                    let mut set_unit_action: Option<Option<String>> = None;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Ед.:")
                                .size(12.)
                                .color(tool_ribbon::TEXT_MUTED),
                        );
                        let resp = ui.add(
                            TextEdit::singleline(&mut self.unit_entry)
                                .desired_width(82.)
                                .hint_text("kPa, mm, deg"),
                        );
                        if (resp.has_focus() || resp.lost_focus())
                            && ui.input(|i| i.key_pressed(Key::Enter))
                        {
                            let v = self.unit_entry.trim().to_owned();
                            set_unit_action = Some((!v.is_empty()).then_some(v));
                        }
                        if ui
                            .small_button("✓")
                            .on_hover_text("Задать единицу вывода")
                            .clicked()
                        {
                            let v = self.unit_entry.trim().to_owned();
                            set_unit_action = Some((!v.is_empty()).then_some(v));
                        }
                        if ui
                            .add_enabled(
                                self.document.sheet.display_unit_label(index).is_some(),
                                egui::Button::new("×").small(),
                            )
                            .on_hover_text("Сбросить единицу вывода")
                            .clicked()
                        {
                            set_unit_action = Some(None);
                        }
                    });
                    if let Some(unit) = set_unit_action {
                        self.apply_display_unit(index, unit.as_deref());
                    }
                }
                if self.document.plots.contains_key(&index) {
                    if ui.button("Настроить график…").clicked() {
                        self.edit_chart(index);
                    }
                    if let Some(plot) = self.document.plots.get_mut(&index) {
                        ui.add_space(4.);
                        let mut change = None;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Приближение:")
                                    .size(12.)
                                    .color(tool_ribbon::TEXT_MUTED),
                            );
                            if ui.small_button("−").clicked() {
                                change = Some(PlotZoom::Out);
                            }
                            if ui.small_button("+").clicked() {
                                change = Some(PlotZoom::In);
                            }
                            if ui
                                .small_button("1:1")
                                .on_hover_text("Сбросить приближение")
                                .clicked()
                            {
                                change = Some(PlotZoom::Reset);
                            }
                        });
                        if let Some(change) = change {
                            let id = &self.document.sheet.regions[index].source_id;
                            if let Some(zoom) = self
                                .chart_zoom
                                .as_mut()
                                .filter(|zoom| &zoom.region_id == id)
                            {
                                zoom.change_zoom(change);
                            } else {
                                change.apply(&mut plot.viewport, &mut plot.zoom_history);
                            }
                        }
                    }
                }
                if self.document.plots3d.contains_key(&index) {
                    if ui.button("Настроить 3D-график…").clicked() {
                        self.edit_plot3d(index);
                    }
                    let mut new_angles: Option<(f32, f32)> = None;
                    if let Some(plot3d) = self.document.plots3d.get(&index) {
                        if plot3d.spec.mode == editing::Plot3dMode::Surface {
                            let (yaw, pitch) = (plot3d.spec.yaw_deg, plot3d.spec.pitch_deg);
                            ui.add_space(4.);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Ракурс:")
                                        .size(12.)
                                        .color(tool_ribbon::TEXT_MUTED),
                                );
                                if ui.small_button("◀").clicked() {
                                    new_angles = Some((yaw - 15.0, pitch));
                                }
                                if ui.small_button("▶").clicked() {
                                    new_angles = Some((yaw + 15.0, pitch));
                                }
                                if ui.small_button("▲").clicked() {
                                    new_angles = Some((yaw, (pitch + 10.0).min(80.0)));
                                }
                                if ui.small_button("▼").clicked() {
                                    new_angles = Some((yaw, (pitch - 10.0).max(-80.0)));
                                }
                                if ui.small_button("Сброс").clicked() {
                                    new_angles = Some((38.0, 30.0));
                                }
                            });
                        }
                    }
                    if let Some((yaw, pitch)) = new_angles {
                        let _ = self.document.save_plot3d_angle(index, yaw, pitch);
                    }
                }
                if input {
                    ui.add_space(10.);
                    ui.label(
                        RichText::new("Enter в поле на листе применяет число.")
                            .size(12.)
                            .color(tool_ribbon::TEXT_MUTED),
                    );
                    if ui
                        .add_enabled(
                            self.document.sheet.edited(index),
                            egui::Button::new("Вернуть исходное"),
                        )
                        .clicked()
                    {
                        self.apply(index, true);
                    }
                    if ui.button("Анимировать параметр…").clicked() {
                        self.open_animation(index);
                    }
                }
                if !self.details.is_empty() {
                    ui.add_space(7.);
                    egui::ScrollArea::both()
                        .id_salt(("details", self.generation, index))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&self.details).monospace().size(13.),
                                )
                                .wrap(),
                            );
                        });
                }
            });
    }

    fn workspace(&mut self, ctx: &egui::Context) {
        let mut scroll_source = egui::scroll_area::ScrollSource::ALL;
        if let Some(zoom) = &mut self.chart_zoom {
            zoom.transform = None;
            scroll_source.drag = !zoom.selecting;
            scroll_source.scroll_bar = zoom.drag.is_none();
            scroll_source.mouse_wheel = zoom.drag.is_none();
        }
        egui::CentralPanel::default()
            .frame(Frame::new().fill(tool_ribbon::SHELL_BG))
            .show(ctx, |ui| {
                let redefinitions = if self.warn_redefinitions { self.document.sheet.redefinitions().len() } else { 0 };
                if self.document.errors > 0 || self.document.skipped_visual > 0 || redefinitions > 0 {
                    let (banner_bg, banner_border, banner_ink) = if self.document.errors > 0 {
                        (
                            Color32::from_rgb(76, 28, 36),
                            ERROR_DARK,
                            Color32::from_rgb(255, 214, 210),
                        )
                    } else {
                        (
                            Color32::from_rgb(66, 52, 22),
                            WARN_DARK,
                            Color32::from_rgb(255, 236, 179),
                        )
                    };
                    let mut parts = Vec::new();
                    if self.document.errors > 0 {
                        parts.push(format!(
                            "Ошибки формул: {} (результаты зависимых расчётов могут быть недостоверны)",
                            self.document.errors
                        ));
                    }
                    if self.document.skipped_visual > 0 {
                        parts.push(format!(
                            "Пропущено визуальных блоков: {} (не влияют на расчёт)",
                            self.document.skipped_visual
                        ));
                    }
                    Frame::new()
                        .fill(banner_bg)
                        .stroke(Stroke::new(1.0_f32, banner_border))
                        .inner_margin(Margin::symmetric(14, 5))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if self.document.errors > 0
                                    && ui
                                        .add_enabled(
                                            self.sheet_commands_available(ctx),
                                            egui::Button::new("Показать ошибки…"),
                                        )
                                        .clicked()
                                {
                                    self.open_sheet_search(SheetSearchMode::CalculationErrors);
                                }
                                if redefinitions > 0
                                    && ui.add_enabled(
                                        self.sheet_commands_available(ctx),
                                        egui::Button::new(format!("Переопределения ({redefinitions})…")),
                                    ).clicked()
                                {
                                    self.open_sheet_search(SheetSearchMode::Redefinitions);
                                }
                                if !parts.is_empty() {
                                    ui.label(
                                        RichText::new(parts.join(" · "))
                                            .size(12.)
                                            .color(banner_ink),
                                    );
                                }
                            });
                        });
                }
                self.sheet_width = ui.available_width();
                let zoom = self.effective_zoom(self.sheet_width);
                egui::ScrollArea::both()
                    .id_salt(("sheet_view", self.generation))
                    .auto_shrink([false, false])
                    .scroll_source(scroll_source)
                    .show_viewport(ui, |ui, viewport| self.paper(ui, zoom, viewport.size()));
            });
        if let Some(zoom) = &mut self.chart_zoom {
            if zoom.transform.is_none() {
                zoom.drag = None;
            }
        }
    }

    fn effective_zoom(&self, width: f32) -> f32 {
        if !self.fit {
            return self.zoom;
        }
        (width / self.document.extent.x).clamp(0.50, NORMAL_ZOOM)
    }

    fn inline_formula_size(ui: &egui::Ui, draft: &DraftRegion, zoom: f32) -> Option<egui::Vec2> {
        let DraftRegion::Formula {
            math,
            text_mode,
            text,
        } = draft
        else {
            return None;
        };
        if *text_mode {
            let font = FontId::monospace(15.);
            let width = ui
                .painter()
                .layout_no_wrap(text.clone(), font, INK)
                .rect
                .width();
            Some(vec2((width + 32.).clamp(240., 540.), 27.))
        } else {
            let metrics =
                math_view::measure_slot(ui.painter(), &math.root, inline_font_size(zoom), true);
            Some(vec2(
                (metrics.width + 26.).max(190.),
                (metrics.height() + 14.).max(30.),
            ))
        }
    }

    fn paper_size(&self, ui: &egui::Ui, zoom: f32, viewport: egui::Vec2) -> egui::Vec2 {
        let potential = self.insertion.as_ref().map(|draft| draft.at).or(self.caret);
        let mut page_size = (self.document.extent * zoom).max(viewport);
        if self.print_preview {
            if let Some(paper) = self.document.page_settings.paper {
                page_size.x = page_size.x.max((paper.content_points().0 + 50.) * zoom);
            }
        }
        if let Some(point) = potential {
            let offset = (point - self.document.origin + vec2(25., 26.)) * zoom;
            if let Some(size) = self
                .insertion
                .as_ref()
                .and_then(|entry| Self::inline_formula_size(ui, &entry.draft, zoom))
            {
                page_size = page_size.max(offset + (size + vec2(48., 64.)).max(vec2(415., 0.)));
            } else {
                page_size = page_size.max(offset + vec2(28., 100.));
            }
        }
        page_size
    }

    fn sheet_position(&self, page: Rect, zoom: f32, point: Pos2) -> Pos2 {
        let position = self.document.origin + (point - page.min) / zoom - vec2(25., 26.);
        position.max(Pos2::ZERO)
    }

    fn resize_handle(&mut self, ui: &mut egui::Ui, zoom: f32, regions: &[(usize, Rect)]) -> bool {
        let target = self
            .selected
            .filter(|_| self.selected_ids.len() == 1 && self.insertion.is_none())
            .and_then(|index| regions.iter().find(|(i, _)| *i == index).copied());
        let Some((index, rect)) = target else {
            self.resize_drag = None;
            return false;
        };
        let region = &self.document.sheet.regions[index];
        let plot =
            self.document.plots.contains_key(&index) || self.document.plots3d.contains_key(&index);
        let text = region.text.is_some()
            && !region.visual.graphical
            && !region.is_page_break()
            && region.label != "Ссылка";
        if self.document.require_region_edit(index).is_err()
            || (!plot && !text && !self.document.images.contains_key(&index))
        {
            self.resize_drag = None;
            return false;
        }
        let id = region.source_id.clone();
        let min_width = if region.text.is_some() { 80. } else { 240. };
        let min_size = vec2(min_width, if plot { 120. } else { 23. });
        let handle = Rect::from_center_size(rect.right_bottom() - vec2(5., 5.), vec2(12., 12.));
        let response = ui
            .interact(
                handle,
                egui::Id::new(("resize_region", self.generation, &id)),
                Sense::drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeNwSe)
            .on_hover_text("Изменить размер региона");
        ui.painter().rect_filled(handle.shrink(2.), 2., ACCENT);
        if response.drag_started_by(egui::PointerButton::Primary) {
            if let Some(start_pointer) = ui.input(|input| input.pointer.press_origin()) {
                self.resize_drag = Some(ResizeDrag {
                    id: id.clone(),
                    start_size: rect.size() / zoom,
                    start_pointer,
                });
            }
        }
        let Some(drag) = self.resize_drag.as_ref().filter(|drag| drag.id == id) else {
            return false;
        };
        let pointer = ui
            .input(|input| input.pointer.latest_pos())
            .unwrap_or(drag.start_pointer);
        let delta = (pointer - drag.start_pointer) / zoom;
        let size = (drag.start_size + delta)
            .max(min_size)
            .min(egui::Vec2::splat(editing::MAX_REGION_COORDINATE));
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
        ui.painter().rect_stroke(
            Rect::from_min_size(rect.min, size * zoom),
            2.,
            Stroke::new(1_f32, ACCENT),
            StrokeKind::Inside,
        );
        if !ui.input(|input| input.pointer.primary_down()) {
            if delta.length() >= 1. && size != drag.start_size {
                self.resize_selected_region(&id, size);
            }
            self.resize_drag = None;
            ui.ctx().request_repaint();
        }
        true
    }

    fn area_bar(&self, page: Rect, zoom: f32, top: f32) -> Rect {
        let y = page.top() + (top - self.document.origin.y + 20.) * zoom;
        Rect::from_min_max(
            Pos2::new(page.left() + 10., y),
            Pos2::new(page.right() - 10., y + 20. * zoom),
        )
    }

    fn area_toggle_id(&self, id: &str) -> egui::Id {
        egui::Id::new(("area_toggle", self.generation, id))
    }

    fn focused_area(&self, ctx: &egui::Context) -> Option<&editing::AreaSpec> {
        let id = ctx.memory(|memory| memory.focused())?;
        self.document
            .areas
            .iter()
            .find(|area| self.area_toggle_id(&area.id) == id)
    }

    fn toggle_area(&mut self, ctx: &egui::Context, id: &str) {
        let before = self.document.snapshot();
        if self.document.toggle_area(id).is_ok() {
            self.record_undo(before);
            ctx.request_repaint();
        }
    }

    fn set_area_lock(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        options: Option<editing::AreaLockOptions>,
        password: &str,
    ) -> Calc<()> {
        let xml = editing::set_area_lock_with_password(&self.document.xml, id, options, password)?;
        if xml != self.document.xml {
            let candidate = self.document.rebuild(&xml, None)?;
            let before = self.document.snapshot();
            self.document = candidate;
            self.record_undo(before);
            self.error = None;
            self.status = if options.is_some() {
                "Область заблокирована"
            } else {
                "Область разблокирована"
            }
            .into();
            ctx.memory_mut(|memory| memory.request_focus(self.area_toggle_id(id)));
            ctx.request_repaint();
        }
        Ok(())
    }

    fn sheet_menu_id(&self) -> egui::Id {
        egui::Id::new(("sheet_context_menu", self.generation))
    }

    fn sheet_context_menu(
        &mut self,
        ui: &mut egui::Ui,
        page: Rect,
        zoom: f32,
        regions: &[(usize, Rect)],
        clicked_link: Option<(usize, WebLink)>,
    ) {
        let id = self.sheet_menu_id();
        if self.insertion.is_some()
            || self.reload_pending
            || self.load.is_some()
            || self.editor.is_some()
            || self.table_editor.is_some()
            || self.region_search.is_some()
            || self.file_dialog.is_some()
            || self.page_dialog.is_some()
            || self.report_dialog.is_some()
            || self.area_dialog.is_some()
            || self.area_lock_dialog.is_some()
            || self.animation.is_some()
        {
            egui::Popup::close_id(ui.ctx(), id);
            return;
        }

        if egui::Popup::is_id_open(ui.ctx(), id) {
            let menu = ui.ctx().data(|data| data.get_temp::<SheetMenu>(id));
            if let Some(SheetMenu {
                target: SheetMenuTarget::Area(area_id),
                ..
            }) = menu
            {
                if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape)) {
                    egui::Popup::close_id(ui.ctx(), id);
                    ui.ctx()
                        .memory_mut(|memory| memory.request_focus(self.area_toggle_id(&area_id)));
                    return;
                }
            }
        }

        let visible = page.intersect(ui.clip_rect());
        if !visible.is_positive() {
            return;
        }
        let context_click = ui
            .input(|i| {
                i.pointer
                    .button_clicked(egui::PointerButton::Secondary)
                    .then(|| i.pointer.interact_pos())
                    .flatten()
            })
            .filter(|pos| visible.contains(*pos) && ui.rect_contains_pointer(visible));
        let context_key = !self.tool_search.is_blocking_sheet(ui.ctx())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, Key::F10));
        if let Some(anchor) = context_click {
            let target = clicked_link
                .map(|(index, link)| SheetMenuTarget::Link {
                    region_id: self.document.sheet.regions[index].source_id.clone(),
                    link,
                })
                .or_else(|| {
                    regions
                        .iter()
                        .rev()
                        .find(|(_, rect)| rect.contains(anchor))
                        .map(|(index, _)| {
                            SheetMenuTarget::Region(
                                self.document.sheet.regions[*index].source_id.clone(),
                            )
                        })
                })
                .or_else(|| {
                    self.document
                        .areas
                        .iter()
                        .rev()
                        .find(|area| self.area_bar(page, zoom, area.top).contains(anchor))
                        .map(|area| SheetMenuTarget::Area(area.id.clone()))
                })
                .unwrap_or(SheetMenuTarget::Blank);
            let menu = SheetMenu {
                anchor,
                at: self.sheet_position(page, zoom, anchor),
                target,
            };
            ui.ctx().data_mut(|data| data.insert_temp(id, menu));
            egui::Popup::open_id(ui.ctx(), id);
        } else if context_key {
            let (anchor, target) = if let Some(area) = self.focused_area(ui.ctx()) {
                (
                    self.area_bar(page, zoom, area.top).left_bottom(),
                    SheetMenuTarget::Area(area.id.clone()),
                )
            } else if let Some((index, rect)) =
                regions.iter().find(|(i, _)| Some(*i) == self.selected)
            {
                (
                    rect.left_bottom(),
                    SheetMenuTarget::Region(self.document.sheet.regions[*index].source_id.clone()),
                )
            } else {
                (
                    page.min
                        + ((self.position_for_insert() - self.document.origin) + vec2(25., 26.))
                            * zoom,
                    SheetMenuTarget::Blank,
                )
            };
            let menu = SheetMenu {
                anchor: anchor.clamp(visible.min, visible.max),
                at: self.position_for_insert(),
                target,
            };
            ui.ctx().data_mut(|data| data.insert_temp(id, menu));
            egui::Popup::open_id(ui.ctx(), id);
        }
        if !egui::Popup::is_id_open(ui.ctx(), id) {
            return;
        }
        let Some(menu) = ui.ctx().data(|data| data.get_temp::<SheetMenu>(id)) else {
            return;
        };
        egui::Popup::new(id, ui.ctx().clone(), menu.anchor, ui.layer_id())
            .open_memory(None)
            .kind(egui::PopupKind::Menu)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .layout(egui::Layout::top_down_justified(Align::Min))
            .style(egui::containers::menu::menu_style)
            .show(|ui| self.sheet_menu_items(ui, &menu));
    }

    fn sheet_menu_items(&mut self, ui: &mut egui::Ui, menu: &SheetMenu) {
        let index = match &menu.target {
            SheetMenuTarget::Blank => None,
            SheetMenuTarget::Region(id) => self.document.by_id(id).ok(),
            SheetMenuTarget::Link { region_id, link } => {
                let Ok(index) = self.document.by_id(region_id) else {
                    return;
                };
                if Self::text_link_menu_items(ui, link) {
                    return;
                }
                ui.separator();
                Some(index)
            }
            SheetMenuTarget::Area(id) => {
                if let Some(area) = self.document.areas.iter().find(|area| &area.id == id) {
                    let copy_allowed = !self.document.areas.iter().any(|other| {
                        other.id != *id && other.intersects_band(area.top, area.bottom)
                    });
                    let cut_allowed = copy_allowed
                        && !area.locked
                        && !self.document.sheet.regions.iter().any(|region| {
                            !region.imported
                                && region.visual.properties.protected
                                && area.contains_top(region.visual.top)
                        });
                    if ui
                        .add_enabled(cut_allowed, egui::Button::new("Вырезать область"))
                        .clicked()
                    {
                        ui.close();
                        self.copy_area_to_clipboard(ui.ctx(), id, true);
                    } else if ui
                        .add_enabled(copy_allowed, egui::Button::new("Копировать область"))
                        .clicked()
                    {
                        ui.close();
                        self.copy_area_to_clipboard(ui.ctx(), id, false);
                    } else if ui
                        .add_enabled(!area.locked, egui::Button::new("Свойства области…"))
                        .clicked()
                    {
                        ui.close();
                        self.area_dialog = Some(AreaDialog::for_area(area));
                    } else if ui
                        .button(if area.locked {
                            "Разблокировать область"
                        } else {
                            "Блокировать область"
                        })
                        .clicked()
                    {
                        let locked = !area.locked;
                        ui.close();
                        if locked || area.requires_password() {
                            self.area_lock_dialog = Some(AreaLockDialog::new(
                                id.clone(),
                                locked.then(editing::AreaLockOptions::default),
                            ));
                        } else if let Err(error) = self.set_area_lock(ui.ctx(), id, None, "") {
                            self.error = Some(error);
                        }
                    } else if ui
                        .add_enabled(
                            area.can_toggle(),
                            egui::Button::new(if area.collapsed {
                                "Развернуть область"
                            } else {
                                "Свернуть область"
                            }),
                        )
                        .clicked()
                    {
                        ui.close();
                        self.toggle_area(ui.ctx(), id);
                    }
                }
                return;
            }
        };
        let editable = index.is_some_and(|index| {
            if self.is_selected_index(index) {
                self.selection_is_editable()
            } else {
                self.document.require_region_edit(index).is_ok()
            }
        });
        if ui
            .add_enabled(editable, egui::Button::new("Вырезать"))
            .clicked()
        {
            ui.close();
            if let Some(index) = index {
                self.select_for_menu(index);
                self.remove_selected(true, ui.ctx());
            }
            return;
        }
        if ui
            .add_enabled(index.is_some(), egui::Button::new("Копировать"))
            .clicked()
        {
            ui.close();
            if let Some(index) = index {
                self.select_for_menu(index);
                self.copy_selected(ui.ctx());
            }
            return;
        }
        if ui.button("Вставить").clicked() {
            ui.close();
            self.paste_system_clipboard(menu.at, SheetPaste::Auto);
            return;
        }
        ui.menu_button("Специальная вставка", |ui| {
            self.special_paste_menu(ui, menu.at)
        });
        ui.separator();

        let Some(index) = index else {
            ui.menu_button("Вставить регион", |ui| {
                self.insert_region_menu(ui, Some(menu.at))
            });
            if ui.button("Вставить пустую строку").clicked() {
                ui.close();
                self.shift_sheet_row(menu.at.y, true);
                return;
            }
            if ui.button("Удалить пустую строку").clicked() {
                ui.close();
                self.shift_sheet_row(menu.at.y, false);
            }
            return;
        };
        let group = self.is_selected_index(index) && self.selected_ids.len() > 1;
        if !group
            && self.region_calculation_toggle(ui, index, self.sheet_commands_available(ui.ctx()))
        {
            return;
        }
        let label = if group {
            "Свойства регионов…"
        } else {
            "Свойства региона…"
        };
        if ui.button(label).clicked() {
            let region = &self.document.sheet.regions[index];
            self.region_properties = Some(RegionPropertiesDialog {
                ids: if group {
                    self.selected_ids.clone()
                } else {
                    vec![region.source_id.clone()]
                },
                draft: region.visual.properties.clone(),
                common: CommonRegionProperties::default(),
                error: None,
            });
            ui.close();
            return;
        }
        if !group {
            let region = &self.document.sheet.regions[index];
            if matches!(menu.target, SheetMenuTarget::Region(_)) {
                if let Some(rich) = &region.visual.rich_text {
                    let mut links = Vec::new();
                    for link in rich
                        .paragraphs()
                        .flat_map(|paragraph| paragraph.runs)
                        .filter_map(|run| run.link)
                    {
                        if !links.contains(&link) {
                            links.push(link);
                        }
                    }
                    match links.as_slice() {
                        [] => {}
                        [link] => {
                            if Self::text_link_menu_items(ui, link) {
                                return;
                            }
                        }
                        _ => {
                            ui.menu_button("Ссылки текста", |ui| {
                                for link in links {
                                    ui.menu_button(link.as_str(), |ui| {
                                        Self::text_link_menu_items(ui, link);
                                    });
                                }
                            });
                        }
                    }
                }
            }
            let target = &region.visual.properties.link;
            if !target.is_empty() && ui.button(format!("Перейти к региону #{target}")).clicked()
            {
                let target = target.clone();
                ui.close();
                if let Err(error) = self.follow_region_link(&target) {
                    self.error = Some(error);
                }
                return;
            }
            if let Some(image) = self.document.images.get(&index) {
                if ui
                    .add_enabled(
                        self.document.require_region_edit(index).is_ok(),
                        egui::Button::new(format!(
                            "Исходный размер · {} × {}",
                            image.width, image.height
                        )),
                    )
                    .clicked()
                {
                    ui.close();
                    self.restore_image_size(index);
                    return;
                }
            }
        }
        if group {
            ui.add_enabled_ui(editable, |ui| {
                ui.menu_button("Выровнять", |ui| {
                    if ui.button("По верхнему краю").clicked() {
                        ui.close();
                        self.align_selected(true);
                    }
                    if ui.button("По левому краю").clicked() {
                        ui.close();
                        self.align_selected(false);
                    }
                });
            });
            if ui
                .add_enabled(editable, egui::Button::new("Раздвинуть перекрытия вниз"))
                .clicked()
            {
                ui.close();
                self.separate_selected_overlaps();
                return;
            }
        } else if let Err(message) = self.document.require_region_edit(index) {
            ui.label(message);
        } else if self.document.plots.contains_key(&index) {
            if ui.button("Формат…").clicked() {
                ui.close();
                self.edit_chart(index);
            }
            if ui
                .add_enabled(
                    self.chart_has_curves(index),
                    egui::Button::new("Трассировка…"),
                )
                .clicked()
            {
                ui.close();
                self.open_chart_trace(index);
            }
            if ui
                .add_enabled(self.chart_has_curves(index), egui::Button::new("Масштаб…"))
                .clicked()
            {
                ui.close();
                self.open_chart_zoom(index);
            }
        } else if self.document.plots3d.contains_key(&index) {
            if ui.button("Формат 3D-графика…").clicked() {
                ui.close();
                self.edit_plot3d(index);
            }
        } else {
            let region = &self.document.sheet.regions[index];
            let editable_text = region.text.is_some()
                && !region.visual.graphical
                && !region.is_page_break()
                && region.label != "Ссылка";
            let editable_formula =
                region.visual.editor.as_ref().is_some_and(|editor| {
                    !editor.native_symbolic_commands && editor.source.is_some()
                });
            let table = (editable_formula || region.visual.native_input_table)
                && self.document.sheet.region_table(index).is_some();
            let output_table = region.visual.native_output_table
                && self
                    .document
                    .sheet
                    .output_table_preview(index, None, 1, 1)
                    .is_some();
            if editable_text && ui.button("Текст и оформление…").clicked() {
                ui.close();
                self.edit_text(index);
            }
            if editable_formula && ui.button("Изменить формулу").clicked() {
                ui.close();
                self.start_formula_inline(index);
            }
            if table && !output_table && ui.button("Изменить таблицу…").clicked() {
                ui.close();
                self.open_table_for_region(index);
            }
            if (table || output_table) && ui.button("Вывод в файл CSV или PRN…").clicked()
            {
                ui.close();
                self.select_for_menu(index);
                self.export_selected_csv();
            }
        }
        if ui
            .add_enabled(
                editable,
                egui::Button::new(if group {
                    "Удалить регионы"
                } else {
                    "Удалить регион"
                }),
            )
            .clicked()
        {
            ui.close();
            self.select_for_menu(index);
            self.remove_selected(false, ui.ctx());
        }
    }

    fn text_link_menu_items(ui: &mut egui::Ui, link: &WebLink) -> bool {
        if ui.button("Открыть ссылку").clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(link.as_str()));
            ui.close();
            return true;
        }
        if ui.button("Копировать адрес ссылки").clicked() {
            ui.ctx().copy_text(link.as_str().to_owned());
            ui.close();
            return true;
        }
        false
    }

    fn select_for_menu(&mut self, index: usize) {
        if !self.is_selected_index(index) {
            self.select(index);
        }
    }

    fn restore_image_size(&mut self, index: usize) {
        let Some(image) = self.document.images.get(&index) else {
            return;
        };
        let size = vec2(image.width as f32, image.height as f32);
        let id = self.document.sheet.regions[index].source_id.clone();
        self.resize_selected_region(&id, size);
    }

    fn follow_region_link(&mut self, target: &str) -> Calc<()> {
        let index = self.document.by_id(target)?;
        let top = self.document.sheet.regions[index].visual.top;
        let mut xml = self.document.xml.clone();
        for area in &self.document.areas {
            if area.collapsed && top >= area.top && top <= area.bottom {
                xml = editing::toggle_area(&xml, &area.id)?;
            }
        }
        if xml != self.document.xml {
            let before = self.document.snapshot();
            self.document = self.document.rebuild(&xml, None)?;
            self.record_undo(before);
        }
        let index = self.document.by_id(target)?;
        self.select(index);
        self.jump = Some(index);
        self.error = None;
        Ok(())
    }

    fn apply_region_properties(&mut self, dialog: &RegionPropertiesDialog) -> Calc<()> {
        let xml = if dialog.ids.len() == 1 {
            let mut draft = dialog.draft.clone();
            let link = draft.link.trim();
            draft.link = link.strip_prefix('#').unwrap_or(link).trim().to_owned();
            editing::set_region_properties(&self.document.xml, &dialog.ids[0], &draft)?
        } else {
            let mut updates = Vec::with_capacity(dialog.ids.len());
            for id in &dialog.ids {
                let index = self.document.by_id(id)?;
                let mut properties = self.document.sheet.regions[index].visual.properties.clone();
                dialog.common.apply(&mut properties, &dialog.draft);
                updates.push((id.as_str(), properties));
            }
            editing::set_region_properties_many(
                &self.document.xml,
                updates.iter().map(|(id, props)| (*id, props)),
            )?
        };
        if xml != self.document.xml {
            let before = self.document.snapshot();
            self.document = self.document.rebuild(&xml, None)?;
            self.record_undo(before);
            self.sync_selection_from_ids();
            self.status = format!("Обновлены свойства регионов: {}", dialog.ids.len());
            self.error = None;
        }
        Ok(())
    }

    fn region_properties_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.region_properties.take() else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("region_properties")).show(ctx, |ui| {
            ui.set_width(340.);
            let group = dialog.ids.len() > 1;
            if group {
                ui.heading(format!("Свойства регионов · {}", dialog.ids.len()));
                ui.label("Отметьте свойства, которые нужно изменить.");
            } else {
                ui.heading(format!("Свойства региона #{}", dialog.ids[0]));
                ui.label("Тег");
                ui.add(TextEdit::singleline(&mut dialog.draft.tag).desired_width(f32::INFINITY));
                ui.label("Ссылка на регион (#ID)");
                ui.add(TextEdit::singleline(&mut dialog.draft.link).desired_width(f32::INFINITY));
                ui.label("Примечание");
                ui.add(
                    TextEdit::multiline(&mut dialog.draft.note)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                ui.collapsing("Метаданные", |ui| {
                    ui.add(
                        TextEdit::multiline(&mut dialog.draft.metadata)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .hint_text("Ключ=значение"),
                    );
                });
            }
            if group {
                ui.checkbox(&mut dialog.common.background, "Изменить фон");
            }
            ui.add_enabled_ui(!group || dialog.common.background, |ui| {
                ui.horizontal(|ui| {
                    let mut custom = dialog.draft.background.is_some();
                    if ui.checkbox(&mut custom, "Цвет фона").changed() {
                        dialog.draft.background = custom.then_some([255, 248, 214]);
                    }
                    if let Some(color) = &mut dialog.draft.background {
                        ui.color_edit_button_srgb(color);
                    }
                });
            });
            for (enabled, value, label) in [
                (
                    &mut dialog.common.border,
                    &mut dialog.draft.border,
                    "Показывать границу",
                ),
                (
                    &mut dialog.common.highlight,
                    &mut dialog.draft.highlight,
                    "Выделять цветом",
                ),
                (
                    &mut dialog.common.protected,
                    &mut dialog.draft.protected,
                    "Защитить от правки",
                ),
            ] {
                ui.horizontal(|ui| {
                    if group {
                        ui.checkbox(enabled, "Изменить");
                    }
                    ui.add_enabled(!group || *enabled, egui::Checkbox::new(value, label));
                });
            }
            if let Some(error) = &dialog.error {
                ui.label(RichText::new(error).color(ERROR_DARK));
            }
            ui.horizontal(|ui| {
                (
                    ui.button("Применить").clicked(),
                    ui.button("Отмена").clicked(),
                )
            })
            .inner
        });
        if response.inner.1 || response.should_close() {
            return;
        }
        if response.inner.0 {
            match self.apply_region_properties(&dialog) {
                Ok(()) => return,
                Err(error) => dialog.error = Some(error),
            }
        }
        self.region_properties = Some(dialog);
    }

    fn paper(&mut self, ui: &mut egui::Ui, zoom: f32, viewport: egui::Vec2) {
        let zoom_selecting = self.chart_zoom.as_ref().is_some_and(|zoom| zoom.selecting);
        if zoom_selecting {
            // Handle zoom input using the raw mouse-down and release coordinates, while
            // preventing the sheet widgets from reacting to those same pointer events.
            ui.disable();
            ui.set_opacity(1.);
        }
        let (page, _) = ui.allocate_exact_size(self.paper_size(ui, zoom, viewport), Sense::hover());
        if let Some(top) = self.jump_page.take() {
            let y = page.top() + (top - self.document.origin.y + 26.) * zoom;
            ui.scroll_to_rect(
                Rect::from_min_size(Pos2::new(ui.clip_rect().left(), y), vec2(1., 1.)),
                Some(Align::Min),
            );
        }
        let painter = ui.painter();
        painter.rect_filled(page, 0., PAPER);
        if self.show_grid {
            let step = (24. * zoom).max(12.);
            let grid_clip = page.intersect(ui.clip_rect());
            if grid_clip.is_positive() {
                let start_x = page.left()
                    + (((grid_clip.left() - page.left()) / step).floor().max(1.) * step);
                let start_y =
                    page.top() + (((grid_clip.top() - page.top()) / step).floor().max(1.) * step);
                let mut y = start_y;
                while y < grid_clip.bottom() - 4. {
                    let mut x = start_x;
                    while x < grid_clip.right() - 4. {
                        painter.circle_filled(Pos2::new(x, y), 0.9, GRID_DOT);
                        x += step;
                    }
                    y += step;
                }
            }
        }
        let sheet_response = ui.interact(
            page,
            egui::Id::new(("paper", self.generation)),
            Sense::click_and_drag(),
        );
        if self.document.sheet.regions.is_empty()
            && self.insertion.is_none()
            && self.caret.is_none()
        {
            ui.painter().text(
                page.left_top() + vec2(37., 39.),
                egui::Align2::LEFT_TOP,
                "Щёлкните на листе и начните вводить формулу",
                FontId::proportional(17.),
                MUTED,
            );
            ui.painter().text(
                page.left_top() + vec2(37., 67.),
                egui::Align2::LEFT_TOP,
                "Для начала введите x := 2, затем на строке ниже x^2 =",
                FontId::proportional(13.),
                MUTED,
            );
        }
        if let Some(at) = self.caret.filter(|_| self.insertion.is_none()) {
            let pixel = page.min + ((at - self.document.origin) + vec2(25., 26.)) * zoom;
            let stroke = Stroke::new(1.4_f32, CROSSHAIR);
            ui.painter()
                .line_segment([pixel - vec2(6., 0.), pixel + vec2(7., 0.)], stroke);
            ui.painter()
                .line_segment([pixel - vec2(0., 6.), pixel + vec2(0., 7.)], stroke);
        }
        if let Some(drag) = &mut self.drag {
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                drag.update(pos, zoom);
            }
        }
        let mut next: Option<(usize, bool)> = None;
        let mut submit = None;
        let mut edit_region: Option<(usize, u8)> = None;
        let mut drag_start: Option<(usize, Pos2)> = None;
        let mut screen_rects: Vec<(usize, Rect)> = Vec::with_capacity(self.document.rects.len());
        let mut clicked_link = None;
        let clip = ui.clip_rect();
        let ctrl_held = ui.input(|i| i.modifiers.ctrl);
        // Draw collapsible area bars and collect toggle/delete actions
        let mut toggle_area_id: Option<String> = None;
        let mut delete_area_id: Option<String> = None;
        for area in &self.document.areas {
            let bar = self.area_bar(page, zoom, area.top);
            let y_bot = page.min.y + ((area.bottom - self.document.origin.y) + 26.) * zoom;
            if area.display.show_border && !area.collapsed && y_bot > bar.bottom() {
                let body_rect = Rect::from_min_max(
                    Pos2::new(bar.left(), bar.bottom()),
                    Pos2::new(bar.right(), y_bot),
                );
                ui.painter().rect_stroke(
                    body_rect,
                    3.,
                    Stroke::new(1.0_f32, Color32::from_rgb(186, 208, 236)),
                    StrokeKind::Inside,
                );
            }
            let header_stroke = if area.display.show_border {
                Stroke::new(1.0_f32, ACCENT)
            } else {
                Stroke::NONE
            };
            ui.painter().rect(
                bar,
                4.,
                Color32::from_rgb(232, 241, 253),
                header_stroke,
                StrokeKind::Inside,
            );
            let arrow = if area.collapsed { "▸" } else { "▾" };
            let mut title = if area.collapsed {
                format!("{} (свёрнуто)", area.title)
            } else {
                area.title.clone()
            };
            if area.locked {
                title.push_str(" · заблокирована");
            }
            let mut text_x = bar.left() + 8.;
            let font = FontId::proportional(11.5 * zoom);
            if area.display.show_icon {
                let icon_rect = ui.painter().text(
                    Pos2::new(text_x, bar.center().y),
                    egui::Align2::LEFT_CENTER,
                    arrow,
                    font.clone(),
                    ACCENT,
                );
                text_x = icon_rect.right() + 5. * zoom;
            }
            if area.display.show_title {
                ui.painter().text(
                    Pos2::new(text_x, bar.center().y),
                    egui::Align2::LEFT_CENTER,
                    &title,
                    font,
                    ACCENT,
                );
            }
            let del_rect = Rect::from_min_max(
                Pos2::new(bar.right() - 22. * zoom, bar.top() + 2.),
                Pos2::new(bar.right() - 4., bar.bottom() - 2.),
            );
            let props_rect = del_rect.translate(vec2(-21. * zoom, 0.));
            let toggle_rect =
                Rect::from_min_max(bar.min, Pos2::new(props_rect.left() - 2., bar.bottom()));
            let t_resp = ui
                .interact(toggle_rect, self.area_toggle_id(&area.id), Sense::click())
                .on_hover_text(&title);
            t_resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title.as_str())
            });
            if t_resp.has_focus() {
                ui.painter().rect_stroke(
                    toggle_rect.shrink(2.),
                    2.,
                    Stroke::new(1.5_f32, ACCENT),
                    StrokeKind::Inside,
                );
            }
            if t_resp.clicked() {
                t_resp.request_focus();
                if area.can_toggle() {
                    toggle_area_id = Some(area.id.clone());
                }
            }
            if ui
                .add_enabled_ui(!area.locked, |ui| {
                    ui.put(props_rect, egui::Button::new("⋯").small())
                })
                .inner
                .on_hover_text("Свойства области…")
                .clicked()
            {
                self.area_dialog = Some(AreaDialog::for_area(area));
            }
            if ui
                .add_enabled_ui(!area.locked, |ui| {
                    ui.put(del_rect, egui::Button::new("×").small())
                })
                .inner
                .on_hover_text("Удалить границу области (регионы сохранятся)")
                .clicked()
            {
                delete_area_id = Some(area.id.clone());
            }
        }

        let inline_editing_idx = self.insertion.as_ref().and_then(|ins| ins.replace_formula);
        for index in 0..self.document.rects.len() {
            if self.document.sheet.regions[index].imported || inline_editing_idx == Some(index) {
                continue;
            }
            let r_top = self.document.sheet.regions[index].visual.top;
            let hidden_by_area = self
                .document
                .areas
                .iter()
                .any(|a| a.collapsed && r_top >= a.top && r_top <= a.bottom);
            if hidden_by_area {
                continue;
            }
            let original = self.document.rects[index];
            let drag_offset = self
                .drag
                .as_ref()
                .filter(|d| {
                    d.moved
                        && d.ids
                            .iter()
                            .any(|id| id == &self.document.sheet.regions[index].source_id)
                })
                .map_or(egui::Vec2::ZERO, |d| d.delta_sheet * zoom);
            let rect = Rect::from_min_size(
                page.min + original.min.to_vec2() * zoom + drag_offset,
                original.size() * zoom,
            );
            screen_rects.push((index, rect));
            if self.jump == Some(index) {
                ui.scroll_to_rect(rect, Some(Align::Center));
                self.jump = None;
            }
            if !rect.intersects(clip) {
                continue;
            }
            let region = &self.document.sheet.regions[index];
            let selected = self.is_selected_index(index);
            let properties = &region.visual.properties;
            let background = properties
                .background
                .map(|[r, g, b]| Color32::from_rgb(r, g, b));
            if properties.highlight {
                ui.painter().rect_stroke(
                    rect.expand(4.),
                    4.,
                    Stroke::new(2_f32, Color32::from_rgb(206, 155, 33)),
                    StrokeKind::Outside,
                );
            }
            if let Some(color) = background {
                ui.painter().rect_filled(rect, 2., color);
            }
            if self.show_regions || properties.border {
                ui.painter().rect_stroke(
                    rect.expand(if properties.border { 2. } else { 1. }),
                    2.,
                    if properties.border {
                        Stroke::new(1.0_f32, INK)
                    } else {
                        Stroke::new(0.8_f32, Color32::from_rgb(196, 210, 218))
                    },
                    StrokeKind::Inside,
                );
            }
            if let Some(plot) = self.document.plots.get(&index) {
                let response = ui.interact(
                    rect,
                    egui::Id::new((self.generation, index)),
                    Sense::click_and_drag(),
                );
                let trace = self
                    .chart_trace
                    .as_mut()
                    .filter(|trace| trace.region_id == region.source_id);
                let chart_zoom = self
                    .chart_zoom
                    .as_mut()
                    .filter(|zoom| zoom.region_id == region.source_id);
                let mode = match trace.as_ref() {
                    Some(trace) if trace.snap => chart_view::TraceMode::Data,
                    Some(_) => chart_view::TraceMode::Cursor,
                    None => chart_view::TraceMode::Hover,
                };
                let rendered = chart_view::draw(
                    ui.painter(),
                    rect,
                    &plot.curves,
                    &plot.render_options,
                    plot.spec.is_polar(),
                    chart_zoom
                        .as_ref()
                        .map_or(plot.viewport, |zoom| zoom.preview),
                    response.hover_pos(),
                    selected,
                    mode,
                    background,
                );
                if let (Some(trace), Some(sample)) = (trace, rendered.sample) {
                    trace.sample = Some(sample);
                }
                if let Some(zoom) = chart_zoom {
                    zoom.transform = rendered.transform;
                    if zoom.selecting {
                        if let Some(transform) = rendered.transform {
                            zoom.select_area(ui, transform, plot.spec.is_polar());
                        } else {
                            zoom.drag = None;
                        }
                    }
                }
                if response.double_clicked() {
                    edit_region = Some((index, 1));
                }
                if response.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(pos) = response.interact_pointer_pos() {
                        drag_start = Some((index, pos));
                    }
                }
                if response.clicked() {
                    next = Some((index, ctrl_held));
                }
                continue;
            }
            if self.document.plots3d.contains_key(&index) {
                let response = ui.interact(
                    rect,
                    egui::Id::new((self.generation, index)),
                    Sense::click_and_drag(),
                );
                if !properties.protected && response.dragged_by(egui::PointerButton::Secondary) {
                    let delta = response.drag_delta();
                    if let Some(plot3d) = self.document.plots3d.get_mut(&index) {
                        if plot3d.spec.mode == editing::Plot3dMode::Surface {
                            plot3d.spec.yaw_deg =
                                (plot3d.spec.yaw_deg + delta.x * 0.6).clamp(-360.0, 360.0);
                            plot3d.spec.pitch_deg =
                                (plot3d.spec.pitch_deg + delta.y * 0.5).clamp(-80.0, 80.0);
                        }
                    }
                }
                if !properties.protected && response.drag_stopped_by(egui::PointerButton::Secondary)
                {
                    if let Some(plot3d) = self.document.plots3d.get(&index) {
                        let (yaw, pitch) = (plot3d.spec.yaw_deg, plot3d.spec.pitch_deg);
                        let _ = self.document.save_plot3d_angle(index, yaw, pitch);
                    }
                }
                if let Some(plot3d) = self.document.plots3d.get(&index) {
                    plot3d_view::draw(
                        ui.painter(),
                        rect,
                        &plot3d.grid,
                        &plot3d.spec,
                        selected,
                        background,
                    );
                }
                if response.double_clicked() {
                    edit_region = Some((index, 3));
                }
                if response.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(pos) = response.interact_pointer_pos() {
                        drag_start = Some((index, pos));
                    }
                }
                if response.clicked() {
                    next = Some((index, ctrl_held));
                }
                continue;
            }
            if let Some(img_spec) = self.document.images.get(&index).cloned() {
                let response = ui.interact(
                    rect,
                    egui::Id::new((self.generation, index)),
                    Sense::click_and_drag(),
                );
                let border = if selected {
                    Stroke::new(1.5_f32, ACCENT)
                } else {
                    Stroke::new(1.0_f32, LINE)
                };
                ui.painter().rect(
                    rect,
                    5.,
                    background.unwrap_or(PAPER),
                    border,
                    StrokeKind::Inside,
                );
                let rid = self.document.sheet.regions[index].source_id.clone();
                if let Some((tex_id, [pixel_width, pixel_height])) =
                    self.ensure_image_texture(ui.ctx(), &rid, &img_spec)
                {
                    let original_size =
                        original.size() == vec2(img_spec.width as f32, img_spec.height as f32);
                    let margin = if original_size {
                        0.
                    } else {
                        3_f32.min(rect.width().min(rect.height()) / 4.)
                    };
                    let bounds = rect.shrink(margin);
                    let (width, height) = list_rs::raster::fit_image_size(
                        (pixel_width as u32, pixel_height as u32),
                        (bounds.width(), bounds.height()),
                    );
                    ui.painter().image(
                        tex_id,
                        Rect::from_center_size(bounds.center(), vec2(width, height)),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
                        Color32::WHITE,
                    );
                    if original_size && selected {
                        ui.painter()
                            .rect_stroke(rect.expand(1.), 2., border, StrokeKind::Outside);
                    }
                } else {
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!(
                            "🖼 {} ({}×{})",
                            img_spec.name, img_spec.width, img_spec.height
                        ),
                        FontId::proportional(12. * zoom),
                        MUTED,
                    );
                }
                if response.drag_started_by(egui::PointerButton::Primary) {
                    if let Some(pos) = response.interact_pointer_pos() {
                        drag_start = Some((index, pos));
                    }
                }
                if response.clicked() {
                    next = Some((index, ctrl_held));
                }
                continue;
            }
            if self.document.sheet.editable(index) {
                let prefix = format!("{} :=", region.label);
                let font = FontId::proportional(14. * zoom);
                let prefix = ui.painter().layout_no_wrap(prefix, font.clone(), INK);
                let mut chip = Rect::from_min_size(
                    rect.min - vec2(5., 1.),
                    vec2(
                        rect.width().min(170. * zoom),
                        (23. * zoom).min(rect.height()),
                    ),
                );
                if chip.width() < 44.
                    || (selected
                        && self.entry.is_empty()
                        && self.document.sheet.input_value(index).is_none())
                {
                    let caption = format!(
                        "{} := {}",
                        region.label,
                        self.document
                            .sheet
                            .input_value(index)
                            .map(display_number)
                            .unwrap_or_else(|| "—".into())
                    );
                    let response = draw_line(
                        ui,
                        rect,
                        &caption,
                        font,
                        ACCENT,
                        selected,
                        (self.generation, index),
                    );
                    if response.drag_started_by(egui::PointerButton::Primary) {
                        if let Some(pos) = response.interact_pointer_pos() {
                            drag_start = Some((index, pos));
                        }
                    }
                    if response.clicked() {
                        next = Some((index, ctrl_held));
                    }
                    continue;
                }
                let label_min = prefix.rect.width() + 17.;
                chip.max.x = chip.max.x.max(chip.min.x + label_min + 22.);
                if !selected || self.selected_ids.len() > 1 || properties.protected {
                    let value = self
                        .document
                        .sheet
                        .input_value(index)
                        .map(display_number)
                        .unwrap_or_else(|| "—".into());
                    let unit = region.visual.input_unit.as_deref().unwrap_or_default();
                    let caption = format!("{} := {value} {unit}", region.label);
                    ui.painter().rect_filled(
                        chip,
                        5.,
                        if selected {
                            PALE
                        } else {
                            background.unwrap_or(PALE)
                        },
                    );
                    if selected {
                        ui.painter().rect_stroke(
                            chip,
                            5.,
                            Stroke::new(1_f32, ACCENT),
                            StrokeKind::Inside,
                        );
                    }
                    let response = draw_line(
                        ui,
                        chip.shrink2(vec2(6., 1.)),
                        &caption,
                        font,
                        ACCENT,
                        false,
                        (self.generation, index),
                    );
                    if response.drag_started_by(egui::PointerButton::Primary) {
                        if let Some(pos) = response.interact_pointer_pos() {
                            drag_start = Some((index, pos));
                        }
                    }
                    if response.clicked() {
                        next = Some((index, ctrl_held));
                    }
                } else {
                    ui.painter().rect(
                        chip,
                        5.,
                        PALE,
                        Stroke::new(1_f32, ACCENT),
                        StrokeKind::Inside,
                    );
                    let top = chip.center().y - prefix.rect.height() / 2.;
                    ui.painter()
                        .galley(Pos2::new(chip.left() + 5., top), prefix, INK);
                    let unit = region.visual.input_unit.as_deref().unwrap_or_default();
                    let unit_width = if unit.is_empty() { 0. } else { 30. * zoom };
                    let origin = Pos2::new(chip.left() + label_min, chip.top() + 2.);
                    let edit_width = (chip.right() - origin.x - unit_width - 3.).max(25.);
                    let edit_rect =
                        Rect::from_min_size(origin, vec2(edit_width, chip.height() - 4.));
                    let id = egui::Id::new(("entry", self.generation, index));
                    let response = ui
                        .scope(|ui| {
                            paper_edit_visuals(ui);
                            ui.put(
                                edit_rect,
                                TextEdit::singleline(&mut self.entry)
                                    .id(id)
                                    .char_limit(80)
                                    .font(font.clone())
                                    .desired_width(edit_width)
                                    .margin(Margin::symmetric(4, 1)),
                            )
                        })
                        .inner;
                    if !unit.is_empty() {
                        ui.painter().text(
                            Pos2::new(edit_rect.right() + 4., chip.center().y),
                            egui::Align2::LEFT_CENTER,
                            unit,
                            FontId::proportional(11. * zoom),
                            MUTED,
                        );
                    }
                    if !self.tool_search.enter_consumed
                        && (response.has_focus() || response.lost_focus())
                        && ui.input(|i| i.key_pressed(Key::Enter))
                    {
                        submit = Some(index);
                    }
                }
                continue;
            }
            if let Some(text) = &region.text {
                let color = if region.visual.heading > 0 {
                    INK
                } else {
                    MUTED
                };
                let size = match region.visual.heading {
                    1 => 22.,
                    2 => 17.,
                    _ => 12.5,
                };
                if region.visual.graphical {
                    let box_rect = Rect::from_min_size(
                        rect.min,
                        vec2(rect.width().min(360. * zoom), rect.height().min(70. * zoom)),
                    );
                    ui.painter().rect(
                        box_rect,
                        5.,
                        PAPER_CHIP_BG,
                        Stroke::new(1_f32, LINE),
                        StrokeKind::Inside,
                    );
                    let response = draw_line(
                        ui,
                        box_rect.shrink(8.),
                        "Встроенный график Mathcad",
                        FontId::proportional(12. * zoom),
                        MUTED,
                        false,
                        (self.generation, index),
                    );
                    if response.drag_started_by(egui::PointerButton::Primary) {
                        if let Some(pos) = response.interact_pointer_pos() {
                            drag_start = Some((index, pos));
                        }
                    }
                    if response.clicked() {
                        next = Some((index, ctrl_held));
                    }
                } else if region.is_page_break() {
                    let y = rect.center().y;
                    let stroke = Stroke::new(1.2_f32, if selected { ACCENT } else { MUTED });
                    let mut x = page.left() + 14.;
                    while x < page.right() - 18. {
                        let x2 = (x + 8.).min(page.right() - 14.);
                        ui.painter()
                            .line_segment([Pos2::new(x, y), Pos2::new(x2, y)], stroke);
                        x += 14.;
                    }
                    let label_rect = Rect::from_center_size(
                        Pos2::new(page.center().x, y),
                        vec2(130. * zoom, 16. * zoom),
                    );
                    ui.painter()
                        .rect_filled(label_rect, 3., if selected { PALE } else { PAPER });
                    ui.painter().text(
                        label_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Разрыв страницы",
                        FontId::proportional(10.5 * zoom),
                        if selected { ACCENT } else { MUTED },
                    );
                    let response = ui.interact(
                        Rect::from_min_max(
                            Pos2::new(page.left() + 12., y - 8.),
                            Pos2::new(page.right() - 12., y + 8.),
                        ),
                        egui::Id::new((self.generation, index)),
                        Sense::click_and_drag(),
                    );
                    if response.drag_started_by(egui::PointerButton::Primary) {
                        if let Some(pos) = response.interact_pointer_pos() {
                            drag_start = Some((index, pos));
                        }
                    }
                    if response.clicked() {
                        next = Some((index, ctrl_held));
                    }
                } else {
                    let rendered = self
                        .document
                        .sheet
                        .rendered_rich_text(index, self.document.precision);
                    let mut galleys = Vec::new();
                    let mut text_height = 0.;
                    let mut char_start = 0;
                    if let Some(rich) = &rendered {
                        for paragraph in rich.paragraphs() {
                            let heading = paragraph.format.style.heading_level();
                            let paragraph_color = if heading > 0 { INK } else { MUTED };
                            let mut body_rect = rect;
                            let marker = match paragraph.format.list {
                                ParagraphList::None => None,
                                ParagraphList::Bulleted => Some("•".to_owned()),
                                ParagraphList::Numbered => Some(format!("{}.", paragraph.number)),
                            };
                            if let Some(marker) = marker {
                                let format = paragraph
                                    .runs
                                    .first()
                                    .map_or(TextFormat::for_heading(heading), |run| run.format);
                                let font = FontId::new(
                                    f32::from(format.size) * zoom,
                                    text_font_family(format.font, format.bold, format.italic),
                                );
                                let marker =
                                    ui.painter().layout_no_wrap(marker, font, paragraph_color);
                                let indent = (marker.rect.width() + 9. * zoom)
                                    .max(24. * zoom)
                                    .min((rect.width() - 1.).max(0.));
                                galleys.push((
                                    Pos2::new(rect.left(), rect.top() + text_height),
                                    marker,
                                    None,
                                ));
                                body_rect.min.x += indent;
                            }
                            let (x, align) =
                                paragraph_anchor(body_rect, paragraph.format.alignment);
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = body_rect.width().max(1.);
                            job.halign = align;
                            append_text_runs(&mut job, paragraph.runs, paragraph_color, zoom);
                            let galley = ui.painter().layout_job(job);
                            let height = if paragraph.text.is_empty() {
                                f32::from(TextFormat::for_heading(heading).size) * zoom * 1.2
                            } else {
                                galley.rect.height()
                            };
                            galleys.push((
                                Pos2::new(x, rect.top() + text_height),
                                galley,
                                Some(char_start),
                            ));
                            char_start += paragraph.text.chars().count() + 1;
                            text_height += height;
                        }
                    } else if let Some(format) = region.visual.text_format {
                        let (x, align) = paragraph_anchor(rect, format.alignment);
                        let mut job = egui::text::LayoutJob::default();
                        job.wrap.max_width = rect.width().max(1.);
                        job.halign = align;
                        append_text_runs(
                            &mut job,
                            [TextRun {
                                text,
                                format,
                                link: None,
                            }],
                            color,
                            zoom,
                        );
                        let galley = ui.painter().layout_job(job);
                        text_height = galley.rect.height();
                        galleys.push((Pos2::new(x, rect.top()), galley, None));
                    } else {
                        let galley = ui.painter().layout(
                            text.clone(),
                            FontId::proportional(size * zoom),
                            color,
                            rect.width().max(60.),
                        );
                        text_height = galley.rect.height().min(40. * zoom);
                        galleys.push((rect.min, galley, None));
                    }
                    let area = Rect::from_min_size(
                        rect.min,
                        vec2(rect.width(), rect.height().max(text_height)),
                    );
                    if selected {
                        ui.painter().rect_filled(area, 4., PALE);
                    }
                    let clipped = ui.painter().with_clip_rect(area);
                    for (anchor, galley, _) in &galleys {
                        clipped.galley(*anchor, galley.clone(), color);
                    }
                    let response = ui.interact(
                        area,
                        egui::Id::new((self.generation, index)),
                        Sense::click_and_drag(),
                    );
                    let pointer = response
                        .interact_pointer_pos()
                        .or_else(|| response.hover_pos());
                    let link = pointer.and_then(|pointer| {
                        let rich = rendered.as_ref()?;
                        galleys.iter().find_map(|(anchor, galley, start)| {
                            let start = (*start)?;
                            let local = pointer - *anchor;
                            if !galley.rect.contains(local.to_pos2()) {
                                return None;
                            }
                            let index = galley
                                .rows
                                .iter()
                                .flat_map(|row| {
                                    row.glyphs.iter().map(move |glyph| (row.pos, glyph))
                                })
                                .position(|(row, glyph)| {
                                    glyph
                                        .logical_rect()
                                        .translate(row.to_vec2())
                                        .contains(local.to_pos2())
                                })?;
                            rich.link_at(start + index)
                        })
                    });
                    if response.secondary_clicked() {
                        clicked_link = link.cloned().map(|link| (index, link));
                    }
                    if ctrl_held && link.is_some() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if response.clicked_by(egui::PointerButton::Primary) && ctrl_held {
                        if let Some(link) = link {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(link.as_str()));
                            continue;
                        }
                    }
                    if response.double_clicked() && region.label != "Ссылка" {
                        edit_region = Some((index, 2));
                    }
                    if response.drag_started_by(egui::PointerButton::Primary) {
                        if let Some(pos) = response.interact_pointer_pos() {
                            drag_start = Some((index, pos));
                        }
                    }
                    if response.clicked() {
                        next = Some((index, ctrl_held));
                    }
                }
                continue;
            }
            let formula = if region.visual.formula.is_empty() {
                &region.label
            } else {
                &region.visual.formula
            };
            let result = self
                .document
                .sheet
                .display_with_precision(index, self.document.precision);
            let (suffix, color) = match &result {
                _ if self.document.sheet.calculation_pending(index)
                    && !region.calculation_disabled() =>
                {
                    ("  · ждёт пересчёта".into(), MUTED)
                }
                Err(_) if region.calculation_disabled() => ("  · отключено".into(), MUTED),
                Ok(_) if region.visual.function => (String::new(), ACCENT),
                Ok(v) if formula.ends_with('→') => (format!("  {v}"), ACCENT),
                Ok(v) => (format!("  =  {v}"), ACCENT),
                Err(_) => ("  · ошибка".into(), ERROR),
            };
            let parsed_2d = region
                .visual
                .editor
                .as_ref()
                .filter(|edit| !edit.native_symbolic_commands)
                .and_then(|e| e.source.as_deref())
                .map(parse_source_to_slot)
                .filter(|slot| slot.has_2d_structures());
            let row_height = (19. * zoom).max(10.);
            let row_limit = ((rect.height() / row_height).floor() as usize)
                .saturating_sub(1)
                .clamp(1, 64);
            let col_limit = ((rect.width() / (60. * zoom).max(24.)).floor() as usize).clamp(1, 32);
            let table = self.document.sheet.output_table_preview(
                index,
                self.document.precision,
                row_limit,
                col_limit,
            );
            let hit = if let Some((rows, cols, cells)) = table {
                if selected {
                    ui.painter().rect_filled(rect.expand(3.), 5., PALE);
                }
                let painter = ui.painter().with_clip_rect(rect);
                let font = FontId::proportional((13. * zoom).max(7.));
                let visible_cols = cols.min(col_limit);
                let cell_width = rect.width() / visible_cols as f32;
                let heading = if rows > row_limit || cols > col_limit {
                    format!(
                        "{formula}  ·  {}×{} из {rows}×{cols}",
                        cells.len(),
                        visible_cols
                    )
                } else {
                    formula.to_owned()
                };
                painter.text(
                    rect.left_top(),
                    egui::Align2::LEFT_TOP,
                    heading,
                    font.clone(),
                    INK,
                );
                for (row, cells) in cells.iter().enumerate() {
                    for (col, value) in cells.iter().enumerate() {
                        let min =
                            rect.min + vec2(col as f32 * cell_width, (row + 1) as f32 * row_height);
                        let cell = Rect::from_min_size(min, vec2(cell_width, row_height));
                        painter.rect_stroke(
                            cell,
                            0.,
                            Stroke::new(0.75_f32, MUTED),
                            StrokeKind::Inside,
                        );
                        painter.with_clip_rect(cell.shrink(2.)).text(
                            cell.right_center() - vec2(4., 0.),
                            egui::Align2::RIGHT_CENTER,
                            value,
                            font.clone(),
                            ACCENT,
                        );
                    }
                }
                rect
            } else if let Some(slot) = parsed_2d {
                let base_font = 14. * zoom;
                let raw = math_view::measure_slot(ui.painter(), &slot, base_font, false);
                let scale = if raw.height() > rect.height() && raw.height() > 1.0 {
                    (rect.height() / raw.height()).clamp(0.72, 1.0)
                } else {
                    1.0
                };
                let font_size = (base_font * scale).max(9.0);
                let m = math_view::measure_slot(ui.painter(), &slot, font_size, false);
                let suffix_galley = ui.painter().layout_no_wrap(
                    suffix.clone(),
                    FontId::proportional(font_size),
                    color,
                );
                let total_w = (m.width + suffix_galley.rect.width() + 8.).min(rect.width());
                let total_h = rect.height().max(m.height() + 2.);
                let hit = Rect::from_min_size(rect.min, vec2(total_w, total_h));
                if selected {
                    ui.painter().rect_filled(hit.expand(3.), 5., PALE);
                }
                let style = math_view::Style {
                    partial_derivative: self.document.sheet.derivative_partial,
                    font_size,
                    ink: INK,
                    accent: ACCENT,
                    muted: MUTED,
                    index_color: INDEX_INK,
                    placeholder_bg: PALE,
                };
                let origin = Pos2::new(
                    rect.left(),
                    rect.top() + ((total_h - m.height()) * 0.5).max(0.0),
                );
                let clipped = ui.painter().with_clip_rect(hit.expand(1.));
                math_view::paint_static(&clipped, origin, &slot, style);
                if !suffix.is_empty() {
                    let baseline = origin.y + m.ascent;
                    clipped.galley(
                        Pos2::new(origin.x + m.width + 2., baseline - font_size * 0.80),
                        suffix_galley,
                        color,
                    );
                }
                hit
            } else {
                let mut layout = egui::text::LayoutJob::default();
                layout.wrap.max_width = rect.width();
                layout.wrap.max_rows = if rect.height() >= 34. * zoom { 2 } else { 1 };
                let fmt = |color| egui::TextFormat {
                    font_id: FontId::proportional(14. * zoom),
                    color,
                    ..Default::default()
                };
                layout.append(formula, 0., fmt(INK));
                layout.append(&suffix, 0., fmt(color));
                let galley = ui.painter().layout_job(layout);
                let hit = Rect::from_min_size(
                    rect.min,
                    vec2((galley.rect.width() + 6.).min(rect.width()), rect.height()),
                );
                if selected {
                    ui.painter().rect_filled(hit.expand(3.), 5., PALE);
                }
                ui.painter()
                    .with_clip_rect(rect)
                    .galley(rect.min + vec2(0., 2.), galley, INK);
                hit
            };
            let response = ui.interact(
                hit,
                egui::Id::new((self.generation, index)),
                Sense::click_and_drag(),
            );
            let response = response.on_hover_text(format!(
                "{formula}{suffix}\n{}",
                result.err().unwrap_or_default()
            ));
            if response.double_clicked() {
                edit_region = Some((index, 0));
            }
            if response.drag_started_by(egui::PointerButton::Primary) {
                if let Some(pos) = response.interact_pointer_pos() {
                    drag_start = Some((index, pos));
                }
            }
            if response.clicked() {
                next = Some((index, ctrl_held));
            }
        }
        let resizing = !zoom_selecting && self.resize_handle(ui, zoom, &screen_rects);
        if resizing {
            self.drag = None;
        }
        if let Some((index, start_pos)) = drag_start.filter(|_| !resizing) {
            if !self.is_selected_index(index) {
                self.select(index);
            }
            let origins = self
                .selected_ids
                .iter()
                .filter_map(|id| {
                    let idx = self.document.by_id(id).ok()?;
                    let v = &self.document.sheet.regions[idx].visual;
                    Some((id.clone(), v.left, v.top))
                })
                .collect();
            let mut drag = DragState {
                ids: self.selected_ids.clone(),
                origins,
                start_pointer: ui.input(|i| i.pointer.press_origin()).unwrap_or(start_pos),
                delta_sheet: egui::Vec2::ZERO,
                moved: false,
            };
            drag.update(start_pos, zoom);
            self.drag = Some(drag);
        }
        if self.drag.is_some() && !ui.input(|i| i.pointer.primary_down()) {
            if let Some(drag) = self.drag.take() {
                let moves = drag.destinations();
                if !moves.is_empty() {
                    self.move_selected_to(&moves);
                    ui.ctx().request_repaint();
                }
            }
        }
        if self.drag.is_none()
            && !resizing
            && self.insertion.is_none()
            && sheet_response.drag_started_by(egui::PointerButton::Primary)
        {
            if let Some(pos) = sheet_response.interact_pointer_pos() {
                self.marquee = Some(MarqueeState {
                    start: pos,
                    current: pos,
                });
            }
        }
        if let Some(marquee) = &mut self.marquee {
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                marquee.current = pos;
            }
            let sel_rect = Rect::from_two_pos(marquee.start, marquee.current);
            ui.painter().rect(
                sel_rect,
                2.,
                Color32::from_rgba_unmultiplied(37, 112, 218, 34),
                Stroke::new(1.0_f32, ACCENT),
                StrokeKind::Inside,
            );
            if !ui.input(|i| i.pointer.primary_down()) {
                let ids: Vec<String> = screen_rects
                    .iter()
                    .filter(|(_, r)| r.intersects(sel_rect))
                    .map(|&(idx, _)| self.document.sheet.regions[idx].source_id.clone())
                    .collect();
                self.marquee = None;
                self.selected_ids = ids;
                self.sync_selection_from_ids();
                if !self.selected_ids.is_empty() {
                    self.caret = None;
                }
                ui.ctx().request_repaint();
            }
        }
        if let Some(index) = submit {
            self.apply(index, false);
            ui.ctx().request_repaint();
        }
        if let Some((index, ctrl)) = next {
            if ctrl {
                self.toggle_select(index);
            } else {
                self.select(index);
                if self.document.sheet.editable(index) {
                    ui.memory_mut(|memory| {
                        memory.request_focus(egui::Id::new(("entry", self.generation, index)))
                    });
                }
            }
            ui.ctx().request_repaint();
        } else if !resizing
            && self.insertion.is_none()
            && self.drag.is_none()
            && sheet_response.clicked()
        {
            if let Some(click) = sheet_response.interact_pointer_pos() {
                self.caret = Some(self.sheet_position(page, zoom, click));
                self.selected = None;
                self.selected_ids.clear();
                self.details.clear();
                ui.memory_mut(|memory| {
                    if let Some(focused) = memory.focused() {
                        memory.surrender_focus(focused);
                    }
                });
                ui.ctx().request_repaint();
            }
        }
        if self.print_preview {
            let settings = &self.document.page_settings;
            let pages = self.document.print_pages();
            let total = pages.len();
            let print_left = page.left() + 14.;
            let print_right = settings.paper.map_or(page.right() - 14., |paper| {
                (page.left() + (25. - self.document.origin.x + paper.content_points().0) * zoom)
                    .min(page.right() - 8.)
            });
            for slice in &pages {
                let labels =
                    report::page_labels(settings, &self.document.name, slice.number, total);
                let top_px = page.min.y + ((slice.top_y - self.document.origin.y) + 20.) * zoom;
                let bot_px = page.min.y + ((slice.bottom_y - self.document.origin.y) + 26.) * zoom;
                if settings.paper.is_some() {
                    let from = Pos2::new(print_right, top_px.max(page.top()));
                    let to = Pos2::new(print_right, bot_px.min(page.bottom()));
                    if from.y < to.y {
                        ui.painter()
                            .line_segment([from, to], Stroke::new(1.0_f32, LINE));
                    }
                }
                if slice.number > 1 && top_px >= page.top() && top_px <= page.bottom() {
                    ui.painter().line_segment(
                        [
                            Pos2::new(print_left, top_px),
                            Pos2::new(print_right, top_px),
                        ],
                        Stroke::new(1.5_f32, ACCENT),
                    );
                }
                if top_px >= page.top() - 10. && top_px <= page.bottom() {
                    ui.painter().text(
                        Pos2::new(print_left, top_px + 3.),
                        egui::Align2::LEFT_TOP,
                        labels.header,
                        FontId::proportional(10. * zoom),
                        MUTED,
                    );
                    if !labels.number.is_empty() {
                        ui.painter().text(
                            Pos2::new(print_right, top_px + 3.),
                            egui::Align2::RIGHT_TOP,
                            labels.number,
                            FontId::proportional(10. * zoom),
                            ACCENT,
                        );
                    }
                }
                if !labels.footer.is_empty() && bot_px >= page.top() && bot_px <= page.bottom() {
                    ui.painter().text(
                        Pos2::new(print_left, bot_px - 14. * zoom),
                        egui::Align2::LEFT_TOP,
                        labels.footer,
                        FontId::proportional(9.5 * zoom),
                        MUTED,
                    );
                }
            }
        }
        if let Some((index, kind_code)) = edit_region {
            match kind_code {
                1 => self.edit_chart(index),
                2 => self.edit_text(index),
                3 => self.edit_plot3d(index),
                _ => self.start_formula_inline(index),
            }
        }
        if zoom_selecting {
            egui::Popup::close_id(ui.ctx(), self.sheet_menu_id());
        } else {
            self.sheet_context_menu(ui, page, zoom, &screen_rects, clicked_link);
        }
        if let Some(id) = toggle_area_id {
            self.toggle_area(ui.ctx(), &id);
        }
        if let Some(id) = delete_area_id {
            let before = self.document.snapshot();
            if self.document.delete_area(&id).is_ok() {
                self.record_undo(before);
                ui.ctx().request_repaint();
            }
        }
        self.inline_formula(ui, page, zoom);
    }

    fn inline_formula(&mut self, ui: &mut egui::Ui, page: Rect, zoom: f32) {
        let Some(mut insert) = self.insertion.take() else {
            self.last_inline_caret = None;
            return;
        };
        let size = Self::inline_formula_size(ui, &insert.draft, zoom);
        let DraftRegion::Formula {
            math,
            text,
            text_mode,
        } = &mut insert.draft
        else {
            self.last_inline_caret = None;
            self.insertion = Some(insert);
            return;
        };
        let point = page.min + ((insert.at - self.document.origin) + vec2(25., 26.)) * zoom;
        let bar_y = (point.y - 24.).max(page.top() + 4.);
        let mut bx = point.x;
        let btn_h = 20.;
        if !*text_mode {
            use math_view::PaletteAction;
            for (label, tip, action) in [
                ("a/b", "Вертикальная дробь (/)", PaletteAction::Fraction),
                ("xⁿ", "Степень (^)", PaletteAction::Power),
                ("√x", "Квадратный корень", PaletteAction::Sqrt),
                ("|x|", "Модуль |x|", PaletteAction::Abs),
                (
                    "∫",
                    "Интеграл ∫_a^b f",
                    PaletteAction::BigOp(list_rs::math_editor::BigOpKind::Integral),
                ),
                (
                    "∑",
                    "Сумма ∑_a^b f",
                    PaletteAction::BigOp(list_rs::math_editor::BigOpKind::Sum),
                ),
                (
                    "prog",
                    "Программный блок (Shift+Enter: +строка)",
                    PaletteAction::Program(2),
                ),
                (
                    "xₐ",
                    "Индекс имени (. после имени)",
                    PaletteAction::LiteralSub,
                ),
                ("A[i]", "Индекс массива ([)", PaletteAction::IndexSub),
                ("[2×2]", "Матрица 2×2", PaletteAction::Matrix(2, 2)),
            ] {
                let w = if label.chars().count() > 3 { 38. } else { 26. };
                let r = Rect::from_min_size(Pos2::new(bx, bar_y), vec2(w, btn_h));
                if ui
                    .put(r, egui::Button::new(label).small())
                    .on_hover_text(tip)
                    .clicked()
                {
                    if action.apply(math) {
                        *text = math.to_source();
                        insert.error = None;
                    }
                }
                bx += w + 3.;
            }
        }
        let mode_rect = Rect::from_min_size(Pos2::new(bx, bar_y), vec2(46., btn_h));
        let mode_label = if *text_mode { "2D" } else { "Текст" };
        if ui
            .put(mode_rect, egui::Button::new(mode_label).small())
            .on_hover_text("Переключить 2D и текстовый ввод")
            .clicked()
        {
            if *text_mode {
                *math = MathEditor::from_source(text);
                *text_mode = false;
            } else {
                *text = math.to_source();
                *text_mode = true;
            }
            insert.focus = true;
        }

        let mut matrix_popup_open = false;
        if !*text_mode && math.matrix_dimensions().is_some() {
            let button = ui
                .put(
                    Rect::from_min_size(mode_rect.right_top() + vec2(3., 0.), vec2(52., btn_h)),
                    egui::Button::new("m×n").small(),
                )
                .on_hover_text("Строки и столбцы текущей матрицы");
            let popup = egui::Popup::menu(&button);
            matrix_popup_open = popup.is_open() || button.clicked();
            if let Some(response) = popup.show(|ui| math_view::matrix_edit_menu(ui, math)) {
                if response.inner {
                    *text = math.to_source();
                    insert.error = None;
                }
            }
        }

        let search_blocks =
            self.formula_catalog.is_some() || self.tool_search.is_blocking_sheet(ui.ctx());
        let menu_id = egui::Id::new(("inline_formula_context", self.generation));
        let menu_available = !search_blocks && !matrix_popup_open;
        let formula_shortcuts = menu_available && !egui::Popup::is_id_open(ui.ctx(), menu_id);
        let (field, enter) = if *text_mode {
            self.last_inline_caret = None;
            let field = Rect::from_min_size(point, size.expect("formula size"));
            let response = ui
                .scope(|ui| {
                    paper_edit_visuals(ui);
                    ui.put(
                        field,
                        TextEdit::singleline(text)
                            .font(FontId::monospace(15.))
                            .char_limit(4096)
                            .desired_width(field.width())
                            .hint_text("Формула  x := 2  или  x^2 ="),
                    )
                })
                .inner;
            if insert.focus {
                ui.scroll_to_rect(field, Some(Align::Center));
                response.request_focus();
                insert.focus = false;
            }
            let enter = !search_blocks
                && (response.has_focus() || response.lost_focus())
                && ui.input(|input| input.key_pressed(Key::Enter));
            (field, enter)
        } else {
            if insert.focus {
                insert.focus = false;
            } else if formula_shortcuts && math_view::handle_keyboard(ui.ctx(), math) {
                *text = math.to_source();
                insert.error = None;
                ui.ctx().request_repaint();
            }
            let style = math_view::Style {
                partial_derivative: self.document.sheet.derivative_partial,
                font_size: inline_font_size(zoom),
                ink: INK,
                accent: ACCENT,
                muted: MUTED,
                index_color: INDEX_INK,
                placeholder_bg: PALE,
            };
            let metrics = math_view::measure_slot(ui.painter(), &math.root, style.font_size, true);
            let field = Rect::from_min_size(
                point,
                vec2(
                    (metrics.width + 26.).max(190.),
                    (metrics.height() + 14.).max(30.),
                ),
            );
            ui.painter().rect(
                field,
                5.,
                PAPER,
                Stroke::new(1.3_f32, ACCENT),
                StrokeKind::Inside,
            );
            let response = ui.interact(
                field,
                egui::Id::new(("inline_math", self.generation)),
                Sense::click_and_drag(),
            );
            let origin = Pos2::new(field.left() + 8., field.center().y - metrics.height() * 0.5);
            if math.is_empty() {
                ui.painter().text(
                    Pos2::new(field.left() + 14., field.center().y),
                    egui::Align2::LEFT_CENTER,
                    "x := 2  или  (a + b) / c =",
                    FontId::proportional(12.5),
                    MUTED,
                );
            }
            let caret = math_view::paint_editor(
                &ui.painter().with_clip_rect(field.shrink(2.)),
                origin,
                math,
                style,
                (!search_blocks).then_some(&response),
                !search_blocks,
            );
            if menu_available && math_view::editor_context_menu(&response, math, menu_id, caret) {
                *text = math.to_source();
                insert.error = None;
                ui.ctx().request_repaint();
            }
            let position = (math.cursor.clone(), field.size());
            if !search_blocks
                && (insert.focus || self.last_inline_caret.as_ref() != Some(&position))
            {
                let controls = field.union(mode_rect).expand(12.);
                let visible = ui.clip_rect().size();
                let target = if controls.width() <= visible.x && controls.height() <= visible.y {
                    controls
                } else {
                    caret.unwrap_or(field).expand(16.)
                };
                ui.scroll_to_rect(target, None);
            }
            self.last_inline_caret = Some(position);
            let enter = formula_shortcuts && !egui::Popup::is_id_open(ui.ctx(), menu_id) && ui.input(|input| {
                input.events.iter().any(|event| {
                    matches!(event, egui::Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if !modifiers.shift)
                })
            });
            (field, enter)
        };

        let ok = ui
            .put(
                Rect::from_min_size(field.right_top() + vec2(5., 0.), vec2(26., 26.)),
                egui::Button::new("✓").small(),
            )
            .on_hover_text("Применить формулу (Enter)");
        if ok.clicked() || enter {
            let size = (field.size() + vec2(165., 8.)) / zoom;
            match self.commit_insert(&insert, Some(size)) {
                Ok(()) => {
                    ui.ctx().request_repaint();
                    return;
                }
                Err(error) => {
                    insert.error = Some(error);
                }
            }
        }
        if formula_shortcuts && ui.input(|input| input.key_pressed(Key::Escape)) {
            return;
        }
        if let Some(error) = &insert.error {
            ui.painter().text(
                field.left_bottom() + vec2(0., 3.),
                egui::Align2::LEFT_TOP,
                error,
                FontId::proportional(12.),
                ERROR,
            );
        }
        self.insertion = Some(insert);
    }
}

fn inline_font_size(zoom: f32) -> f32 {
    (15. * zoom).clamp(13., 24.)
}

fn image_spec_from_file_bytes(bytes: &[u8], path: &Path) -> Calc<editing::ImageSpec> {
    let invalid = || "Не удалось прочитать изображение PNG, JPEG или BMP".to_owned();
    let (mime, _, _) = list_rs::raster::image_metadata(bytes).ok_or_else(invalid)?;
    let (width, height, _) = decode_image_rgba(bytes).ok_or_else(invalid)?;
    Ok(editing::ImageSpec {
        name: file_name(path),
        mime: mime.into(),
        width: width as u32,
        height: height as u32,
        data_base64: editing::encode_base64(bytes),
    })
}

fn decode_image_rgba(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return list_rs::raster::decode_png_rgba(bytes);
    }
    if bytes.starts_with(b"BM") {
        return list_rs::raster::decode_bmp_rgba(bytes);
    }
    list_rs::raster::decode_jpeg_rgba(bytes)
}

fn clipboard_image_spec(data: arboard::ImageData<'_>) -> Calc<editing::ImageSpec> {
    use image::ImageEncoder;

    let (width, height) = (data.width, data.height);
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || data.bytes.len() != width * height * 4
    {
        return Err("Неверный размер изображения из буфера".into());
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            &data.bytes,
            width as u32,
            height as u32,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| error.to_string())?;
    if png.len() > 4 * 1024 * 1024 {
        return Err("Размер изображения превышает 4 МБ".into());
    }
    Ok(editing::ImageSpec {
        name: "Изображение из буфера".into(),
        mime: "image/png".into(),
        width: width as u32,
        height: height as u32,
        data_base64: editing::encode_base64(&png),
    })
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn draw_line(
    ui: &egui::Ui,
    rect: Rect,
    text: &str,
    font: FontId,
    color: Color32,
    selected: bool,
    id: (u64, usize),
) -> egui::Response {
    if selected {
        ui.painter().rect_filled(rect, 4., PALE);
    }
    ui.painter().with_clip_rect(rect).text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        font,
        color,
    );
    ui.interact(rect, egui::Id::new(id), Sense::click_and_drag())
        .on_hover_text(text)
}

impl Workbench {
    fn update(
        &mut self,
        ctx: &egui::Context,
        recent: &[PathBuf],
        session_modal: bool,
        tabs: impl FnOnce(&egui::Context),
    ) {
        self.tool_search.begin_frame(ctx);
        if let Some(receiver) = &self.pdf_export {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("Не удалось завершить экспорт PDF".into()))
                }
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.pdf_export = None;
                match result {
                    Ok(path) => self.status = format!("PDF сохранён · {}", file_name(&path)),
                    Err(error) => {
                        self.status = "Экспорт PDF не завершён".into();
                        self.error = Some(error);
                    }
                }
            }
        }
        if let Some(receiver) = &self.load {
            match receiver.try_recv() {
                Ok(Ok(document)) => {
                    self.load = None;
                    self.replace(document);
                }
                Ok(Err(error)) => {
                    self.load = None;
                    self.error = Some(error);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.load = None;
                    self.error = Some("Не удалось загрузить лист".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !session_modal && self.catalog_available() {
            let shortcut = ctx.input_mut(|input| {
                if input.consume_key(egui::Modifiers::CTRL, Key::E) {
                    Some(formula_catalog::Kind::Function)
                } else if input.consume_key(egui::Modifiers::CTRL, Key::U) {
                    Some(formula_catalog::Kind::Unit)
                } else {
                    None
                }
            });
            if let Some(kind) = shortcut {
                self.formula_catalog = Some(formula_catalog::Catalog::new(kind));
            } else if ctx.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, Key::F1)) {
                self.open_command_help();
            } else if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::F1)) {
                self.formula_catalog =
                    Some(formula_catalog::Catalog::help(&self.catalog_help_token()));
            }
        }
        let no_modal = !session_modal && !self.has_modal() && self.load.is_none();
        if no_modal
            && self.sheet_commands_available(ctx)
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, Key::P))
        {
            self.open_report_export(ReportFormat::Print, ctx);
        }
        let no_modal = no_modal && !self.has_modal();
        if no_modal {
            let search_mode = ctx.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.ctrl && !modifiers.shift => match key {
                        Key::F => Some(SheetSearchMode::Find),
                        Key::H => Some(SheetSearchMode::Replace(String::new())),
                        Key::G => Some(SheetSearchMode::Page(
                            self.document.page_settings.first_page,
                        )),
                        _ => None,
                    },
                    _ => None,
                })
            });
            if let Some(mode) = search_mode {
                self.open_sheet_search(mode);
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, Key::K)) {
                self.show_palette = true;
                self.tool_search.request_focus(ctx);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::O)) {
                self.request_open(Open::Picker);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::S)) {
                self.save_copy();
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::N)) {
                self.request_open(Open::Blank);
            }
            if ctx.input(|i| i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(Key::R)) {
                if ctx.input(|i| i.modifiers.shift) {
                    self.warn_redefinitions = !self.warn_redefinitions;
                } else {
                    self.reload_from_disk(ctx);
                }
            }
        }
        self.check_external_file_change(ctx);
        // egui schedules focus traversal before drawing the first button.
        // Leave Tab and arrows in the event stream for the 2D editor only.
        if no_modal
            && matches!(
                self.insertion.as_ref().map(|insert| &insert.draft),
                Some(DraftRegion::Formula {
                    text_mode: false,
                    ..
                })
            )
            && !self.tool_search.is_blocking_sheet(ctx)
            && !egui::Popup::is_any_open(ctx)
            && !ctx.wants_keyboard_input()
        {
            ctx.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
        }
        self.menu_bar(ctx, recent);
        self.toolbar(ctx);
        self.format_bar(ctx);
        self.tool_ribbon_panel(ctx);
        tabs(ctx);
        if no_modal
            && self.region_search.is_none()
            && !self.chart_zoom.as_ref().is_some_and(|zoom| zoom.selecting)
        {
            self.route_sheet_typing(ctx);
            if self.insertion.is_none()
                && !self.tool_search.is_blocking_sheet(ctx)
                && !egui::Popup::is_id_open(ctx, self.sheet_menu_id())
            {
                let area_focused = self.focused_area(ctx).is_some();
                let sheet_focused = !ctx.wants_keyboard_input();
                if self.route_area_clipboard(ctx)
                    || (sheet_focused && self.route_sheet_clipboard(ctx))
                    || ((area_focused || sheet_focused) && self.route_sheet_history(ctx))
                {
                    ctx.request_repaint();
                } else if sheet_focused {
                    if ctx
                        .input(|i| i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(Key::A))
                    {
                        self.select_all_regions();
                    } else if ctx.input(|i| i.key_pressed(Key::Delete)) {
                        self.remove_selected(false, ctx);
                    }
                }
            }
            if self.sheet_commands_available(ctx)
                && !ctx.wants_keyboard_input()
                && ctx.input(|i| i.key_pressed(Key::F2))
            {
                if let Some(index) = self.selected_editable_formula() {
                    self.start_formula_inline(index);
                }
            }
            if self.sheet_commands_available(ctx)
                && !ctx.wants_keyboard_input()
                && !egui::Popup::is_id_open(ctx, self.sheet_menu_id())
            {
                if ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, Key::F9)) {
                    self.recalculate(Recalculation::Full);
                } else if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::F9)) {
                    if let Some(index) = self.selected_calculation() {
                        self.recalculate(Recalculation::Region(index));
                    }
                }
            }
            if ctx.input(|i| i.key_pressed(Key::F5)) {
                self.reload_references();
            }
            if let Some(path) =
                ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()))
            {
                self.request_open(Open::File(path));
            }
        }
        self.footer(ctx);
        self.show_additional_panels(ctx, session_modal);
        self.sidebar(ctx);
        let draft = if session_modal {
            self.insertion.take()
        } else {
            None
        };
        self.workspace(ctx);
        if session_modal {
            self.insertion = draft;
            return;
        }
        self.chart_tools(ctx);
        if self.reload_pending {
            let response = egui::Modal::new(egui::Id::new("discard_inputs")).show(ctx, |ui| {
                ui.heading("Есть несохранённые изменения");
                ui.label("Сохранить текущий лист в отдельный файл?");
                ui.horizontal(|ui| {
                    (
                        ui.button("Сохранить копию…").clicked(),
                        ui.button("Продолжить без сохранения").clicked(),
                        ui.button("Отмена").clicked(),
                    )
                })
                .inner
            });
            if response.inner.1 || (response.inner.0 && self.save_copy()) {
                self.load_current_file(ctx);
            } else if response.inner.2 || response.should_close() {
                self.reload_pending = false;
            }
        } else {
            self.region_search_dialog(ctx);
            self.formula_dialog(ctx);
            self.table_dialog(ctx);
            self.file_properties_dialog(ctx);
            self.page_setup_dialog(ctx);
            self.report_export_dialog(ctx);
            self.insert_dialog(ctx);
            self.area_setup_dialog(ctx);
            self.area_lock_setup_dialog(ctx);
            self.region_properties_dialog(ctx);
            self.animation_window(ctx);
            self.formula_catalog_dialog(ctx);
        }
    }
}

fn main() -> eframe::Result {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let example = path.as_ref().is_some_and(|p| p.as_os_str() == "--example");
    eframe::run_native(
        concat!("Лист ", env!("CARGO_PKG_VERSION"), " · рабочая среда"),
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1280., 800.])
                .with_min_inner_size([780., 560.]),
            ..Default::default()
        },
        Box::new(move |cc| {
            let mut app = Workbench::new(&cc.egui_ctx, path.filter(|_| !example))?;
            if example {
                app.replace(Worksheet::chart_example()?);
            }
            Ok(Box::new(desktop_session::Session::new(app)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_zoom_captures_press_and_commits_only_the_confirmed_view() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::chart_example().unwrap());
        let index = *app.document.plots.keys().next().unwrap();
        let initial = chart_view::Viewport {
            factor: 1.4,
            frame: None,
        };
        app.document.plots.get_mut(&index).unwrap().viewport = initial;
        let export = app.document.export().unwrap();
        let region = app.document.rects[index];

        let tick = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.workspace(ctx);
                    app.chart_tools(ctx);
                },
            )
        };
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        app.select(index);
        app.apply_tool_action(tool_ribbon::ToolAction::ChartZoom);
        tick(&mut app, vec![]);
        let session = app.chart_zoom.as_mut().unwrap();
        assert_eq!(session.preview, initial);
        let transform = session.transform.unwrap();
        session.selecting = true;
        let grid = transform.grid;
        let start = grid.min + grid.size() * 0.25;
        let end = grid.max + vec2(24., 12.);
        let outside = grid.min - vec2(10., 10.);
        tick(
            &mut app,
            vec![pointer(outside, true), egui::Event::PointerMoved(start)],
        );
        assert!(app.chart_zoom.as_ref().unwrap().drag.is_none());
        tick(&mut app, vec![pointer(start, false)]);
        assert!(app.chart_zoom.as_ref().unwrap().selecting);

        let mid = grid.center();
        tick(
            &mut app,
            vec![pointer(start, true), egui::Event::PointerMoved(mid)],
        );
        assert_eq!(
            app.chart_zoom
                .as_ref()
                .unwrap()
                .drag
                .as_ref()
                .unwrap()
                .start,
            start
        );
        tick(&mut app, vec![egui::Event::PointerMoved(end)]);
        tick(&mut app, vec![pointer(end, false)]);
        let zoom = app.chart_zoom.as_ref().unwrap();
        let chosen = chart_view::Viewport {
            factor: 1.,
            frame: transform.selection(start, end),
        };
        assert!(chosen.frame.is_some());
        assert_eq!(zoom.preview, chosen);
        assert!(!zoom.selecting);
        assert_eq!(app.document.plots[&index].viewport, initial);
        assert_eq!(app.selected, Some(index));
        assert!(app.drag.is_none() && app.marquee.is_none() && app.insertion.is_none());

        tick(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.chart_zoom.is_none());
        assert_eq!(app.document.plots[&index].viewport, initial);

        app.open_chart_zoom(index);
        app.chart_zoom.as_mut().unwrap().preview = chosen;
        tick(&mut app, vec![]);
        let output = tick(&mut app, vec![]);
        let ok = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "ОК" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        tick(&mut app, vec![egui::Event::PointerMoved(ok)]);
        tick(&mut app, vec![pointer(ok, true)]);
        tick(&mut app, vec![pointer(ok, false)]);
        assert!(app.chart_zoom.is_none());
        assert_eq!(app.document.plots[&index].viewport, chosen);
        assert_eq!(app.document.export().unwrap(), export);
        assert_eq!(app.document.rects[index], region);
        assert!(app.undo_stack.is_empty());
        assert!(!app.document.unsaved);
    }

    #[test]
    fn chart_zoom_polar_history_and_saved_bounds_are_independent() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let spec = editing::ChartSpec::Polar {
            expression: "2".into(),
            from: 0.,
            to: 180.,
        };
        let options = editing::ChartOptions {
            polar_degrees: true,
            polar_clockwise: true,
            ..Default::default()
        };
        let index = app
            .document
            .insert(
                Pos2::new(25., 35.),
                editing::NewRegion::ChartConfigured(&spec, &options),
            )
            .unwrap();
        let plot = &app.document.plots[&index];
        let point = plot.curves.as_ref().unwrap()[0].1[160].unwrap();
        assert!(
            point[0].abs() < 1e-8 && (point[1] + 2.).abs() < 1e-8,
            "{point:?}"
        );
        assert_eq!(options.polar_coordinates(0., -2.), (2., 90.));

        app.open_chart_zoom(index);
        let frame = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.workspace(ctx);
                    app.chart_tools(ctx);
                },
            )
        };
        frame(&mut app, vec![]);
        let zoom = app.chart_zoom.as_mut().unwrap();
        let transform = zoom.transform.unwrap();
        let (origin, _) = transform.radial_guide(transform.grid.center()).unwrap();
        let end = origin + vec2(35., 42.);
        let bounds = transform.radial_selection(end).unwrap();
        assert_eq!(bounds[0], bounds[1]);
        assert!(transform.radial_selection(origin).is_none());
        zoom.selecting = true;
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut app, vec![pointer(end, true)]);
        frame(&mut app, vec![pointer(end, false)]);
        let zoom = app.chart_zoom.as_mut().unwrap();
        assert_eq!(zoom.preview.frame, Some(bounds));
        let radial = zoom.preview;
        zoom.change_zoom(PlotZoom::In);
        zoom.change_zoom(PlotZoom::Out);
        assert_eq!(zoom.preview, radial);
        zoom.change_zoom(PlotZoom::Out);
        assert_eq!(zoom.preview, chart_view::Viewport::default());
        zoom.preview = radial;
        let before = app.document.export().unwrap();
        frame(&mut app, vec![]);
        let result = frame(&mut app, vec![]);
        let save = result
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Записать как пределы" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(app.document.export().unwrap(), before);
        frame(
            &mut app,
            vec![egui::Event::PointerMoved(save), pointer(save, true)],
        );
        frame(&mut app, vec![pointer(save, false)]);
        assert!(app.chart_zoom.is_none());
        assert_eq!(
            app.document.plots[&index].viewport,
            chart_view::Viewport::default()
        );
        let exported = app.document.export().unwrap();
        assert_ne!(exported, before);
        let reopened = Worksheet::load(&exported, "Copy".into(), None).unwrap();
        assert!(reopened.plots[&index].options.x_min.unwrap() < 0.);
        assert!(reopened.plots[&index].options.y_max.unwrap() > 0.);
        assert!(reopened.plots[&index].options.polar_clockwise);
        assert!(reopened.plots[&index].options.polar_degrees);
        app.undo();
        assert_eq!(app.document.export().unwrap(), before);
        app.redo();
        assert_eq!(app.document.export().unwrap(), exported);
    }

    #[test]
    fn chart_zoom_dual_axis_copy_preserves_source_and_legacy_xmcdz() {
        use std::io::Write;
        let ctx = egui::Context::default();
        let seed = include_str!("../fixtures/Complex_numbers_variant_24_calculations.xmcd");
        let dir = std::env::temp_dir().join(format!(
            "list-graph-copy-{}-{}",
            std::process::id(),
            desktop_session::next_id()
        ));
        std::fs::create_dir(&dir).unwrap();
        let source = dir.join("source.xmcdz");
        let copy = dir.join("copy.xmcd");

        let mut compressor =
            flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        compressor.write_all(seed.as_bytes()).unwrap();
        let original = compressor.finish().unwrap();
        std::fs::write(&source, &original).unwrap();
        let xml = list_rs::read_xml(&source).unwrap();
        assert_eq!(xml, seed);
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.document = Worksheet::load(&xml, "Source".into(), Some(source.clone())).unwrap();
        let index = *app.document.plots.keys().min().unwrap();
        assert!(!app.document.plots[&index].options.y2_enabled);

        let chart = editing::ChartSpec::Function {
            expression: "x;1000*x".into(),
            from: 1.,
            to: 5.,
        };
        let mut options = editing::ChartOptions {
            y2_enabled: true,
            y2: Some(editing::SecondaryAxis {
                label: "Right scale".into(),
                logarithmic: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        options.appearance.traces[1].secondary_y = true;
        let original_state = app.document.snapshot();
        app.document
            .change_chart(index, &chart, &options, true)
            .unwrap();
        app.record_undo(original_state);
        let configured = app.document.export().unwrap();
        let native_payload = |xml: &str| {
            let tree = roxmltree::Document::parse(xml).unwrap();
            tree.descendants()
                .filter(|node| node.has_tag_name("plot") || node.has_tag_name("binaryContent"))
                .map(|node| xml[node.range()].to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(native_payload(seed), native_payload(&configured));
        app.undo();
        assert!(!app.document.plots[&index].options.y2_enabled);
        app.redo();
        assert_eq!(app.document.plots[&index].options, options);
        assert_eq!(app.document.chart_defaults.as_ref(), Some(&options));
        editing::write_copy(&copy, &configured).unwrap();
        let reopened_xml = list_rs::read_xml(&copy).unwrap();
        let reopened = Worksheet::load(&reopened_xml, "Copy".into(), Some(copy.clone())).unwrap();
        assert_eq!(reopened.plots[&index].options, options);
        assert!(reopened.plots[&index].curves.as_ref().unwrap()[1]
            .1
            .iter()
            .flatten()
            .all(|[x, y]| (*y - 1000. * x).abs() < 1e-8));
        assert_eq!(std::fs::read(&source).unwrap(), original);
        std::fs::remove_file(copy).unwrap();
        std::fs::remove_file(source).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn chart_format_and_document_defaults_survive_export_and_undo() {
        use editing::{AxisNumber, AxisPlacement, ChartLine, ChartMarker, LegendPlacement};
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::chart_example().unwrap());
        let index = *app.document.plots.keys().next().unwrap();
        let before = app.document.plots[&index].options.clone();
        let mut options = before.clone();
        options.appearance.title = "Измерения & модель".into();
        options.appearance.title_below = true;
        options.appearance.grid[1] = false;
        options.appearance.axes = AxisPlacement::Hidden;
        options.appearance.legend_placement = LegendPlacement::LowerRight;
        options.appearance.divisions[0] = 6;
        options.appearance.number = AxisNumber::Decimal;
        options.appearance.digits = 2;
        options.appearance.trailing_zeros = true;
        options.appearance.exponential_threshold = Some(3);
        options.appearance.traces[0].color = Some([1, 35, 69]);
        options.appearance.traces[0].line = ChartLine::Dashed;
        options.appearance.traces[0].width = 5;
        options.appearance.traces[0].label = "Измерения".into();
        options.appearance.traces[0].marker = ChartMarker::Square;
        options.appearance.traces[0].marker_size = 14;
        options.appearance.traces[0].marker_every = 17;
        options.appearance.traces[1].line = ChartLine::Points;
        options.appearance.traces[1].marker = ChartMarker::Diamond;
        app.edit_chart(index);
        let insert = app.insertion.take().unwrap();
        let mut insert = insert;
        let DraftRegion::Chart(draft) = &mut insert.draft else {
            unreachable!()
        };
        assert!(draft.tab == chart_view::ChartTab::Axes);
        draft.set_format(&options);
        draft.save_defaults = true;
        app.commit_insert(&insert, None).unwrap();
        app.commit_insert(&insert, None).unwrap();
        assert_eq!(app.undo_stack.len(), 1);
        let exported = app.document.export().unwrap();
        let reopened = Worksheet::load(&exported, "Копия".into(), None).unwrap();
        assert_eq!(reopened.plots[&index].options, options);
        assert_eq!(reopened.chart_defaults.as_ref(), Some(&options));
        let report = reopened.build_html_report();
        assert!(report.contains("Измерения &amp; модель"));
        assert!(report.contains("#012345"));
        assert!(report.contains(r#"<rect x="459.0" y="202.0" width="155.0" height="40.0""#));
        assert_eq!(
            LegendPlacement::UpperLeft
                .corner_box([5., 10., 300., 250.], 2)
                .map(|panel| (panel.x, panel.y, panel.row_y(1, 2))),
            Some((11., 16., 36.)),
        );
        assert!(LegendPlacement::Below
            .corner_box([5., 10., 300., 250.], 2)
            .is_none());
        assert!(report.contains(r##"stroke="#012345" stroke-width="5" stroke-dasharray"##));
        assert!(!report.contains(r##"stroke="#90a2aa""##));
        assert_eq!(
            AxisPlacement::Center.positions([[-2., 6.], [-4., 4.]], [false, true]),
            [Some(0.25), None]
        );
        assert_eq!(
            AxisPlacement::Edges.positions([[1., 5.], [1., 5.]], [true; 2]),
            [Some(0.); 2]
        );
        assert_eq!(options.appearance.tick(1.5), "1.50");
        assert_eq!(options.appearance.tick(1000.), "1000.00");
        app.apply_tool_action(tool_ribbon::ToolAction::ChartXY);
        let new_insert = app.insertion.take().unwrap();
        let DraftRegion::Chart(new_draft) = new_insert.draft else {
            unreachable!()
        };
        assert_eq!(new_draft.options().unwrap(), options);
        app.undo();
        assert_eq!(app.document.plots[&index].options, before);
        assert!(app.document.chart_defaults.is_none());
    }

    #[test]
    fn chart_secondary_axis_survives_apply_defaults_and_xmcd_roundtrip() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::chart_example().unwrap());
        let index = *app.document.plots.keys().next().unwrap();
        let mut options = app.document.plots[&index].options.clone();
        options.y2_enabled = true;
        options.y2 = Some(editing::SecondaryAxis {
            min: Some(0.1),
            max: Some(1000.),
            logarithmic: true,
            grid: true,
            grid_color: [12, 84, 176],
            show_markers: true,
            marker_values: [Some(1.), Some(100.)],
            numbers: false,
            divisions: 7,
            label: "Давление".into(),
            ..Default::default()
        });
        options.appearance.traces[1].secondary_y = true;
        app.edit_chart(index);
        let mut insert = app.insertion.take().unwrap();
        let DraftRegion::Chart(draft) = &mut insert.draft else {
            unreachable!()
        };
        draft.set_format(&options);
        draft.save_defaults = true;
        app.commit_insert(&insert, None).unwrap();
        let xml = app.document.export().unwrap();
        let reopened = Worksheet::load(&xml, "Копия".into(), None).unwrap();
        assert_eq!(reopened.plots[&index].options, options);
        assert_eq!(reopened.chart_defaults.as_ref(), Some(&options));
        assert_eq!(
            reopened.plots[&index].viewport,
            chart_view::Viewport::default()
        );
        assert!(reopened.build_html_report().contains("Давление"));

        app.replace(reopened);
        options.y2_enabled = false;
        app.edit_chart(index);
        let mut insert = app.insertion.take().unwrap();
        let DraftRegion::Chart(draft) = &mut insert.draft else {
            unreachable!()
        };
        draft.set_format(&options);
        draft.save_defaults = true;
        app.commit_insert(&insert, None).unwrap();

        let xml = app.document.export().unwrap();
        let reopened = Worksheet::load(&xml, "Скрытая ось".into(), None).unwrap();
        assert_eq!(reopened.plots[&index].options, options);
        assert_eq!(reopened.chart_defaults.as_ref(), Some(&options));
        assert!(reopened.plots[&index]
            .options
            .secondary_axis(false)
            .is_none());
        assert!(!reopened.build_html_report().contains("Давление"));

        app.replace(reopened);
        app.apply_tool_action(tool_ribbon::ToolAction::ChartXY);
        let insert = app.insertion.take().unwrap();
        let DraftRegion::Chart(draft) = insert.draft else {
            unreachable!()
        };
        assert_eq!(draft.options().unwrap(), options);
    }

    #[test]
    fn chart_secondary_axis_undo_restores_initial_settings() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::chart_example().unwrap());
        let index = *app.document.plots.keys().next().unwrap();
        let mut options = app.document.plots[&index].options.clone();
        options.y2_enabled = true;
        options.y2 = Some(editing::SecondaryAxis::default());
        options.appearance.traces[1].secondary_y = true;
        app.edit_chart(index);
        let mut insert = app.insertion.take().unwrap();
        let DraftRegion::Chart(draft) = &mut insert.draft else {
            unreachable!()
        };
        draft.set_format(&options);
        app.commit_insert(&insert, None).unwrap();
        app.undo();
        assert!(app.document.plots[&index].options.y2.is_none());
        assert!(!app.document.plots[&index].options.appearance.traces[1].secondary_y);
    }

    #[test]
    fn sheet_fills_the_viewport_and_grows_for_a_large_draft() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let viewport = vec2(1200., 920.);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert_eq!(app.paper_size(ui, NORMAL_ZOOM, viewport), viewport);
                app.caret = Some(Pos2::new(970., 730.));
                app.start_insert(formula_draft(String::new()));
                let draft = &mut app.insertion.as_mut().unwrap().draft;
                let DraftRegion::Formula { math, .. } = draft else {
                    unreachable!()
                };
                math.insert_program(2);
                for _ in 0..35 {
                    math.add_program_line();
                }
                let size = Workbench::inline_formula_size(ui, draft, NORMAL_ZOOM).unwrap();
                let paper = app.paper_size(ui, NORMAL_ZOOM, viewport);
                assert!(paper.x > viewport.x);
                assert!(paper.y >= (730. + 26.) * NORMAL_ZOOM + size.y);
            });
        });
        let mut insert = app.insertion.take().unwrap();
        insert.draft = formula_draft("2 + 3 =".into());
        app.commit_insert(&insert, Some(vec2(512., 480.))).unwrap();
        let copy = app.document.export().unwrap();
        let reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        assert_eq!(reopened.sheet.regions[0].visual.height, 480.);
        assert_eq!(reopened.sheet.regions[0].visual.width, 512.);
    }

    #[test]
    fn font_definitions_keep_variants_and_fallbacks_for_the_expanded_catalog() {
        let fallback = worksheet_fonts(None);
        for font in TextFont::OPTIONS {
            let generic = if matches!(font, TextFont::Courier | TextFont::Consolas) {
                FontFamily::Monospace
            } else {
                FontFamily::Proportional
            };
            for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
                let family = text_font_family(font, bold, italic);
                assert_eq!(fallback.families[&family], fallback.families[&generic]);
            }
        }
        if let Some(windows) = std::env::var_os("WINDIR") {
            let directory = PathBuf::from(windows).join("Fonts");
            let fonts = worksheet_fonts(Some(&directory));
            for (family, bold, italic, file, index) in [
                (TextFont::Cambria, false, false, "cambria.ttc", 0),
                (TextFont::Consolas, true, true, "consolaz.ttf", 0),
                (TextFont::Georgia, true, true, "georgiaz.ttf", 0),
                (TextFont::Tahoma, true, true, "tahomabd.ttf", 0),
                (TextFont::Verdana, true, false, "verdanab.ttf", 0),
            ] {
                if directory.join(file).is_file() {
                    let key = &fonts.families[&text_font_family(family, bold, italic)][0];
                    assert_eq!(key, &format!("{file}#{index}"));
                    assert_eq!(fonts.font_data[key].index, index);
                }
            }
        }
    }

    #[test]
    fn formats_only_the_selected_unicode_text_and_preserves_runs_on_reopen() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.start_insert(new_text_draft());
        let mut insert = app.insertion.take().unwrap();
        let DraftRegion::Text {
            body,
            rich,
            rich_active,
            ..
        } = &mut insert.draft
        else {
            unreachable!();
        };
        *body = "До & после\nВторая строка".into();
        let rich = rich.as_mut().unwrap();
        rich.sync(body);
        rich.apply(5..10, |format| {
            format.font = TextFont::Georgia;
            format.size = 24;
            format.bold = true;
            format.italic = true;
            format.underline = true;
        });
        *rich_active = true;
        app.commit_insert(&insert, None).unwrap();
        let copy = app.document.export().unwrap();
        assert!(copy.contains("<b><i><u>после</u></i></b>"));
        let reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        let rich = reopened.sheet.regions[0].visual.rich_text.as_ref().unwrap();
        assert_eq!(rich.body, "До & после\nВторая строка");
        assert_eq!(rich.format_at(4).size, 10);
        assert_eq!(rich.format_at(5).size, 24);
        assert_eq!(rich.format_at(5).font, TextFont::Georgia);
        assert_eq!(rich.format_at(10).font, TextFont::Arial);
        assert_eq!(rich.format_at(10).size, 10);
        let html = reopened.build_html_report();
        assert!(html.contains("font-family:'Georgia',serif;font-size:24pt"));
        assert!(html.contains("text-decoration:underline\">после</span>"));
        let source = &reopened.sheet.regions[0].source_id;
        let regions = editing::copy_regions(&copy, std::slice::from_ref(source)).unwrap();
        let payload = editing::encode_region_clipboard(&regions).unwrap();
        let mut pasted = Workbench::new(&ctx, None).unwrap();
        pasted
            .paste_system_text(&payload, Pos2::new(12., 20.), SheetPaste::Auto)
            .unwrap();
        assert!(pasted
            .document
            .build_html_report()
            .contains("font-family:'Georgia',serif"));
        app.undo();
        assert!(app.document.sheet.regions.is_empty());
    }

    #[test]
    fn rtf_charts_render_2d_and_3d_only_on_the_selected_pages() {
        let mut doc = Worksheet::blank().unwrap();
        let chart = editing::ChartSpec::Function {
            expression: "x^2".into(),
            from: -2.,
            to: 2.,
        };
        doc.insert(Pos2::new(25., 35.), editing::NewRegion::Chart(&chart))
            .unwrap();
        doc.insert(Pos2::new(25., 400.), editing::NewRegion::PageBreak)
            .unwrap();
        doc.insert(
            Pos2::new(25., 430.),
            editing::NewRegion::Plot3d(&editing::Plot3dSpec::default_surface()),
        )
        .unwrap();
        let pictures = |rtf: &str| {
            rtf.split(r"\pngblip")
                .skip(1)
                .map(|pict| {
                    let (_, hex) = pict.split_once(' ').unwrap();
                    let hex = hex.split_once('}').unwrap().0.lines().collect::<String>();
                    let png: Vec<_> = (0..hex.len())
                        .step_by(2)
                        .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
                        .collect();
                    image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                        .unwrap()
                        .into_rgba8()
                })
                .collect::<Vec<_>>()
        };
        let report = doc.build_report_range(None, true);
        let all = pictures(&report);
        assert!(report.contains("\\page\n"));
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].dimensions(), (1280, 600));
        assert!(all[0]
            .pixels()
            .any(|p| p[0] < 40 && p[1] > 85 && (70..150).contains(&p[2])));
        assert_eq!(all[1].dimensions(), (1280, 640));
        assert!(all[1]
            .pixels()
            .any(|p| p[0] > 150 && p[1] < 180 && p[2] < 80));
        let page_two = doc.build_report_range(Some(2..=2), true);
        assert!(!page_two.contains("\\page\n"));
        assert_eq!(pictures(&page_two).as_slice(), &all[1..]);
    }

    #[test]
    fn rtf_charts_keep_region_diagnostics_for_disabled_and_failed_plots() {
        let mut doc = Worksheet::blank().unwrap();
        let valid = editing::ChartSpec::Function {
            expression: "x^2".into(),
            from: -2.,
            to: 2.,
        };
        let index = doc
            .insert(Pos2::new(25., 35.), editing::NewRegion::Chart(&valid))
            .unwrap();
        let id = doc.sheet.regions[index].source_id.clone();
        let xml = editing::set_plot_calculation_disabled(&doc.xml, &id, true).unwrap();
        doc = Worksheet::load(&xml, "Diagnostics".into(), None).unwrap();
        let mut invalid = editing::Plot3dSpec::default_surface();
        invalid.source = editing::Plot3dSource::Matrix {
            name: "MissingData".into(),
        };
        let (xml, failed) =
            editing::insert_region(&doc.xml, 25., 375., editing::NewRegion::Plot3d(&invalid))
                .unwrap();
        doc = Worksheet::load(&xml, "Diagnostics".into(), None).unwrap();
        let failed_index = doc
            .sheet
            .regions
            .iter()
            .position(|region| region.source_id == failed)
            .unwrap();
        assert!(doc.plots3d[&failed_index].grid.is_err());
        let report = doc.build_report_range(None, true);
        assert!(report.contains(&format!("#{id} ")));
        assert!(report.contains(r"\u1042?\u1099?\u1095?"));
        assert!(report.contains("MissingData"));
        assert!(!report.contains(r"\pngblip"));
    }

    #[test]
    fn raster_metadata_original_size_and_reports_use_pixels_from_old_xmcd() {
        let data = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABAQMAAADO7O3JAAAABlBMVEXwChQUHsh/7wZOAAAAAnRSTlMAgJsrThgAAAAKSURBVHicY3AAAABCAEEpN/TvAAAAAElFTkSuQmCC";
        let image = editing::ImageSpec {
            name: "Old image".into(),
            mime: "image/jpeg".into(),
            width: 320,
            height: 220,
            data_base64: data.into(),
        };
        let (xml, id) =
            editing::insert_region(list_rs::BLANK, 25., 35., editing::NewRegion::Image(&image))
                .unwrap();
        let xml = editing::resize_region(&xml, &id, 200., 160.).unwrap();
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.document = Worksheet::load(&xml, "Old image".into(), None).unwrap();
        let image = &app.document.images[&0];
        assert_eq!(
            (image.mime.as_str(), image.width, image.height),
            ("image/png", 2, 1)
        );
        let html = app.document.build_report_range(None, false);
        assert!(html.contains("data:image/png;base64,"));
        assert!(html.contains("width:200.00px;max-width:100%;height:auto"));
        let rtf = app.document.build_report_range(None, true);
        assert!(rtf.contains(r"\pngblip\picw2\pich1\picwgoal3000\pichgoal1500"));
        app.restore_image_size(0);
        assert_eq!(app.document.rects[0].size(), vec2(2., 1.));
        let saved = app.document.export().unwrap();
        assert!(saved.contains(data));
        assert!(saved.contains(r#"mime="image/jpeg" width="320" height="220""#));
        let reopened = Worksheet::load(&saved, "Recovered size".into(), None).unwrap();
        assert_eq!(reopened.rects[0].size(), vec2(2., 1.));
        app.undo();
        assert_eq!(app.document.rects[0].size(), vec2(200., 160.));
    }

    #[test]
    fn raster_metadata_file_insert_rejects_bad_bytes_and_detects_renamed_png() {
        let png = editing::decode_base64("iVBORw0KGgoAAAANSUhEUgAAAAIAAAABAQMAAADO7O3JAAAABlBMVEXwChQUHsh/7wZOAAAAAnRSTlMAgJsrThgAAAAKSURBVHicY3AAAABCAEEpN/TvAAAAAElFTkSuQmCC").unwrap();
        assert!(image_spec_from_file_bytes(b"not an image", Path::new("x.png")).is_err());
        assert!(image_spec_from_file_bytes(&png[..54], Path::new("truncated.png")).is_err());
        assert!(image_spec_from_file_bytes(b"BM", Path::new("truncated.bmp")).is_err());
        let image = image_spec_from_file_bytes(&png, Path::new("renamed.jpg")).unwrap();
        assert_eq!(
            (image.mime.as_str(), image.width, image.height),
            ("image/png", 2, 1)
        );
        assert_eq!(editing::decode_base64(&image.data_base64).unwrap(), png);
    }

    #[test]
    fn raster_layout_transparent_palette_png_preserves_pixels_and_report_size() {
        let data = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABAQMAAADO7O3JAAAABlBMVEXwChQUHsh/7wZOAAAAAnRSTlMAgJsrThgAAAAKSURBVHicY3AAAABCAEEpN/TvAAAAAElFTkSuQmCC";
        let bytes = editing::decode_base64(data).unwrap();
        let pixels = decode_image_rgba(&bytes).unwrap();
        assert_eq!(pixels, (2, 1, vec![240, 10, 20, 0, 20, 30, 200, 128]));
        assert!(decode_image_rgba(&bytes[..54]).is_none());

        let spec = editing::ImageSpec {
            name: "Palette".into(),
            mime: "image/png".into(),
            width: 2,
            height: 1,
            data_base64: data.into(),
        };
        let mut doc = Worksheet::blank().unwrap();
        let index = doc
            .insert(Pos2::new(25., 35.), editing::NewRegion::Image(&spec))
            .unwrap();
        let region = &doc.sheet.regions[index];
        assert_eq!((region.visual.width, region.visual.height), (80., 40.));
        let xml = editing::resize_region(&doc.xml, &region.source_id, 200., 160.).unwrap();
        doc = Worksheet::load(&xml, "Palette copy".into(), None).unwrap();
        let saved = doc.export().unwrap();
        doc = Worksheet::load(&saved, "Palette reopened".into(), None).unwrap();
        assert_eq!(doc.images[&index], spec);
        let html = doc.build_report_range(None, false);
        assert!(html.contains(data));
        assert!(html.contains("width:200.00px;max-width:100%;height:auto"));
        let rtf = doc.build_report_range(None, true);
        assert!(rtf.contains(r"\pngblip\picw2\pich1\picwgoal3000\pichgoal1500"));
    }

    #[test]
    fn raster_layout_fit_preserves_wide_and_tall_proportions() {
        use list_rs::raster::fit_image_size;
        assert_eq!(fit_image_size((400, 100), (160., 160.)), (160., 40.));
        assert_eq!(fit_image_size((100, 400), (160., 160.)), (40., 160.));
        assert_eq!(fit_image_size((100, 400), (200., 800.)), (200., 800.));
    }

    #[test]
    fn raster_compat_jpeg_has_real_size_and_decodes_for_the_canvas() {
        use image::{codecs::jpeg::JpegEncoder, ExtendedColorType};
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, 95)
            .encode(&[240, 20, 10].repeat(6), 3, 2, ExtendedColorType::Rgb8)
            .unwrap();
        let spec = image_spec_from_file_bytes(&bytes, Path::new("renamed.bin")).unwrap();
        assert_eq!(
            (spec.mime.as_str(), spec.width, spec.height),
            ("image/jpeg", 3, 2)
        );
        let (width, height, rgba) = decode_image_rgba(&bytes).unwrap();
        assert_eq!((width, height), (3, 2));
        assert_eq!(rgba.len(), 24);
        assert!(rgba
            .chunks_exact(4)
            .all(|p| p[0] > 220 && p[1] < 40 && p[2] < 30 && p[3] == 255));
        assert!(decode_image_rgba(b"\xff\xd8").is_none());

        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let spec = editing::ImageSpec {
            name: "photo.jpg".into(),
            mime: "image/jpeg".into(),
            width: width as u32,
            height: height as u32,
            data_base64: editing::encode_base64(&bytes),
        };
        let index = app
            .document
            .insert(Pos2::new(25., 35.), editing::NewRegion::Image(&spec))
            .unwrap();
        let id = app.document.sheet.regions[index].source_id.clone();
        let xml = app.document.export().unwrap();
        app.document = Worksheet::load(&xml, "Photo".into(), None).unwrap();
        let saved = app.document.images[&index].clone();
        assert_eq!(saved, spec);
        assert!(app.ensure_image_texture(&ctx, &id, &saved).is_some());
        assert_eq!(app.textures[&id].as_ref().unwrap().size(), [3, 2]);
    }

    #[test]
    fn imports_rtf_as_editable_text_and_preserves_supported_styles_in_xmcd_and_html() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/legacy-text-fragment.rtf");
        let original = std::fs::read(&fixture).unwrap();
        app.import_rtf(&fixture).unwrap();
        let insert = app.insertion.take().unwrap();
        assert!(app.document.sheet.regions.is_empty());
        app.commit_insert(&insert, None).unwrap();
        let copy = app.document.export().unwrap();
        let copy_path =
            std::env::temp_dir().join(format!("list-rs-rtf-{}.xmcd", std::process::id()));
        editing::write_copy(&copy_path, &copy).unwrap();
        let reopened = Worksheet::from_path(copy_path.clone());
        std::fs::remove_file(copy_path).unwrap();
        let reopened = reopened.unwrap();
        let rich = reopened.sheet.regions[0].visual.rich_text.as_ref().unwrap();
        assert_eq!(rich.body, "Привет\nТехника\tДx2\nA {B} \\ 🚀");
        let paragraphs: Vec<_> = rich.paragraphs().collect();
        assert_eq!(paragraphs[0].format.alignment, TextAlignment::Center);
        assert_eq!(paragraphs[0].runs[0].format.size, 14);
        assert!(paragraphs[0].runs[0].format.bold);
        assert_eq!(paragraphs[1].format.alignment, TextAlignment::Left);
        assert!(paragraphs[1]
            .runs
            .iter()
            .any(|run| run.text == "Д" && run.format.italic));
        assert!(paragraphs[1]
            .runs
            .iter()
            .any(|run| run.text == "x" && run.format.underline));
        assert_eq!(paragraphs[2].format.alignment, TextAlignment::Right);
        assert_eq!(paragraphs[2].runs[0].format.size, 72);
        let html = reopened.build_html_report();
        assert!(html.contains("text-align:center"));
        assert!(html.contains("<sup style=") && html.contains(">2</sup>"));
        assert!(html.contains("A {B} \\ 🚀"));
        assert_eq!(std::fs::read(&fixture).unwrap(), original);
        app.undo();
        assert!(app.document.sheet.regions.is_empty());
    }

    #[test]
    fn click_and_type_on_an_empty_page_then_press_enter() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let mut tick = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.route_sheet_typing(ctx);
                    app.workspace(ctx);
                },
            );
        };
        let pos = Pos2::new(380., 180.);
        tick(Vec::new());
        for pressed in [true, false] {
            tick(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        tick(vec![egui::Event::Text("a := 2".into())]);
        tick(vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert_eq!(app.document.sheet.input_value(0), Some(2.));
        assert!(app.caret.is_some());
    }

    #[test]
    fn chart_mode_aligns_arrays_by_index() {
        let mut doc = Worksheet::blank().unwrap();
        doc.insert(Pos2::new(10., 0.), editing::NewRegion::Formula("X := 0..2"))
            .unwrap();
        doc.insert(
            Pos2::new(10., 40.),
            editing::NewRegion::Formula("Y := [0; 1; 4]"),
        )
        .unwrap();
        let spec = editing::ChartSpec::Vectors {
            x: "X".into(),
            y: "Y".into(),
        };
        let plot = doc
            .insert(Pos2::new(10., 83.), editing::NewRegion::Chart(&spec))
            .unwrap();
        assert_eq!(
            doc.plots[&plot].curves.as_ref().unwrap()[0].1,
            vec![Some([0., 0.]), Some([1., 1.]), Some([2., 4.])]
        );
    }

    #[test]
    fn creates_a_sheet_with_live_graph_and_reopens_it() {
        let mut doc = Worksheet::blank().unwrap();
        assert!(doc.sheet.regions.is_empty());
        let a = doc
            .insert(Pos2::new(18., 46.), editing::NewRegion::Formula("a := 2"))
            .unwrap();
        doc.update_input(a, Some(4.)).unwrap();
        let result = doc
            .insert(Pos2::new(18., 86.), editing::NewRegion::Formula("a^2 ="))
            .unwrap();
        assert_eq!(doc.sheet.display(result).unwrap(), "16");
        doc.insert(Pos2::new(18., 2.), editing::NewRegion::Text("Расчёт A & B"))
            .unwrap();
        let chart = editing::ChartSpec::Function {
            expression: "a*x; x^2".into(),
            from: -2.,
            to: 2.,
        };
        let plot = doc
            .insert(Pos2::new(18., 134.), editing::NewRegion::Chart(&chart))
            .unwrap();
        let point = |doc: &Worksheet| doc.plots[&plot].curves.as_ref().unwrap()[0].1[320].unwrap();
        assert_eq!(point(&doc), [2., 8.]);
        let a = doc
            .sheet
            .regions
            .iter()
            .position(|r| r.label == "a")
            .unwrap();
        doc.update_input(a, Some(9.)).unwrap();
        assert_eq!(point(&doc), [2., 18.]);
        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(point(&reopened), [2., 18.]);
        assert_eq!(
            reopened.sheet.regions[0].text.as_deref(),
            Some("Расчёт A & B")
        );
    }

    #[test]
    fn formula_edits_and_inline_inputs_survive_xmcd_roundtrip() {
        let mut doc = Worksheet::demo().unwrap();
        doc.update_input(1, Some(60.)).unwrap();
        assert!(doc.apply_formula(4, "p := F /").is_err());
        assert_eq!(doc.sheet.display(5).unwrap(), "1.5 MPa");
        assert!(doc.apply_formula(4, "p := F / 0").is_err());
        assert_eq!(doc.sheet.display(5).unwrap(), "1.5 MPa");
        doc.apply_formula(4, "p := 2 * F / S").unwrap();
        assert_eq!(doc.sheet.display(5).unwrap(), "3 MPa");
        assert_eq!(doc.sheet.input_value(1), Some(60.));
        assert!(doc.unsaved);
        assert!(list_rs::DEMO.contains("<ml:real>40</ml:real>"));
        let xml = doc.export().unwrap();
        let reopened = Worksheet::load(&xml, "Копия".into(), None).unwrap();
        assert_eq!(reopened.sheet.input_value(1), Some(60.));
        assert_eq!(reopened.sheet.display(5).unwrap(), "3 MPa");
        assert!(xml.contains("Измените нагрузку"));
    }

    #[test]
    fn mathcad_calculus_recalculates_and_survives_saving_a_copy() {
        let original = include_str!("../fixtures/mathcad15-calculus.xmcd");
        let mut doc = Worksheet::load(original, "Mathcad 15".into(), None).unwrap();
        let report = doc.sheet.verify_snapshots_report();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.matched, 4);

        doc.update_input(doc.by_id("1").unwrap(), Some(4.)).unwrap();
        let copy = doc.export().unwrap();
        for operator in ["derivative", "integral", "summation", "product"] {
            assert!(copy.contains(&format!("<ml:{operator}")));
        }
        let xml = roxmltree::Document::parse(&copy).unwrap();
        assert!(!xml
            .descendants()
            .any(|node| node.has_tag_name(("http://schemas.mathsoft.com/math30", "result"))));
        let reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        for (id, result) in [
            ("7", "8 m"),
            ("8", "21.333333 m^3"),
            ("9", "30"),
            ("10", "120"),
        ] {
            assert_eq!(
                reopened
                    .sheet
                    .display_with_precision(reopened.by_id(id).unwrap(), Some(8))
                    .unwrap(),
                result
            );
        }
    }

    #[test]
    fn mathcad_symbolic_commands_recalculate_and_survive_saving_a_copy() {
        let original = include_str!("../fixtures/mathcad15-symbolic.xmcd");
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::load(original, "Mathcad 15".into(), None).unwrap());
        let substitute = app.document.by_id("4").unwrap();
        let initial = app.document.sheet.display(substitute).unwrap();
        assert!(initial.contains("y") && initial.contains("9"), "{initial}");
        assert!(app.document.sheet.regions[substitute]
            .visual
            .formula
            .contains("substitute"));
        app.start_formula_inline(substitute);
        assert!(app.insertion.is_none());
        assert!(app.document.apply_formula(substitute, "x ->").is_err());

        app.document
            .update_input(app.document.by_id("1").unwrap(), Some(4.))
            .unwrap();
        let copy = app.document.export().unwrap();
        let original_xml = roxmltree::Document::parse(original).unwrap();
        let copy_xml = roxmltree::Document::parse(&copy).unwrap();
        let command_count = |xml: &roxmltree::Document<'_>| {
            xml.descendants()
                .filter(|node| node.has_tag_name(("http://schemas.mathsoft.com/math30", "command")))
                .count()
        };
        assert_eq!(command_count(&original_xml), 7);
        assert_eq!(command_count(&copy_xml), 7);
        assert!(!copy_xml
            .descendants()
            .any(|node| node.has_tag_name(("http://schemas.mathsoft.com/math30", "symResult"))));

        let reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        assert_eq!(
            reopened
                .sheet
                .display(reopened.by_id("2").unwrap())
                .unwrap(),
            "4"
        );
        let updated = reopened
            .sheet
            .display(reopened.by_id("4").unwrap())
            .unwrap();
        assert!(updated.contains("y") && updated.contains("16"), "{updated}");
    }

    #[test]
    fn formula_dialog_applies_a_draft_with_ctrl_enter() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::demo().unwrap());
        app.start_formula(4);
        app.editor.as_mut().unwrap().draft = "p := 2 * F / S".into();
        let size = Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.)));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: size,
                ..Default::default()
            },
            |ctx| app.formula_dialog(ctx),
        );
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: size,
                modifiers: egui::Modifiers::CTRL,
                events: vec![egui::Event::Key {
                    key: Key::Enter,
                    physical_key: Some(Key::Enter),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::CTRL,
                }],
                ..Default::default()
            },
            |ctx| app.formula_dialog(ctx),
        );
        assert!(app.editor.is_none());
        assert_eq!(app.document.sheet.display(5).unwrap(), "2 MPa");
    }

    #[test]
    fn worksheet_uses_imported_coordinates_and_keeps_unit_when_editing() {
        let mut document = Worksheet::demo().unwrap();
        assert_eq!(document.input_indices, [1, 2]);
        assert!(document.rects[2].left() > document.rects[1].left());
        assert_eq!(document.rects[2].top(), document.rects[1].top());
        assert_eq!(document.sheet.regions[1].visual.formula, "F := 40 · kN");
        assert_eq!(document.sheet.input_value(1), Some(40.));
        assert_eq!(document.update_input(1, Some(60.)).unwrap(), 3);
        assert_eq!(document.changed, 1);
        assert_eq!(document.sheet.display(5).unwrap(), "1.5 MPa");
        assert_eq!(document.update_input(1, None).unwrap(), 3);
        assert_eq!(document.changed, 0);
        assert_eq!(document.sheet.display(5).unwrap(), "1 MPa");
    }

    #[test]
    fn pressing_enter_in_the_inline_editor_updates_the_result() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::demo().unwrap());
        app.select(1);
        app.entry = "60".into();
        let raw_input = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw_input(Vec::new()), |ctx| app.workspace(ctx));
        ctx.memory_mut(|memory| {
            memory.request_focus(egui::Id::new(("entry", app.generation, 1usize)))
        });
        let _ = ctx.run(
            raw_input(vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]),
            |ctx| app.workspace(ctx),
        );
        assert_eq!(app.document.sheet.display(5).unwrap(), "1.5 MPa");
    }

    #[test]
    fn editing_a_nested_numerator_recalculates_the_sheet_and_survives_reopening() {
        use list_rs::math_editor::{MathItem, SlotPart};

        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::demo().unwrap());
        app.document
            .apply_formula(4, "p := ((sqrt(9) + 3) / 2) * MPa")
            .unwrap();
        assert_eq!(app.document.sheet.display(5).unwrap(), "3 MPa");
        app.start_formula_inline(4);

        let tick = |app: &mut Workbench, events, modifiers| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.))),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ctx| app.workspace(ctx),
            );
        };
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let none = egui::Modifiers::NONE;
        let ctrl = egui::Modifiers::CTRL;
        tick(&mut app, vec![], none);
        let DraftRegion::Formula { math, .. } = &mut app.insertion.as_mut().unwrap().draft else {
            panic!("expected an inline formula editor");
        };
        let fraction = math
            .root
            .items
            .iter()
            .position(|item| matches!(item, MathItem::Fraction { .. }))
            .unwrap();
        math.select_slot(vec![(fraction, SlotPart::First)]);
        let original = math.selected_items().unwrap();
        tick(&mut app, vec![egui::Event::Text("10".into())], none);
        tick(&mut app, vec![key(Key::Z, ctrl)], ctrl);
        let DraftRegion::Formula { math, .. } = &app.insertion.as_ref().unwrap().draft else {
            unreachable!();
        };
        assert_eq!(math.selected_items(), Some(original));
        tick(&mut app, vec![key(Key::Y, ctrl)], ctrl);
        tick(&mut app, vec![key(Key::Enter, none)], none);
        assert!(app.insertion.is_none());
        assert_eq!(app.document.sheet.display(5).unwrap(), "5 MPa");

        let saved = app.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Копия".into(), None).unwrap();
        assert_eq!(reopened.sheet.display(5).unwrap(), "5 MPa");
        app.undo();
        assert_eq!(app.document.sheet.display(5).unwrap(), "3 MPa");
    }

    #[test]
    fn pasting_csv_into_the_formula_editor_preserves_matrix_indices_on_reopen() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(Worksheet::blank().unwrap());
        app.start_insert(formula_draft("M := ".into()));
        let tick = |app: &mut Workbench, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.workspace(ctx),
            );
        };
        tick(&mut app, vec![]);
        tick(
            &mut app,
            vec![egui::Event::Paste("11,12,13\r\n21,22,23".into())],
        );
        tick(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.insertion.is_none());
        let matrix = app
            .document
            .sheet
            .regions
            .iter()
            .position(|region| region.label == "M")
            .unwrap();
        assert_eq!(
            app.document.sheet.region_real_matrix(matrix),
            Some((2, 3, vec![11., 12., 13., 21., 22., 23.]))
        );

        let mut expected = Vec::new();
        for (position, formula, value) in [
            (0, "M[0, 2] =", Some("13")),
            (1, "ORIGIN := 1", None),
            (2, "M[2, 3] =", Some("23")),
            (3, "M.k := 42", None),
            (4, "M.k =", Some("42")),
        ] {
            let index = app
                .document
                .insert(
                    Pos2::new(30., 200. + position as f32 * 30.),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
            if let Some(value) = value {
                expected.push((app.document.sheet.regions[index].source_id.clone(), value));
            }
        }
        let copy = app.document.export().unwrap();
        let reopened = Worksheet::load(&copy, "Матрица".into(), None).unwrap();
        for (id, value) in expected {
            assert_eq!(
                reopened
                    .sheet
                    .display(reopened.by_id(&id).unwrap())
                    .unwrap(),
                value
            );
        }
    }

    #[test]
    fn inline_2d_editor_builds_fraction_power_and_subscripts_and_evaluates() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let mut tick = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080., 740.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.route_sheet_typing(ctx);
                    app.workspace(ctx);
                },
            );
        };
        let key = |k: Key| egui::Event::Key {
            key: k,
            physical_key: Some(k),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let pos = Pos2::new(380., 180.);
        tick(Vec::new());
        for pressed in [true, false] {
            tick(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        // Define x.1 := 3
        tick(vec![egui::Event::Text("x.1".into())]);
        tick(vec![key(Key::ArrowRight)]);
        tick(vec![egui::Event::Text(" := 3".into())]);
        tick(vec![key(Key::Enter)]);
        // Define (x.1^2 + 1) / (1 + 1/2) =
        tick(vec![egui::Event::Text("(x.1".into())]);
        tick(vec![key(Key::ArrowRight)]);
        tick(vec![egui::Event::Text("^2".into())]);
        tick(vec![key(Key::ArrowRight)]);
        tick(vec![egui::Event::Text(" + 1)/1 + 1/2".into())]);
        tick(vec![key(Key::ArrowRight), key(Key::ArrowRight)]);
        tick(vec![egui::Event::Text(" =".into())]);
        tick(vec![key(Key::Enter)]);
        let result: f64 = app.document.sheet.display(1).unwrap().parse().unwrap();
        assert!((result - (10.0 / 1.5)).abs() < 1e-9);
    }

    #[test]
    fn moving_definition_past_dependent_recalculates_and_undo_restores_original() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        // Create: a := 2 (top=20), b := a + 5 = (top=80), note (left=240, top=40)
        app.document
            .insert(Pos2::new(12., 20.), editing::NewRegion::Formula("a := 2"))
            .unwrap();
        app.document
            .insert(
                Pos2::new(12., 80.),
                editing::NewRegion::Formula("b := a + 5 ="),
            )
            .unwrap();
        app.document
            .insert(
                Pos2::new(240., 40.),
                editing::NewRegion::Text("Постоянная заметка"),
            )
            .unwrap();
        let id_a = app.document.sheet.regions[0].source_id.clone();
        let id_note = app.document.sheet.regions[1].source_id.clone();
        let id_b = app.document.sheet.regions[2].source_id.clone();
        assert_eq!(app.document.sheet.display(2).unwrap(), "7");

        // Move `a := 2` below `b := a + 5 =` (top = 150)
        app.move_selected_to(&[(id_a.clone(), 12., 150.)]);
        let idx_b = app.document.by_id(&id_b).unwrap();
        let idx_note = app.document.by_id(&id_note).unwrap();
        assert!(app.document.sheet.display(idx_b).is_err());
        // Other regions' coordinates stay intact
        assert_eq!(app.document.sheet.regions[idx_note].visual.left, 240.);
        assert_eq!(app.document.sheet.regions[idx_note].visual.top, 40.);
        assert_eq!(app.document.sheet.regions[idx_b].visual.top, 80.);

        // Undo restores original order and result `7`
        app.undo();
        let idx_b = app.document.by_id(&id_b).unwrap();
        let idx_a = app.document.by_id(&id_a).unwrap();
        assert_eq!(app.document.sheet.regions[idx_a].visual.top, 20.);
        assert_eq!(app.document.sheet.display(idx_b).unwrap(), "7");

        // Redo re-applies the move
        app.redo();
        let idx_b = app.document.by_id(&id_b).unwrap();
        assert!(app.document.sheet.display(idx_b).is_err());
    }

    #[test]
    fn single_region_properties_survive_xmcd_clipboard_and_undo() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let index = app
            .document
            .insert(Pos2::new(45., 60.), editing::NewRegion::Formula("x := 10"))
            .unwrap();
        let id = app.document.sheet.regions[index].source_id.clone();
        app.select(index);
        let mut time = 0.;
        let mut tick = |app: &mut Workbench, events| {
            time += 0.35;
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(880., 600.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.workspace(ctx);
                    app.region_properties_dialog(ctx);
                },
            )
        };
        let mut click = |app: &mut Workbench, pos, button| {
            tick(app, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                tick(
                    app,
                    vec![egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            tick(app, vec![])
        };
        let find = |frame: &egui::FullOutput, label: &str| {
            frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label}"))
        };
        let pos = app.document.rects[index].left_top() * NORMAL_ZOOM + vec2(3., 3.);
        let menu = click(&mut app, pos, egui::PointerButton::Secondary);
        let modal = click(
            &mut app,
            find(&menu, "Свойства региона…"),
            egui::PointerButton::Primary,
        );
        let properties = RegionProperties {
            tag: "Опора <A> \"β\"".into(),
            note: "Расчёт & чертёж\nСтрока 2".into(),
            background: Some([242, 218, 111]),
            border: true,
            ..RegionProperties::default()
        };
        app.region_properties.as_mut().unwrap().draft = properties.clone();
        let sheet = click(
            &mut app,
            find(&modal, "Применить"),
            egui::PointerButton::Primary,
        );
        assert!(app.region_properties.is_none());
        assert!(sheet.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.fill == Color32::from_rgb(242, 218, 111))));
        assert_eq!(app.region_search_results("ОПОРА"), vec![index]);
        let xml = app.document.export().unwrap();
        let path = std::env::temp_dir().join(format!(
            "list-region-properties-{}.xmcd",
            std::process::id()
        ));
        editing::write_copy(&path, &xml).unwrap();
        let reopened = Worksheet::from_path(path.clone());
        std::fs::remove_file(path).unwrap();
        let reopened = reopened.unwrap();
        assert_eq!(reopened.sheet.regions[index].visual.properties, properties);
        let html = reopened.build_html_report();
        assert!(html.contains("background-color:#f2da6f;border:1px solid"));
        assert!(!html.contains("Расчёт &amp; чертёж"));
        let items = editing::copy_regions(&xml, &[id]).unwrap();
        let (pasted, _) = editing::paste_regions(list_rs::BLANK, &items, 20., 30.).unwrap();
        assert_eq!(
            Worksheet::load(&pasted, "Буфер".into(), None)
                .unwrap()
                .sheet
                .regions[0]
                .visual
                .properties,
            properties
        );
        app.undo();
        assert_eq!(
            app.document.sheet.regions[index].visual.properties,
            RegionProperties::default()
        );
        app.redo();
        assert_eq!(
            app.document.sheet.regions[index].visual.properties,
            properties
        );
    }

    #[test]
    fn linked_mixed_regions_keep_individual_properties_and_enforce_group_protection() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let formula = app
            .document
            .insert(Pos2::new(25., 30.), editing::NewRegion::Formula("x := 10"))
            .unwrap();
        let id = app.document.sheet.regions[formula].source_id.clone();
        let text = app
            .document
            .insert(Pos2::new(25., 150.), editing::NewRegion::Text("Опора"))
            .unwrap();
        let target = app.document.sheet.regions[text].source_id.clone();
        let area = app.document.insert_area("Данные", 120., 220.).unwrap();
        app.document.toggle_area(&area).unwrap();
        let edit = RegionPropertiesDialog {
            ids: vec![id.clone()],
            draft: RegionProperties {
                link: format!("#{target}"),
                tag: "Расчёт".into(),
                metadata: "узел=A\nлист=1 & 2".into(),
                ..RegionProperties::default()
            },
            common: CommonRegionProperties::default(),
            error: None,
        };
        app.apply_region_properties(&edit).unwrap();
        app.follow_region_link(&target).unwrap();
        assert_eq!(app.selected, Some(app.document.by_id(&target).unwrap()));
        assert!(!app.document.areas[0].collapsed);
        app.undo();
        assert!(app.document.areas[0].collapsed);
        let group = RegionPropertiesDialog {
            ids: vec![id.clone(), target.clone()],
            draft: RegionProperties {
                highlight: true,
                protected: true,
                ..RegionProperties::default()
            },
            common: CommonRegionProperties {
                highlight: true,
                protected: true,
                ..CommonRegionProperties::default()
            },
            error: None,
        };
        app.apply_region_properties(&group).unwrap();
        let source = app.document.by_id(&id).unwrap();
        let dest = app.document.by_id(&target).unwrap();
        let props = &app.document.sheet.regions[source].visual.properties;
        assert_eq!(props.link, target);
        assert_eq!(props.tag, "Расчёт");
        assert_eq!(props.metadata, "узел=A\nлист=1 & 2");
        for index in [source, dest] {
            let props = &app.document.sheet.regions[index].visual.properties;
            assert!(props.protected && props.highlight);
        }
        let protected_xml = app.document.xml.clone();
        assert!(app.document.apply_formula(source, "x := 20").is_err());
        assert!(app.document.update_input(source, Some(20.)).is_err());
        assert!(app
            .document
            .move_regions(&[(id.clone(), 50., 70.)])
            .is_err());
        assert!(app
            .document
            .delete_regions(std::slice::from_ref(&target))
            .is_err());
        assert!(editing::resize_region(&protected_xml, &id, 200., 40.).is_err());
        assert_eq!(
            app.replace_visible_text("Опора", "Другое", true).unwrap(),
            0
        );
        assert_eq!(app.document.xml, protected_xml);

        let html = app.document.build_html_report();
        assert!(html.contains(&format!("href=\"#region-{dest}\"")));
        assert!(html.contains(&format!("id=\"region-{dest}\"")));
        let copy = app.document.export().unwrap();
        let clipboard = editing::copy_regions(&copy, &group.ids).unwrap();
        let payload = editing::encode_region_clipboard(&clipboard).unwrap();
        let clipboard = editing::decode_region_clipboard(&payload).unwrap();
        let (pasted, ids) = editing::paste_regions(&copy, &clipboard, 300., 40.).unwrap();
        let pasted = Worksheet::load(&pasted, "Буфер".into(), None).unwrap();
        assert_eq!(
            pasted.sheet.regions[pasted.by_id(&ids[0]).unwrap()]
                .visual
                .properties
                .link,
            ids[1]
        );
        let item = editing::copy_regions(&copy, std::slice::from_ref(&id)).unwrap();
        let (one, ids) = editing::paste_regions(&copy, &item, 300., 40.).unwrap();
        let one = Worksheet::load(&one, "Один регион".into(), None).unwrap();
        assert!(one.sheet.regions[one.by_id(&ids[0]).unwrap()]
            .visual
            .properties
            .link
            .is_empty());

        app.undo();
        assert!(
            !app.document.sheet.regions[source]
                .visual
                .properties
                .protected
        );
        assert_eq!(
            app.document.sheet.regions[source].visual.properties.link,
            target
        );
        app.document
            .delete_regions(std::slice::from_ref(&target))
            .unwrap();
        assert!(app.document.sheet.regions[app.document.by_id(&id).unwrap()]
            .visual
            .properties
            .link
            .is_empty());
        let area_xml =
            editing::update_area(&app.document.xml, &area, "Опоры & нагрузки", 125., 260.).unwrap();
        let saved = Worksheet::load(&area_xml, "Область".into(), None).unwrap();
        assert_eq!(
            (
                saved.areas[0].title.as_str(),
                saved.areas[0].top,
                saved.areas[0].bottom,
                saved.areas[0].collapsed
            ),
            ("Опоры & нагрузки", 125., 260., true)
        );
    }

    #[test]
    fn restores_embedded_image_dimensions_and_undoes_the_resize() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let image = clipboard_image_spec(arboard::ImageData {
            width: 3,
            height: 2,
            bytes: std::borrow::Cow::Owned(vec![255; 3 * 2 * 4]),
        })
        .unwrap();
        let index = app
            .document
            .insert(Pos2::new(20., 40.), editing::NewRegion::Image(&image))
            .unwrap();
        let id = app.document.sheet.regions[index].source_id.clone();
        app.resize_selected_region(&id, vec2(200., 140.));
        app.restore_image_size(index);
        assert_eq!(app.document.rects[index].size(), vec2(3., 2.));
        let copy = app.document.export().unwrap();
        let src = document_dimensions(&copy);
        assert_eq!(src, (3., 2.));
        app.undo();
        assert_eq!(document_dimensions(&app.document.xml), (200., 140.));

        fn document_dimensions(xml: &str) -> (f32, f32) {
            let doc = roxmltree::Document::parse(xml).unwrap();
            let node = doc
                .descendants()
                .find(|node| node.has_tag_name("region"))
                .unwrap();
            (
                node.attribute("width").unwrap().parse().unwrap(),
                node.attribute("height").unwrap().parse().unwrap(),
            )
        }
    }

    #[test]
    fn sheet_context_menu_keeps_group_selection_and_positions_paste_at_the_click() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let first = app
            .document
            .insert(Pos2::new(45., 60.), editing::NewRegion::Formula("x := 10"))
            .unwrap();
        let second = app
            .document
            .insert(
                Pos2::new(260., 115.),
                editing::NewRegion::Formula("x + 1 ="),
            )
            .unwrap();
        app.select(first);
        app.toggle_select(second);
        let selected = app.selected_ids.clone();
        let before = app.document.xml.clone();
        let tick = |app: &mut Workbench, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(880., 600.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.workspace(ctx),
            );
        };
        let click = |app: &mut Workbench, pos| {
            for pressed in [true, false] {
                tick(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Secondary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        tick(&mut app, Vec::new());
        let index = app.document.by_id(&selected[0]).unwrap();
        let pos = app.document.rects[index].left_top() * NORMAL_ZOOM + vec2(3., 3.);
        click(&mut app, pos);
        let id = app.sheet_menu_id();
        assert!(egui::Popup::is_id_open(&ctx, id));
        let menu = ctx.data(|data| data.get_temp::<SheetMenu>(id)).unwrap();
        assert_eq!(menu.target, SheetMenuTarget::Region(selected[0].clone()));
        assert_eq!(app.selected_ids, selected);
        assert_eq!(app.document.xml, before);
        assert!(app.undo_stack.is_empty());

        app.copy_selected(&ctx);
        tick(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!egui::Popup::is_id_open(&ctx, id));
        click(&mut app, Pos2::new(690., 370.));
        let menu = ctx.data(|data| data.get_temp::<SheetMenu>(id)).unwrap();
        assert_eq!(menu.target, SheetMenuTarget::Blank);
        app.paste_clipboard_at(menu.at);
        assert_eq!(app.undo_stack.len(), 1);
        assert_eq!(app.selected_ids.len(), 2);
        let pasted =
            &app.document.sheet.regions[app.document.by_id(&app.selected_ids[0]).unwrap()].visual;
        assert!((pasted.left - menu.at.x).abs() <= 0.1);
        assert!((pasted.top - menu.at.y).abs() <= 0.1);
        app.undo();
        assert_eq!(app.document.xml, before);
    }

    #[test]
    fn sheet_context_menu_offers_actions_for_the_result_kind() {
        let ctx = egui::Context::default();
        for (xml, region_id, formula_action, table_export) in [
            (
                include_str!("../fixtures/editor-context-focus.xmcd"),
                "3",
                true,
                false,
            ),
            (
                include_str!("../fixtures/editor-context-focus.xmcd"),
                "4",
                false,
                false,
            ),
            (
                include_str!("../fixtures/mathcad15-output-table.xmcd"),
                "2",
                true,
                true,
            ),
        ] {
            let mut app = Workbench::new(&ctx, None).unwrap();
            app.replace(Worksheet::load(xml, "Проверка меню результата".into(), None).unwrap());
            let menu = SheetMenu {
                anchor: Pos2::ZERO,
                at: Pos2::ZERO,
                target: SheetMenuTarget::Region(region_id.into()),
            };
            let original = app.document.xml.clone();
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.sheet_menu_items(ui, &menu));
            });
            let has = |caption: &str| {
                output.shapes.iter().any(|clipped| {
                matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text() == caption)
            })
            };
            assert!(has("Копировать"));
            assert!(has("Свойства региона…"));
            assert_eq!(has("Изменить формулу"), formula_action);
            assert_eq!(has("Вывод в файл CSV или PRN…"), table_export);
            assert!(!has("Изменить таблицу…"));
            assert_eq!(app.document.xml, original);
            assert!(app.undo_stack.is_empty());
        }
    }

    #[test]
    fn sheet_context_menu_opens_or_copies_the_web_link_without_editing_the_note() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-context-focus.xmcd"),
                "Проверка меню и фокуса".into(),
                None,
            )
            .unwrap(),
        );
        let before = app.document.xml.clone();
        let menu_id = app.sheet_menu_id();
        let link_index = app.document.by_id("1").unwrap();
        assert_eq!(
            app.document.sheet.regions[link_index]
                .visual
                .rich_text
                .as_ref()
                .and_then(|rich| rich.link_at(0))
                .map(WebLink::as_str),
            Some("https://example.com/worksheet")
        );
        let frame = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.workspace(ctx),
            )
        };
        let position = |output: &egui::FullOutput, caption| {
            output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let click = |app: &mut Workbench, pos, button| {
            let event = |pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button,
                modifiers: egui::Modifiers::NONE,
            };
            frame(app, vec![egui::Event::PointerMoved(pos), event(true)]);
            frame(app, vec![event(false)])
        };

        let field = frame(&mut app, Vec::new());
        let link_pos = position(&field, "Контрольная ссылка");
        click(&mut app, link_pos, egui::PointerButton::Secondary);
        let menu = ctx
            .data(|data| data.get_temp::<SheetMenu>(menu_id))
            .unwrap();
        let address = "https://example.com/worksheet";
        assert_eq!(
            menu.target,
            SheetMenuTarget::Link {
                region_id: "1".into(),
                link: WebLink::parse(address).unwrap(),
            }
        );
        let output = frame(&mut app, Vec::new());
        let copied = click(
            &mut app,
            position(&output, "Копировать адрес ссылки"),
            egui::PointerButton::Primary,
        );
        assert!(copied
            .platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText(address.into())));

        app.select(app.document.by_id("1").unwrap());
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: Key::F10,
                physical_key: Some(Key::F10),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            }],
        );
        let output = frame(&mut app, Vec::new());
        let opened = click(
            &mut app,
            position(&output, "Открыть ссылку"),
            egui::PointerButton::Primary,
        );
        assert!(opened
            .platform_output
            .commands
            .contains(&egui::OutputCommand::OpenUrl(egui::OpenUrl::new_tab(
                address
            ))));
        assert_eq!(app.document.xml, before);
        assert!(app.undo_stack.is_empty());
    }

    #[test]
    fn sheet_context_menu_targets_the_area_header_and_toggles_with_undo() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-region-geometry.xmcd"),
                "Проверка области".into(),
                None,
            )
            .unwrap(),
        );
        let area = &app.document.areas[0];
        let id = area.id.clone();
        let pos = Pos2::new(120., (area.top - app.document.origin.y + 30.) * NORMAL_ZOOM);
        let before = app.document.xml.clone();
        let frame = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(880., 760.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.workspace(ctx);
                    app.area_lock_setup_dialog(ctx);
                },
            )
        };
        let click = |app: &mut Workbench, pos, button| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };

        frame(&mut app, Vec::new());
        click(&mut app, pos, egui::PointerButton::Secondary);
        let menu = ctx
            .data(|data| data.get_temp::<SheetMenu>(app.sheet_menu_id()))
            .unwrap();
        assert_eq!(menu.target, SheetMenuTarget::Area(id));
        assert_eq!(app.document.xml, before);
        assert!(app.undo_stack.is_empty());

        let caption_position = |popup: &egui::FullOutput, caption: &str| {
            popup.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => {
                    Some(shape.shape.visual_bounding_rect().center())
                }
                _ => None,
            })
        };
        let popup = frame(&mut app, Vec::new());
        assert!(caption_position(&popup, "Вставить пустую строку").is_none());
        click(
            &mut app,
            caption_position(&popup, "Развернуть область").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(!app.document.areas[0].collapsed);
        assert_eq!(app.undo_stack.len(), 1);
        click(&mut app, pos, egui::PointerButton::Secondary);
        let popup = frame(&mut app, Vec::new());
        assert!(caption_position(&popup, "Свернуть область").is_some());
        click(
            &mut app,
            caption_position(&popup, "Свойства области…").unwrap(),
            egui::PointerButton::Primary,
        );
        let dialog = app.area_dialog.take().unwrap();
        assert_eq!(
            dialog.id.as_deref(),
            Some(app.document.areas[0].id.as_str())
        );
        assert_eq!(dialog.title, app.document.areas[0].title);
        assert_eq!(app.undo_stack.len(), 1);
        app.undo();
        assert!(app.document.areas[0].collapsed);
        assert_eq!(app.document.xml, before);

        click(&mut app, pos, egui::PointerButton::Secondary);
        let popup = frame(&mut app, Vec::new());
        click(
            &mut app,
            caption_position(&popup, "Блокировать область").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(!app.document.areas[0].locked);
        let dialog = frame(&mut app, Vec::new());
        assert!(caption_position(&dialog, "Свернуть при блокировке").is_some());
        click(
            &mut app,
            caption_position(&dialog, "Разрешить сворачивать и разворачивать").unwrap(),
            egui::PointerButton::Primary,
        );
        let draft = app.area_lock_dialog.as_mut().unwrap();
        draft.password = "Область 42".into();
        let dialog = frame(&mut app, Vec::new());
        click(
            &mut app,
            caption_position(&dialog, "Блокировать").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(!app.document.areas[0].locked);
        let draft = app.area_lock_dialog.as_mut().unwrap();
        assert_eq!(draft.error.as_deref(), Some("Пароли не совпадают"));
        draft.confirmation = draft.password.clone();
        let dialog = frame(&mut app, Vec::new());
        click(
            &mut app,
            caption_position(&dialog, "Блокировать").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(app.document.areas[0].requires_password());
        click(&mut app, pos, egui::PointerButton::Secondary);
        let popup = frame(&mut app, Vec::new());
        click(
            &mut app,
            caption_position(&popup, "Развернуть область").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(!app.document.areas[0].collapsed);
        assert!(app.document.areas[0].locked);
        assert!(app
            .document
            .require_region_edit(app.document.by_id("5").unwrap())
            .is_err());
        click(&mut app, pos, egui::PointerButton::Secondary);
        let popup = frame(&mut app, Vec::new());
        click(
            &mut app,
            caption_position(&popup, "Разблокировать область").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(app.document.areas[0].locked);
        app.area_lock_dialog.as_mut().unwrap().password = "неверный".into();
        let dialog = frame(&mut app, Vec::new());
        click(
            &mut app,
            caption_position(&dialog, "Разблокировать").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(app.document.areas[0].locked);
        let draft = app.area_lock_dialog.as_mut().unwrap();
        assert_eq!(draft.error.as_deref(), Some("Неверный пароль области"));
        draft.password = "Область 42".into();
        let dialog = frame(&mut app, Vec::new());
        click(
            &mut app,
            caption_position(&dialog, "Разблокировать").unwrap(),
            egui::PointerButton::Primary,
        );
        assert!(!app.document.areas[0].locked);
        app.undo();
        assert!(app.document.areas[0].locked);
        app.undo();
        assert!(app.document.areas[0].collapsed);
        app.undo();
        assert_eq!(app.document.xml, before);
    }

    #[test]
    fn focused_area_clipboard_preserves_contents_overrides_and_undo_across_editors() {
        let ctx = egui::Context::default();
        let mut source = Workbench::new(&ctx, None).unwrap();
        source.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-region-geometry.xmcd"),
                "Область".into(),
                None,
            )
            .unwrap(),
        );
        source
            .document
            .insert(Pos2::new(54., 460.), editing::NewRegion::Formula("m := 4"))
            .unwrap();
        let x = source.document.by_id("3").unwrap();
        let m = source.document.by_id("6").unwrap();
        source.document.update_input(x, Some(5.)).unwrap();
        source.document.update_input(m, Some(7.)).unwrap();
        let original = source.document.xml.clone();
        let focus_id = source.area_toggle_id("1");
        let clipboard_event = |source: &mut Workbench, event| {
            let frame = ctx.run(
                egui::RawInput {
                    events: vec![event],
                    ..Default::default()
                },
                |ctx| {
                    ctx.memory_mut(|memory| memory.request_focus(focus_id));
                    source.update(ctx, &[], false, |_| {});
                },
            );
            frame
                .platform_output
                .commands
                .into_iter()
                .find_map(|command| {
                    if let egui::OutputCommand::CopyText(text) = command {
                        Some(text)
                    } else {
                        None
                    }
                })
                .unwrap()
        };
        let copied = clipboard_event(&mut source, egui::Event::Copy);
        assert!(source.undo_stack.is_empty());
        assert_eq!(source.document.xml, original);
        let payload = clipboard_event(&mut source, egui::Event::Cut);
        assert_eq!(payload, copied);
        assert!(payload.starts_with(editing::AREA_CLIPBOARD_HEADER));
        assert!(source.document.areas.is_empty());
        assert_eq!(source.document.sheet.regions.len(), 4);
        assert_eq!(
            source
                .document
                .sheet
                .display(source.document.by_id("4").unwrap())
                .unwrap(),
            "25"
        );

        let target_ctx = egui::Context::default();
        let mut target = Workbench::new(&target_ctx, None).unwrap();
        target.caret = Some(Pos2::new(40., 100.));
        let _ = target_ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Paste(payload)],
                ..Default::default()
            },
            |ctx| target.update(ctx, &[], false, |_| {}),
        );
        let area = &target.document.areas[0];
        assert_eq!((area.top, area.bottom, area.collapsed), (100., 220., true));
        let regions = &target.document.sheet.regions;
        assert_eq!((regions[0].visual.left, regions[0].visual.top), (40., 140.));
        assert_eq!((regions[1].visual.left, regions[1].visual.top), (70., 180.));
        assert_eq!(target.document.sheet.input_value(1), Some(7.));
        let saved = target.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Копия".into(), None).unwrap();
        assert!(reopened.areas[0].collapsed);
        assert_eq!(reopened.sheet.input_value(1), Some(7.));
        let undo_key = || egui::RawInput {
            modifiers: egui::Modifiers::CTRL,
            events: vec![egui::Event::Key {
                key: Key::Z,
                physical_key: Some(Key::Z),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        };
        let _ = target_ctx.run(undo_key(), |ctx| target.update(ctx, &[], false, |_| {}));
        assert!(target.document.areas.is_empty());
        assert!(target.document.sheet.regions.is_empty());

        let _ = ctx.run(undo_key(), |ctx| source.update(ctx, &[], false, |_| {}));
        assert_eq!(source.document.xml, original);
        assert_eq!(
            source
                .document
                .sheet
                .input_value(source.document.by_id("6").unwrap()),
            Some(7.)
        );
    }

    #[test]
    fn area_lock_keyboard_entry_and_retry_keep_focus_in_the_dialog() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-region-geometry.xmcd"),
                "Focus".into(),
                None,
            )
            .unwrap(),
        );
        let tick = |app: &mut Workbench, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 680.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            );
        };
        let key = |key| {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec()
        };
        let type_text = |app: &mut Workbench, s: &str| tick(app, vec![egui::Event::Text(s.into())]);
        let id = app.document.areas[0].id.clone();
        let header = app.area_toggle_id(&id);
        app.area_lock_dialog = Some(AreaLockDialog::new(id.clone(), Some(Default::default())));
        tick(&mut app, vec![]);
        type_text(&mut app, "test");
        assert_eq!(app.area_lock_dialog.as_ref().unwrap().password, "test");
        tick(&mut app, key(Key::Tab));
        type_text(&mut app, "other");
        tick(&mut app, key(Key::Enter));
        assert_eq!(
            app.area_lock_dialog.as_ref().unwrap().error.as_deref(),
            Some("Пароли не совпадают")
        );
        assert!(app.undo_stack.is_empty());
        type_text(&mut app, "test");
        tick(&mut app, key(Key::Enter));
        assert!(app.document.areas[0].requires_password());
        assert!(ctx.memory(|m| m.has_focus(header)));
        app.area_lock_dialog = Some(AreaLockDialog::new(id, None));
        tick(&mut app, vec![]);
        for attempt in ["", "wrong"] {
            type_text(&mut app, attempt);
            tick(&mut app, key(Key::Enter));
            assert!(app.document.areas[0].locked);
            assert_eq!(app.undo_stack.len(), 1);
        }
        type_text(&mut app, "test");
        tick(&mut app, key(Key::Enter));
        assert!(app.area_lock_dialog.is_none());
        assert!(!app.document.areas[0].locked);
        assert!(ctx.memory(|m| m.has_focus(header)));
        assert_eq!(app.undo_stack.len(), 2);
    }

    #[test]
    fn area_lock_persists_on_reopen_and_undo_preserves_input() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let source = include_str!("../fixtures/editor-region-geometry.xmcd");
        let (xml, id) = editing::insert_area(source, "Вход", 180., 240.).unwrap();
        app.replace(Worksheet::load(&xml, "Проверка".into(), None).unwrap());
        let input = app.document.by_id("3").unwrap();
        app.document.update_input(input, Some(5.)).unwrap();
        app.set_area_lock(&ctx, &id, Some(editing::AreaLockOptions::default()), "")
            .unwrap();
        assert_eq!(app.undo_stack.len(), 1);
        assert_eq!(app.document.sheet.input_value(input), Some(5.));
        assert!(app.document.update_input(input, Some(7.)).is_err());
        let copy = app.document.export().unwrap();
        let mut reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        assert!(reopened
            .areas
            .iter()
            .any(|area| area.id == id && area.locked));
        let input = reopened.by_id("3").unwrap();
        assert!(reopened.update_input(input, Some(7.)).is_err());
        assert_eq!(
            reopened
                .sheet
                .display(reopened.by_id("4").unwrap())
                .unwrap(),
            "25"
        );
        app.undo();
        assert_eq!(app.document.xml, xml);
        assert_eq!(app.document.sheet.input_value(input), Some(5.));
        app.document.update_input(input, Some(7.)).unwrap();
    }

    #[test]
    fn area_properties_offer_independent_display_controls() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-region-geometry.xmcd"),
                "Свойства области".into(),
                None,
            )
            .unwrap(),
        );
        let original = app.document.xml.clone();
        let original_display = app.document.areas[0].display;
        assert_eq!(original_display, editing::AreaDisplay::default());
        app.area_dialog = Some(AreaDialog::for_area(&app.document.areas[0]));
        let raw = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 680.))),
            events,
            ..Default::default()
        };
        let frame =
            |app: &mut Workbench, events| ctx.run(raw(events), |ctx| app.area_setup_dialog(ctx));
        let click = |app: &mut Workbench, caption: &str| {
            let output = frame(app, Vec::new());
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Нет элемента «{caption}»"));
            for pressed in [true, false] {
                frame(
                    app,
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
        let _ = frame(&mut app, Vec::new());
        for (caption, visible) in [
            ("Показывать границы", (false, true, true)),
            ("Показывать значок", (false, false, true)),
            ("Показывать название", (false, false, false)),
        ] {
            click(&mut app, caption);
            let display = app.area_dialog.as_ref().unwrap().display;
            assert_eq!(
                (display.show_border, display.show_icon, display.show_title),
                visible
            );
        }
        click(&mut app, "Применить");
        assert!(app.area_dialog.is_none());
        let display = app.document.areas[0].display;
        assert!(!display.show_border && !display.show_icon && !display.show_title);
        assert!(app.document.areas[0].collapsed);
        assert_eq!(app.undo_stack.len(), 1);
        let saved = app.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Область".into(), None).unwrap();
        assert_eq!(reopened.areas[0].display, display);
        let sheet = ctx.run(raw(Vec::new()), |ctx| app.workspace(ctx));
        assert!(!sheet.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Свёрнутая область (свёрнуто)" || text.galley.text() == "▸")
        }));
        let header = Pos2::new(
            120.,
            (app.document.areas[0].top - app.document.origin.y + 30.) * NORMAL_ZOOM,
        );
        for pressed in [true, false] {
            let _ = ctx.run(
                raw(vec![
                    egui::Event::PointerMoved(header),
                    egui::Event::PointerButton {
                        pos: header,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]),
                |ctx| app.workspace(ctx),
            );
        }
        let target = ctx
            .data(|data| data.get_temp::<SheetMenu>(app.sheet_menu_id()))
            .unwrap()
            .target;
        assert_eq!(target, SheetMenuTarget::Area("1".into()));
        app.undo();
        assert_eq!(app.document.xml, original);
        assert_eq!(app.document.areas[0].display, original_display);
    }

    #[test]
    fn focused_area_history_uses_the_modifiers_on_each_shortcut() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-region-geometry.xmcd"),
                "Область".into(),
                None,
            )
            .unwrap(),
        );
        let original = app.document.xml.clone();
        app.toggle_area(&ctx, "1");
        let expanded = app.document.xml.clone();
        assert_ne!(original, expanded);
        let focus_id = app.area_toggle_id("1");
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            app.update(ctx, &[], false, |_| {});
        });
        ctx.memory_mut(|memory| memory.request_focus(focus_id));

        for (key, modifiers, expected) in [
            (Key::Z, egui::Modifiers::CTRL, &original),
            (Key::Y, egui::Modifiers::CTRL, &expanded),
            (Key::Z, egui::Modifiers::CTRL, &original),
            (
                Key::Z,
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                &expanded,
            ),
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    events: [true, false]
                        .into_iter()
                        .map(|pressed| egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed,
                            repeat: false,
                            modifiers,
                        })
                        .collect(),
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            );
            assert_eq!(&app.document.xml, expected);
            assert!(ctx.memory(|memory| memory.has_focus(focus_id)));
        }
    }

    #[test]
    fn sheet_context_menu_targets_the_keyboard_focused_area() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-region-geometry.xmcd"),
                "Проверка области".into(),
                None,
            )
            .unwrap(),
        );
        app.select(0);
        let area_id = app.document.areas[0].id.clone();
        let focus_id = app.area_toggle_id(&area_id);
        let frame = |app: &mut Workbench, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(880., 760.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.workspace(ctx),
            );
        };
        frame(&mut app, Vec::new());
        let pos = Pos2::new(
            120.,
            (app.document.areas[0].top - app.document.origin.y + 30.) * NORMAL_ZOOM,
        );
        for pressed in [true, false] {
            frame(
                &mut app,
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
        assert!(ctx.memory(|memory| memory.has_focus(focus_id)));
        assert!(!app.document.areas[0].collapsed);
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: Key::F10,
                physical_key: Some(Key::F10),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            }],
        );
        let menu = ctx
            .data(|data| data.get_temp::<SheetMenu>(app.sheet_menu_id()))
            .unwrap();
        assert_eq!(menu.target, SheetMenuTarget::Area(area_id));
        assert!(!app.document.areas[0].collapsed);
        assert_eq!(app.undo_stack.len(), 1);
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!egui::Popup::is_id_open(&ctx, app.sheet_menu_id()));
        assert!(ctx.memory(|memory| memory.has_focus(focus_id)));
        let _ = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Cut],
                ..Default::default()
            },
            |ctx| app.update(ctx, &[], false, |_| {}),
        );
        assert!(app.document.areas.is_empty());
        assert_eq!(app.undo_stack.len(), 2);
    }

    #[test]
    fn sheet_context_menu_disables_destructive_commands_for_protected_selection() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let first = app
            .document
            .insert(Pos2::new(75., 35.), editing::NewRegion::Text("Первый"))
            .unwrap();
        let second = app
            .document
            .insert(Pos2::new(25., 40.), editing::NewRegion::Text("Второй"))
            .unwrap();
        let id = app.document.sheet.regions[second].source_id.clone();
        app.apply_region_properties(&RegionPropertiesDialog {
            ids: vec![id],
            draft: RegionProperties {
                protected: true,
                ..RegionProperties::default()
            },
            common: CommonRegionProperties::default(),
            error: None,
        })
        .unwrap();
        app.select(first);
        app.toggle_select(second);
        let menu = SheetMenu {
            anchor: Pos2::ZERO,
            at: Pos2::ZERO,
            target: SheetMenuTarget::Region(app.document.sheet.regions[first].source_id.clone()),
        };
        let frame = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.sheet_menu_items(ui, &menu));
                },
            )
        };
        let click = |app: &mut Workbench, caption| {
            let frame_output = frame(app, Vec::new());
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
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(app, vec![egui::Event::PointerMoved(pos), button(true)]);
            frame(app, vec![button(false)])
        };

        let before = app.document.xml.clone();
        let undo_count = app.undo_stack.len();
        click(&mut app, "Вырезать");
        click(&mut app, "Удалить регионы");
        click(&mut app, "Раздвинуть перекрытия вниз");
        assert!(app.error.is_none());
        assert_eq!(app.document.xml, before);
        assert_eq!(app.undo_stack.len(), undo_count);
        assert_eq!(app.selected_ids.len(), 2);

        let copy = click(&mut app, "Копировать");
        assert!(copy.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text.contains("Первый") && text.contains("Второй"))
        }));

        app.select(first);
        click(&mut app, "Удалить регион");
        assert_eq!(app.document.sheet.regions.len(), 1);
    }

    #[test]
    fn sheet_rows_preserve_area_membership_and_reject_cutting_regions() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let input = app
            .document
            .insert(Pos2::new(12., 20.), editing::NewRegion::Formula("a := 2"))
            .unwrap();
        let input_id = app.document.sheet.regions[input].source_id.clone();
        let dependent = app
            .document
            .insert(Pos2::new(12., 120.), editing::NewRegion::Formula("a + 5 ="))
            .unwrap();
        let dependent_id = app.document.sheet.regions[dependent].source_id.clone();
        app.document.insert_area("Расчёт", 105., 200.).unwrap();
        app.document
            .update_input(app.document.by_id(&input_id).unwrap(), Some(9.))
            .unwrap();

        let original = app.document.xml.clone();
        app.shift_sheet_row(22., true);
        assert!(app.error.is_some());
        app.shift_sheet_row(115., false);
        assert!(app.error.is_some());
        assert_eq!(app.document.xml, original);
        assert!(app.undo_stack.is_empty());

        app.shift_sheet_row(60., true);
        let shifted = app.document.by_id(&dependent_id).unwrap();
        assert_eq!(app.document.sheet.regions[shifted].visual.top, 150.);
        assert_eq!(app.document.sheet.display(shifted).unwrap(), "14");
        assert_eq!(
            (app.document.areas[0].top, app.document.areas[0].bottom),
            (135., 230.)
        );
        let saved = app.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Копия".into(), None).unwrap();
        assert_eq!(
            reopened.sheet.regions[reopened.by_id(&dependent_id).unwrap()]
                .visual
                .top,
            150.
        );
        assert_eq!(reopened.areas[0].top, 135.);

        app.shift_sheet_row(60., false);
        assert_eq!(app.document.xml, original);
        app.undo();
        assert_eq!(
            app.document.sheet.regions[app.document.by_id(&dependent_id).unwrap()]
                .visual
                .top,
            150.
        );
        app.undo();
        assert_eq!(app.document.xml, original);
    }

    #[test]
    fn group_drag_clamps_one_delta_and_overlaps_get_a_single_undo_step() {
        let mut drag = DragState {
            ids: vec!["left".into(), "right".into()],
            origins: vec![("left".into(), 10., 20.), ("right".into(), 60., 35.)],
            start_pointer: Pos2::new(200., 200.),
            delta_sheet: egui::Vec2::ZERO,
            moved: false,
        };
        drag.update(Pos2::new(140., 150.), 2.);
        assert_eq!(
            drag.destinations(),
            vec![("left".into(), 0., 0.), ("right".into(), 50., 15.)]
        );

        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (y, text) in [(15., "Первый"), (18., "Второй"), (46., "Препятствие")]
        {
            app.document
                .insert(Pos2::new(12., y), editing::NewRegion::Text(text))
                .unwrap();
        }
        let original = app.document.xml.clone();
        app.select(0);
        app.toggle_select(1);
        app.separate_selected_overlaps();
        let regions = &app.document.sheet.regions;
        assert_eq!(regions[0].text.as_deref(), Some("Первый"));
        assert_eq!(regions[1].text.as_deref(), Some("Препятствие"));
        assert_eq!(regions[1].visual.top, 46.);
        assert_eq!(regions[2].text.as_deref(), Some("Второй"));
        assert!(regions[2].visual.top >= 46. + regions[1].visual.height);
        assert_eq!(app.undo_stack.len(), 1);
        app.undo();
        assert_eq!(app.document.xml, original);
    }

    #[test]
    fn region_search_shortcuts_use_the_modifiers_on_the_key_press() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for key in [Key::F, Key::H, Key::G] {
            let _ = ctx.run(
                egui::RawInput {
                    events: [true, false]
                        .into_iter()
                        .map(|pressed| egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed,
                            repeat: false,
                            modifiers: egui::Modifiers::CTRL,
                        })
                        .collect(),
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            );
            let mode = app.region_search.take().map(|search| search.mode);
            assert!(matches!(
                (key, mode),
                (Key::F, Some(SheetSearchMode::Find))
                    | (Key::H, Some(SheetSearchMode::Replace(_)))
                    | (Key::G, Some(SheetSearchMode::Page(1)))
            ));
        }
    }

    #[test]
    fn region_search_and_resize_use_the_saved_geometry() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let note = app
            .document
            .insert(
                Pos2::new(40., 90.),
                editing::NewRegion::Text("Контрольная отметка"),
            )
            .unwrap();
        app.document
            .insert(Pos2::new(40., 180.), editing::NewRegion::Formula("a := 5"))
            .unwrap();
        let id = app.document.sheet.regions[note].source_id.clone();
        assert_eq!(app.region_search_results("ОТМЕТКА"), vec![note]);
        assert_eq!(app.region_search_results(&format!("#{id}")), vec![note]);
        assert!(app.region_search_results("нет совпадений").is_empty());

        app.select(note);
        let rect = Rect::from_min_size(Pos2::new(20., 30.), app.document.rects[note].size());
        let tick = |app: &mut Workbench, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 800.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.resize_handle(ui, 1., &[(note, rect)]);
                    });
                },
            );
        };
        let start = rect.right_bottom() - vec2(5., 5.);
        let end = start + vec2(35., 28.);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        tick(&mut app, vec![]);
        tick(
            &mut app,
            vec![egui::Event::PointerMoved(start), button(start, true)],
        );
        tick(&mut app, vec![egui::Event::PointerMoved(end)]);
        tick(&mut app, vec![button(end, false)]);
        let visual = &app.document.sheet.regions[note].visual;
        assert_eq!((visual.left, visual.top), (40., 90.));
        assert_eq!(
            vec2(visual.width, visual.height),
            rect.size() + vec2(35., 28.)
        );
        let saved = app.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Копия".into(), None).unwrap();
        assert_eq!(
            reopened.rects[reopened.by_id(&id).unwrap()].size(),
            rect.size() + vec2(35., 28.)
        );
        app.undo();
        assert_eq!(app.document.rects[note].size(), rect.size());
    }

    #[test]
    fn clipboard_events_transfer_selected_regions_to_another_workbench() {
        let ctx = egui::Context::default();
        let mut source = Workbench::new(&ctx, None).unwrap();
        let input = source
            .document
            .insert(Pos2::new(30., 70.), editing::NewRegion::Formula("a := 2"))
            .unwrap();
        source.document.update_input(input, Some(9.)).unwrap();
        let note = source
            .document
            .insert(
                Pos2::new(150., 100.),
                editing::NewRegion::Text("Отметка буфера"),
            )
            .unwrap();
        let note_id = source.document.sheet.regions[note].source_id.clone();
        let bold = TextFormat {
            bold: true,
            ..TextFormat::for_heading(0)
        };
        let xml = editing::format_text_region(&source.document.xml, &note_id, bold).unwrap();
        source.document = source.document.rebuild(&xml, None).unwrap();
        source.select(input);
        source.toggle_select(note);
        source
            .document
            .insert(
                Pos2::new(30., 180.),
                editing::NewRegion::Text("Не выбранный регион"),
            )
            .unwrap();

        let output = ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Copy],
                ..Default::default()
            },
            |ctx| assert!(source.route_sheet_clipboard(ctx)),
        );
        let payload = output
            .platform_output
            .commands
            .into_iter()
            .find_map(|command| match command {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            })
            .unwrap();
        assert!(!payload.contains("Не выбранный регион"));

        let other_ctx = egui::Context::default();
        let mut target = Workbench::new(&other_ctx, None).unwrap();
        target.caret = Some(Pos2::new(260., 180.));
        let _ = other_ctx.run(
            egui::RawInput {
                events: vec![egui::Event::Paste(payload)],
                ..Default::default()
            },
            |ctx| assert!(target.route_sheet_clipboard(ctx)),
        );
        assert!(target.error.is_none(), "{:?}", target.error);
        assert_eq!(target.document.sheet.regions.len(), 2);
        assert_eq!(target.document.sheet.input_value(0), Some(9.));
        let input = &target.document.sheet.regions[0].visual;
        let note = &target.document.sheet.regions[1].visual;
        assert_eq!((input.left, input.top), (260., 180.));
        assert_eq!((note.left, note.top), (380., 210.));
        assert_eq!(note.text_format, Some(bold));
        target.undo();
        assert!(target.document.sheet.regions.is_empty());
    }

    #[test]
    fn replacing_visible_text_keeps_individual_styles_and_is_undoable() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-page-clipboard.xmcd"),
                "Проверка замены и страниц".into(),
                None,
            )
            .unwrap(),
        );
        let note = app.document.by_id("1").unwrap();
        let hidden = app
            .document
            .insert(Pos2::new(25., 200.), editing::NewRegion::Text("тест скрыт"))
            .unwrap();
        let hidden_id = app.document.sheet.regions[hidden].source_id.clone();
        let area = app.document.insert_area("Скрытый", 150., 250.).unwrap();
        app.document.toggle_area(&area).unwrap();
        let before = app.document.xml.clone();
        assert!(app
            .replace_visible_text("тест", &"x".repeat(24_000), true)
            .is_err());
        assert_eq!(app.document.xml, before);
        assert_eq!(
            app.replace_visible_text("тест", "проверка", true).unwrap(),
            2
        );
        let replaced = app.document.sheet.regions[note]
            .visual
            .rich_text
            .as_ref()
            .unwrap();
        assert_eq!(replaced.body, "проверка и проверка");
        assert!(replaced.format_at(0).bold);
        assert!(replaced.format_at(11).italic);
        assert_eq!(
            app.document.sheet.regions[app.document.by_id(&hidden_id).unwrap()]
                .text
                .as_deref(),
            Some("тест скрыт")
        );

        let saved = app.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Копия".into(), None).unwrap();
        let pages = reopened.print_pages();
        assert_eq!(reopened.page_settings.first_page, 7);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].break_region, Some(reopened.by_id("3").unwrap()));
        assert_eq!(pages[1].top_y, 278.);
        assert_eq!(
            reopened
                .sheet
                .display(reopened.by_id("4").unwrap())
                .unwrap(),
            "9"
        );
        let text = reopened.sheet.regions[reopened.by_id("1").unwrap()]
            .visual
            .rich_text
            .as_ref()
            .unwrap();
        assert_eq!(text.body, "проверка и проверка");
        assert!(text.format_at(0).bold && text.format_at(11).italic);

        app.undo();
        assert_eq!(app.document.xml, before);
    }

    #[test]
    fn special_paste_preserves_text_tables_and_transparent_images() {
        use std::borrow::Cow;

        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let data = "11,12\n21,22";
        app.paste_system_text(data, Pos2::new(20., 10.), SheetPaste::Text)
            .unwrap();
        app.paste_system_text(data, Pos2::new(20., 100.), SheetPaste::Table)
            .unwrap();
        assert_eq!(app.document.sheet.regions[0].text.as_deref(), Some(data));
        assert_eq!(
            app.document.sheet.region_real_matrix(1),
            Some((2, 2, vec![11., 12., 21., 22.]))
        );
        assert!(app
            .paste_system_text("x,y", Pos2::new(20., 180.), SheetPaste::Table)
            .is_err());

        let pixels = vec![240, 25, 50, 255, 10, 40, 80, 52];
        let spec = clipboard_image_spec(arboard::ImageData {
            width: 2,
            height: 1,
            bytes: Cow::Borrowed(&pixels),
        })
        .unwrap();
        app.insert_pasted_region(Pos2::new(20., 200.), editing::NewRegion::Image(&spec))
            .unwrap();
        let saved = app.document.export().unwrap();
        let reopened = Worksheet::load(&saved, "Копия".into(), None).unwrap();
        let image = &reopened.images[&2];
        assert_eq!((image.width, image.height), (2, 1));
        let png = editing::decode_base64(&image.data_base64).unwrap();
        assert_eq!(list_rs::raster::decode_png_rgba(&png), Some((2, 1, pixels)));
    }

    #[test]
    fn aligning_a_group_updates_positions_and_undo_restores_them() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (left, top, source) in [(45., 60., "x := 10"), (260., 115., "x + 1 =")] {
            let index = app
                .document
                .insert(Pos2::new(left, top), editing::NewRegion::Formula(source))
                .unwrap();
            app.toggle_select(index);
        }
        let before = app.document.xml.clone();
        app.align_selected(true);
        assert_eq!(app.document.sheet.regions[1].visual.top, 60.);
        assert_eq!(app.document.sheet.display(1).unwrap(), "11");
        app.align_selected(true);
        assert_eq!(app.undo_stack.len(), 1);
        app.undo();
        assert_eq!(app.document.xml, before);
    }

    #[test]
    fn copy_paste_and_delete_regions_support_undo_redo() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let idx = app
            .document
            .insert(Pos2::new(12., 20.), editing::NewRegion::Formula("x := 10"))
            .unwrap();
        app.select(idx);
        app.copy_selected(&ctx);
        app.paste_clipboard();
        assert_eq!(app.document.sheet.regions.len(), 2);

        app.remove_selected(false, &ctx);
        assert_eq!(app.document.sheet.regions.len(), 1);

        app.undo();
        assert_eq!(app.document.sheet.regions.len(), 2);
    }

    #[test]
    fn palette_inserts_sqrt_and_greek_and_undo_works_without_overflow() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.apply_palette_action(math_view::PaletteAction::Raw("α := "));
        app.apply_palette_action(math_view::PaletteAction::Sqrt);
        app.apply_palette_action(math_view::PaletteAction::Raw("16"));
        let insert = app.insertion.take().unwrap();
        app.commit_insert(&insert, None).unwrap();
        assert_eq!(app.document.sheet.display(0).unwrap(), "4");
        assert_eq!(app.undo_stack.len(), 1);
        app.undo();
        assert!(app.document.sheet.regions.is_empty());
    }

    #[test]
    fn imports_mathcad_xy_plots_and_preserves_binary_content_on_export() {
        let xml = include_str!("../fixtures/Complex_numbers_variant_24_calculations.xmcd");
        let doc = Worksheet::load(xml, "Вариант 24".into(), None).unwrap();
        assert_eq!(doc.errors, 0);
        assert_eq!(doc.plots.len(), 3);
        assert_eq!(doc.skipped_visual, 0);
        for plot in doc.plots.values() {
            assert!(plot.curves.is_ok());
        }
        let exported = doc.export().unwrap();
        assert!(exported.contains("<binaryContent>"));
        let reopened = Worksheet::load(&exported, "Копия".into(), None).unwrap();
        assert_eq!(reopened.plots.len(), 3);
        assert_eq!(reopened.skipped_visual, 0);
    }

    #[test]
    fn parametric_circle_updates_on_parameter_change_and_survives_reopen() {
        let mut doc = Worksheet::blank().unwrap();
        let r_idx = doc
            .insert(Pos2::new(12., 20.), editing::NewRegion::Formula("R := 2"))
            .unwrap();
        let spec = editing::ChartSpec::Parametric {
            x_expr: "R * cos(t)".into(),
            y_expr: "R * sin(t)".into(),
            from: 0.,
            to: std::f64::consts::TAU,
        };
        let options = editing::ChartOptions {
            equal_scale: true,
            markers: true,
            show_legend: true,
            x_label: "X".into(),
            y_label: "Y".into(),
            ..editing::ChartOptions::default()
        };
        let plot_idx = doc
            .insert(
                Pos2::new(12., 70.),
                editing::NewRegion::ChartConfigured(&spec, &options),
            )
            .unwrap();
        let first_pt = doc.plots[&plot_idx].curves.as_ref().unwrap()[0].1[0].unwrap();
        assert!((first_pt[0] - 2.0).abs() < 1e-9);
        assert!(first_pt[1].abs() < 1e-9);

        // Change R from 2 to 5 and check parametric circle radius updates
        doc.update_input(r_idx, Some(5.)).unwrap();
        let updated_pt = doc.plots[&plot_idx].curves.as_ref().unwrap()[0].1[0].unwrap();
        assert!((updated_pt[0] - 5.0).abs() < 1e-9);

        // Export and reopen: radius and all chart options survive round-trip
        let exported = doc.export().unwrap();
        let reopened = Worksheet::load(&exported, "Копия".into(), None).unwrap();
        let reopened_plot = &reopened.plots[&plot_idx];
        let reopened_pt = reopened_plot.curves.as_ref().unwrap()[0].1[0].unwrap();
        assert!((reopened_pt[0] - 5.0).abs() < 1e-9);
        assert_eq!(reopened_plot.options, options);
    }

    #[test]
    fn polar_chart_evaluates_and_survives_roundtrip() {
        let mut doc = Worksheet::blank().unwrap();
        let spec = editing::ChartSpec::Polar {
            expression: "2".into(),
            from: 0.,
            to: std::f64::consts::TAU,
        };
        let plot_idx = doc
            .insert(Pos2::new(12., 20.), editing::NewRegion::Chart(&spec))
            .unwrap();
        let pts = &doc.plots[&plot_idx].curves.as_ref().unwrap()[0].1;
        let p0 = pts[0].unwrap();
        assert!((p0[0] - 2.0).abs() < 1e-9);
        assert!(p0[1].abs() < 1e-9);
        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert!(reopened.plots[&plot_idx].spec.is_polar());
    }

    #[test]
    fn result_formats_inherit_round_trip_and_leave_calculations_unchanged() {
        use editing::ResultDisplayEdit::Format;
        use list_rs::ResultFormat;
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let pressure = app
            .document
            .insert(
                Pos2::new(25., 35.),
                editing::NewRegion::Formula("p := 12500 * Pa"),
            )
            .unwrap();
        let fraction = app
            .document
            .insert(Pos2::new(25., 85.), editing::NewRegion::Formula("1/3 ="))
            .unwrap();
        let matrix = app
            .document
            .insert(
                Pos2::new(25., 130.),
                editing::NewRegion::Formula("[1, 0.25; 12, 1000] ="),
            )
            .unwrap();
        let before = app.document.export().unwrap();
        let original = Worksheet::load(&before, "Report".into(), None).unwrap();
        app.apply_precision(Some(3));
        app.apply_result_display(None, Format(Some(ResultFormat::Engineering)));
        app.select(fraction);
        app.apply_result_display(Some(fraction), Format(Some(ResultFormat::Fraction)));
        app.apply_result_display(Some(matrix), Format(Some(ResultFormat::Fixed)));

        assert_eq!(
            app.document
                .sheet
                .display_with_precision(pressure, Some(3))
                .unwrap(),
            "12.500e3 m^-1 kg s^-2"
        );
        assert_eq!(
            app.document
                .sheet
                .display_with_precision(fraction, Some(3))
                .unwrap(),
            "1/3"
        );
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(matrix, Some(3))
                .unwrap(),
            "1.000\t0.250\n12.000\t1000.000"
        );
        assert_eq!(app.document.sheet.first_difference(&original.sheet), None);
        assert_eq!(
            app.document.sheet.export_csv(matrix, ',', Some(3)).unwrap(),
            original.sheet.export_csv(matrix, ',', Some(3)).unwrap()
        );
        let reopened =
            Worksheet::load(&app.document.export().unwrap(), "Report".into(), None).unwrap();
        assert_eq!(reopened.sheet.result_format, ResultFormat::Engineering);
        assert_eq!(
            reopened.sheet.regions[fraction].result_format,
            Some(ResultFormat::Fraction)
        );
        assert_eq!(reopened.precision, Some(3));
        let html = reopened.build_html_report();
        assert!(html.contains("12.500e3") && html.contains("1/3") && html.contains("0.250"));
        app.undo();
        assert_eq!(app.document.sheet.regions[matrix].result_format, None);
        app.apply_result_display(Some(fraction), Format(None));
        assert_eq!(app.document.sheet.regions[fraction].result_format, None);
        assert_eq!(
            app.document
                .sheet
                .display_with_precision(fraction, Some(3))
                .unwrap(),
            "333.333e-3"
        );
        app.document.set_automatic_recalculation(false);
        app.apply_result_display(None, Format(Some(ResultFormat::Scientific)));
        assert_eq!(
            app.document
                .sheet
                .display_with_precision(fraction, Some(3))
                .unwrap(),
            "3.333e-1",
        );
        app.document.update_input(pressure, Some(25000.)).unwrap();
        let reopened =
            Worksheet::load(&app.document.export().unwrap(), "Report".into(), None).unwrap();
        assert_eq!(reopened.sheet.input_value(pressure), Some(25000.));
    }

    #[test]
    fn result_precision_and_zeros_inherit_independently_in_reports() {
        use editing::ResultDisplayEdit::{Format, RegionPrecision, TrailingZeros};
        use list_rs::ResultFormat;
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let first = app
            .document
            .insert(
                Pos2::new(25., 35.),
                editing::NewRegion::Formula("1.234567 ="),
            )
            .unwrap();
        let second = app
            .document
            .insert(
                Pos2::new(25., 85.),
                editing::NewRegion::Formula("[1, 12.5; 30, 2] ="),
            )
            .unwrap();
        app.apply_precision(Some(3));
        app.apply_result_display(None, Format(Some(ResultFormat::Fixed)));
        app.apply_result_display(None, TrailingZeros(Some(false)));
        app.apply_result_display(Some(first), RegionPrecision(Some(2)));
        app.apply_result_display(Some(second), TrailingZeros(Some(true)));
        app.document.set_automatic_recalculation(false);
        app.apply_result_display(Some(second), RegionPrecision(Some(4)));
        assert_eq!(
            app.document
                .sheet
                .display_with_precision(first, Some(3))
                .unwrap(),
            "1.23"
        );
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(second, Some(3))
                .unwrap(),
            "1.0000\t12.5000\n30.0000\t2.0000"
        );
        let mut reopened =
            Worksheet::load(&app.document.export().unwrap(), "Report".into(), None).unwrap();
        reopened.sheet.full();
        assert_eq!(reopened.sheet.result_trailing_zeros, Some(false));
        assert_eq!(reopened.sheet.regions[second].result_precision, Some(4));
        let html = reopened.build_html_report();
        assert!(html.contains("= 1.23<") && html.contains("30.0000"));
        app.apply_result_display(Some(second), RegionPrecision(None));
        app.apply_result_display(Some(second), TrailingZeros(None));
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(second, Some(3))
                .unwrap(),
            "1\t12.5\n30\t2"
        );
    }

    #[test]
    fn result_radix_inherits_and_preserves_native_xmcd_and_csv() {
        use editing::ResultDisplayEdit::Radix;
        use list_rs::ResultRadix::{Binary, Decimal, Hexadecimal, Octal};
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (i, formula) in ["10 =", "[-10, 8; 1.5, 1 + 2*i] =", "1000 ="]
            .into_iter()
            .enumerate()
        {
            app.document
                .insert(
                    Pos2::new(25., 35. + 55. * i as f32),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
        }
        let mut xml =
            app.document
                .export()
                .unwrap()
                .replacen("<generator>List-rs", "<generator>Mathcad", 1);
        xml = xml.replacen("radix=\"dec\"", "radix=\"hex\"", 1);
        let (matrix_end, _) = xml.match_indices("</math>").nth(1).unwrap();
        xml.insert_str(
            matrix_end,
            r#"<resultFormat><general radix="oct"/></resultFormat>"#,
        );
        app.document = Worksheet::load(&xml, "Native radix".into(), None).unwrap();
        app.document.sheet.full();
        assert_eq!(app.document.sheet.result_radix, Some(Hexadecimal));
        assert_eq!(app.document.sheet.display(0).unwrap(), "0ah");
        assert_eq!(app.document.sheet.display(2).unwrap(), "1e3");
        assert_eq!(
            app.document.sheet.details_with_precision(1, None).unwrap(),
            "-12o\t10o\n1.5\t1 + 2i"
        );
        let csv = app.document.sheet.export_csv(1, ',', None).unwrap();

        app.apply_result_display(None, Radix(Some(Binary)));
        app.apply_result_display(Some(0), Radix(Some(Decimal)));
        app.apply_result_display(Some(1), Radix(None));
        assert_eq!(app.document.sheet.display(0).unwrap(), "10");
        assert_eq!(
            app.document.sheet.details_with_precision(1, None).unwrap(),
            "-1010b\t1000b\n1.5\t1 + 2i"
        );

        let saved = app.document.export().unwrap();
        assert!(saved.contains(r#"radix="hex""#) && saved.contains(r#"<general radix="oct"/>"#));
        let mut reopened = Worksheet::load(&saved, "Copy".into(), None).unwrap();
        reopened.sheet.full();
        assert_eq!(reopened.sheet.result_radix, Some(Binary));
        assert_eq!(reopened.sheet.regions[1].result_radix, None);
        assert!(reopened.build_html_report().contains("-1010b"));
        assert_eq!(reopened.sheet.export_csv(1, ',', None).unwrap(), csv);
        app.apply_result_display(Some(0), Radix(Some(Octal)));
        assert_eq!(app.document.sheet.display(0).unwrap(), "12o");
    }

    #[test]
    fn native_worksheet_result_format_round_trips_with_region_and_sheet_overrides() {
        use editing::ResultDisplayEdit::{ImaginaryUnit, RegionPrecision, ZeroThreshold};
        use list_rs::ResultThreshold::Exponent;
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (i, formula) in ["12.3456 + 2*i =", "3.75 =", "1e-301 ="]
            .into_iter()
            .enumerate()
        {
            app.document
                .insert(
                    Pos2::new(25., 35. + 55. * i as f32),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
        }
        let mut xml =
            app.document
                .export()
                .unwrap()
                .replacen("<generator>List-rs", "<generator>Mathcad", 1);
        let format_start = xml.find("<general precision=").unwrap();
        let format_end = format_start + xml[format_start..].find("/>").unwrap() + 2;
        xml.replace_range(format_start..format_end,
            r#"<decimal precision="2" show-trailing-zeros="true" imaginary-value="j" zero-threshold="300"/>"#,
        );
        let mut tags = xml.match_indices("</math>");
        tags.next().unwrap();
        let (second_end, _) = tags.next().unwrap();
        xml.insert_str(
            second_end,
            r#"<resultFormat><decimal precision="0"/></resultFormat>"#,
        );
        app.document = Worksheet::load(&xml, "Native defaults".into(), None).unwrap();
        app.document.sheet.full();
        assert_eq!(app.document.sheet.display(0).unwrap(), "12.35 + 2.00j");
        assert_eq!(app.document.sheet.display(1).unwrap(), "4");
        assert_eq!(
            app.document.sheet.result_zero_threshold,
            Some(Exponent(300))
        );
        assert_eq!(app.document.sheet.display(2).unwrap(), "0.00");
        app.apply_precision(Some(1));
        app.apply_result_display(None, ImaginaryUnit(Some('i')));
        app.apply_result_display(None, ZeroThreshold(Some(Exponent(307))));
        assert_eq!(
            app.document
                .sheet
                .display_with_precision(0, app.document.precision)
                .unwrap(),
            "12.3 + 2.0i"
        );
        assert_eq!(
            app.document
                .sheet
                .display_with_precision(1, app.document.precision)
                .unwrap(),
            "4"
        );
        app.apply_result_display(Some(1), RegionPrecision(None));
        let copy = app.document.export().unwrap();
        let mut reopened = Worksheet::load(&copy, "Copy".into(), None).unwrap();
        reopened.sheet.full();
        assert!(copy.contains(r#"imaginary-value="j" zero-threshold="300""#));
        assert_eq!(reopened.sheet.result_zero_threshold, Some(Exponent(307)));
        assert!(reopened.build_html_report().contains("3.8"));
        assert!(reopened.build_html_report().contains("12.3 + 2.0i"));
    }

    #[test]
    fn native_region_result_format_survives_xmcd_and_supports_list_overrides() {
        use editing::ResultDisplayEdit::{Format, ImaginaryUnit, RegionPrecision, TrailingZeros};
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (i, formula) in [
            "x := 12.3456",
            "x =",
            "x + 2*i =",
            "x*10 =",
            "[0.0009, 1 + 0.009*i] =",
        ]
        .into_iter()
        .enumerate()
        {
            app.document
                .insert(
                    Pos2::new(25., 35. + 55. * i as f32),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
        }
        let xml = app.document.export().unwrap();
        let mut formats = [
            "",
            r#"<resultFormat><decimal precision="2" show-trailing-zeros="true" radix="dec"/></resultFormat>"#,
            r#"<resultFormat><general precision="4" imaginary-value="j" exponential-threshold="1" radix="dec"/></resultFormat>"#,
            r#"<resultFormat><decimal precision="2" radix="unsupported"/></resultFormat>"#,
            r#"<resultFormat><general zero-threshold="3" complex-threshold="2"/></resultFormat>"#,
        ].into_iter();
        let xml = xml
            .split_inclusive("</math>")
            .map(|part| {
                if let Some(math) = part.strip_suffix("</math>") {
                    format!("{math}{}</math>", formats.next().unwrap())
                } else {
                    part.to_owned()
                }
            })
            .collect::<String>();
        app.document = Worksheet::load(&xml, "Native formats".into(), None).unwrap();
        app.document.sheet.full();
        assert_eq!(app.document.sheet.display(1).unwrap(), "12.35");
        assert_eq!(app.document.sheet.display(2).unwrap(), "1.2346e1 + 2j");
        assert_eq!(app.document.sheet.display(3).unwrap(), "123.456");
        assert_eq!(
            app.document.sheet.details_with_precision(4, None).unwrap(),
            "0\t1"
        );
        let csv = app.document.sheet.export_csv(1, ',', None).unwrap();
        app.apply_result_display(Some(1), Format(None));
        app.apply_result_display(Some(1), RegionPrecision(None));
        app.apply_result_display(Some(1), TrailingZeros(Some(false)));
        app.apply_result_display(Some(2), ImaginaryUnit(None));
        app.apply_result_display(Some(2), RegionPrecision(Some(3)));
        assert_eq!(app.document.sheet.display(2).unwrap(), "1.23e1 + 2i");
        app.apply_result_display(Some(2), RegionPrecision(None));
        assert_eq!(app.document.sheet.display(2).unwrap(), "1.23456e1 + 2i");
        let copy = app.document.export().unwrap();
        assert!(copy.contains(r#"<decimal precision="2" show-trailing-zeros="true" radix="dec"/>"#));
        let mut reopened = Worksheet::load(&copy, "Copy".into(), None).unwrap();
        reopened.sheet.full();
        assert_eq!(reopened.sheet.display(1).unwrap(), "12.3456");
        assert_eq!(reopened.sheet.display(2).unwrap(), "1.23456e1 + 2i");
        assert_eq!(reopened.sheet.export_csv(1, ',', None).unwrap(), csv);
        assert!(reopened.build_html_report().contains("1.23456e1 + 2i"));
    }

    #[test]
    fn result_small_values_round_trip_without_changing_dependents_or_csv() {
        use editing::ResultDisplayEdit::{ComplexThreshold, ZeroThreshold};
        use list_rs::ResultThreshold::{Exponent, Off};
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let [_, scalar, dependent, matrix] = std::array::from_fn(|i| {
            let formulas = [
                "x := 0.0009",
                "x =",
                "10000*x =",
                "[1 + 0.009*i, x; 0.009 - i, -0.5] =",
            ];
            app.document
                .insert(
                    Pos2::new(25., 35. + 55. * i as f32),
                    editing::NewRegion::Formula(formulas[i]),
                )
                .unwrap()
        });
        let csv = app.document.sheet.export_csv(matrix, ',', None).unwrap();
        app.document.set_automatic_recalculation(false);
        app.apply_result_display(None, ZeroThreshold(Some(Exponent(3))));
        app.apply_result_display(None, ComplexThreshold(Some(Exponent(2))));
        assert_eq!(app.document.sheet.display(scalar).unwrap(), "0");
        assert_eq!(app.document.sheet.display(dependent).unwrap(), "9");
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(matrix, None)
                .unwrap(),
            "1\t0\n-1i\t-0.5"
        );

        app.apply_result_display(Some(matrix), ZeroThreshold(Some(Off)));
        let mut reopened =
            Worksheet::load(&app.document.export().unwrap(), "Report".into(), None).unwrap();
        reopened.sheet.full();
        assert_eq!(reopened.sheet.display(scalar).unwrap(), "0");
        assert_eq!(reopened.sheet.display(dependent).unwrap(), "9");
        assert_eq!(
            reopened.sheet.details_with_precision(matrix, None).unwrap(),
            "1\t0.0009\n-1i\t-0.5"
        );
        assert_eq!(reopened.sheet.export_csv(matrix, ',', None).unwrap(), csv);
        let html = reopened.build_html_report();
        assert!(html.contains("= 0<") && html.contains("0.0009") && html.contains("-1i"));

        app.apply_result_display(Some(matrix), ZeroThreshold(None));
        app.apply_result_display(Some(matrix), ComplexThreshold(Some(Off)));
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(matrix, None)
                .unwrap(),
            "1 + 0.009i\t0\n0.009 - 1i\t-0.5"
        );
        assert!(editing::result_display_edit(
            &app.document.xml,
            None,
            &ZeroThreshold(Some(Exponent(308)))
        )
        .is_err());
    }

    #[test]
    fn result_exponent_and_imaginary_settings_round_trip() {
        use editing::ResultDisplayEdit::{ExponentThreshold, ImaginaryUnit};
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let scalar = app
            .document
            .insert(Pos2::new(25., 35.), editing::NewRegion::Formula("1000 ="))
            .unwrap();
        let matrix = app
            .document
            .insert(
                Pos2::new(25., 85.),
                editing::NewRegion::Formula("[1000 + 2*i, -3*i; 1, 0] ="),
            )
            .unwrap();

        app.document.set_automatic_recalculation(false);
        app.apply_result_display(None, ExponentThreshold(Some(3)));
        app.apply_result_display(None, ImaginaryUnit(Some('j')));
        app.apply_result_display(Some(matrix), ExponentThreshold(Some(4)));
        assert_eq!(app.document.sheet.display(scalar).unwrap(), "1e3");
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(matrix, None)
                .unwrap(),
            "1000 + 2j\t-3j\n1\t0"
        );
        let matrix_id = &app.document.sheet.regions[matrix].source_id;
        assert!(editing::result_display_edit(
            &app.document.xml,
            Some(matrix_id),
            &ExponentThreshold(Some(16)),
        )
        .is_err());
        assert!(
            editing::result_display_edit(&app.document.xml, None, &ImaginaryUnit(Some('k')),)
                .is_err()
        );
        let mut reopened =
            Worksheet::load(&app.document.export().unwrap(), "Report".into(), None).unwrap();
        reopened.sheet.full();
        let html = reopened.build_html_report();
        assert!(html.contains("= 1e3<") && html.contains("1000 + 2j"));
        assert!(reopened
            .sheet
            .export_csv(matrix, ',', None)
            .unwrap()
            .contains("1000 + 2i"));

        app.apply_result_display(Some(matrix), ImaginaryUnit(Some('i')));
        app.apply_result_display(Some(matrix), ExponentThreshold(None));
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(matrix, None)
                .unwrap(),
            "1e3 + 2i\t-3i\n1\t0"
        );
        app.apply_result_display(Some(matrix), ImaginaryUnit(None));
        assert_eq!(
            app.document
                .sheet
                .details_with_precision(matrix, None)
                .unwrap(),
            "1e3 + 2j\t-3j\n1\t0"
        );
    }

    #[test]
    fn display_unit_override_and_precision_survive_xmcd_roundtrip() {
        let mut doc = Worksheet::demo().unwrap();
        // Region 5 is `p =` -> initially `1 MPa`
        assert_eq!(
            doc.sheet.display_with_precision(5, doc.precision).unwrap(),
            "1 MPa"
        );
        // Switch display unit to kPa -> `1000 kPa`
        doc.set_display_unit(5, Some("kPa")).unwrap();
        assert_eq!(
            doc.sheet.display_with_precision(5, doc.precision).unwrap(),
            "1000 kPa"
        );
        // Incompatible unit fails and preserves `1000 kPa`
        assert!(doc.set_display_unit(5, Some("mm")).is_err());
        assert_eq!(
            doc.sheet.display_with_precision(5, doc.precision).unwrap(),
            "1000 kPa"
        );
        // Set precision to 3 significant digits
        doc.set_precision(Some(3)).unwrap();
        assert_eq!(doc.precision, Some(3));
        // Export and reopen preserves both display unit and precision
        let xml = doc.export().unwrap();
        let reopened = Worksheet::load(&xml, "Копия".into(), None).unwrap();
        assert_eq!(reopened.precision, Some(3));
        assert_eq!(
            reopened
                .sheet
                .display_with_precision(5, reopened.precision)
                .unwrap(),
            "1000 kPa"
        );
    }

    #[test]
    fn linterp_and_statistics_evaluate_on_worksheet() {
        let mut doc = Worksheet::blank().unwrap();
        doc.insert(
            Pos2::new(12., 10.),
            editing::NewRegion::Formula("vx := [0; 2; 4]"),
        )
        .unwrap();
        doc.insert(
            Pos2::new(12., 45.),
            editing::NewRegion::Formula("vy := [0; 10; 30]"),
        )
        .unwrap();
        let interp = doc
            .insert(
                Pos2::new(12., 80.),
                editing::NewRegion::Formula("linterp(vx, vy, 3) ="),
            )
            .unwrap();
        assert_eq!(doc.sheet.display(interp).unwrap(), "20");
        let med = doc
            .insert(
                Pos2::new(12., 115.),
                editing::NewRegion::Formula("median(vy) ="),
            )
            .unwrap();
        assert_eq!(doc.sheet.display(med).unwrap(), "10");
    }

    #[test]
    fn table_editor_keeps_cell_precision_and_geometry_after_reopen() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let values = vec![
            1.2345678901234567,
            9.87654321098765e-19,
            3.,
            4.,
            5.,
            6.,
            7.,
            8.,
            9.,
            10.,
            11.,
            12.,
        ];
        let table = data_io::CsvTable {
            headers: Vec::new(),
            rows: 6,
            cols: 2,
            values: values.clone(),
        };
        let editor = TableEditor::from_csv("Data".into(), table, None);
        app.commit_table(&editor).unwrap();
        app.commit_table(&TableEditor::empty("Data2", 6, 2))
            .unwrap();
        let copy = app.document.export().unwrap();
        let reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        assert_eq!(reopened.sheet.region_real_matrix(0), Some((6, 2, values)));
        let first = &reopened.sheet.regions[0].visual;
        let next = &reopened.sheet.regions[1].visual;
        assert!(first.height >= 115.);
        assert!(next.top >= first.top + first.height);
        assert!(copy.contains("<ml:matrix rows=\"6\" cols=\"2\">"));

        app.open_table_for_region(1);
        let mut edit = app.table_editor.take().unwrap();
        edit.resize(9, 2);
        edit.cells[17] = "2.345678901234567".into();
        app.commit_table(&edit).unwrap();
        let changed = app.document.export().unwrap();
        let reopened = Worksheet::load(&changed, "Копия".into(), None).unwrap();
        let (rows, cols, values) = reopened.sheet.region_real_matrix(1).unwrap();
        assert_eq!((rows, cols, values[17]), (9, 2, 2.345678901234567));
        assert!(reopened.sheet.regions[1].visual.height > next.height);
    }

    #[test]
    fn csv_table_import_column_formula_chart_and_csv_export_pipeline() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let path = std::env::temp_dir().join(format!("list-table-{}.csv", std::process::id()));
        std::fs::write(&path, "t, horizontal, time;y\n0;0\n1;2\n2;8\n").unwrap();
        let mut editor = TableEditor::empty("Data", 1, 1);
        editor.load_file(path.clone());
        assert!(editor.file.as_ref().unwrap().needs_read);
        editor.file.as_mut().unwrap().options.delimiter = Some(';');
        editor.read_file();
        std::fs::remove_file(path).unwrap();
        assert!(!editor.file.as_ref().unwrap().needs_read);
        app.commit_table(&editor).unwrap();

        // Use column 0 and column 1 in formulas and in a chart
        app.document
            .insert(
                Pos2::new(12., 80.),
                editing::NewRegion::Formula("X := col(Data, 0)"),
            )
            .unwrap();
        let y_idx = app
            .document
            .insert(
                Pos2::new(12., 120.),
                editing::NewRegion::Formula("Y := col(Data, 1) * 2"),
            )
            .unwrap();
        let spec = editing::ChartSpec::Vectors {
            x: "X".into(),
            y: "Y".into(),
        };
        let plot_idx = app
            .document
            .insert(Pos2::new(12., 160.), editing::NewRegion::Chart(&spec))
            .unwrap();
        assert_eq!(
            app.document.plots[&plot_idx].curves.as_ref().unwrap()[0].1,
            vec![Some([0., 0.]), Some([1., 4.]), Some([2., 16.])]
        );

        // Export computed column Y to CSV with chosen precision
        let csv = app.document.sheet.export_csv(y_idx, ';', Some(4)).unwrap();
        assert_eq!(csv, "0\n4\n16\n");
    }

    #[test]
    fn xlsx_table_import_chart_and_reimport_pipeline() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/table-import.xlsx");
        let mut editor = TableEditor::empty("Data", 1, 1);
        editor.load_file(path);
        assert_eq!(editor.cells, ["99"]);
        let file = editor.file.as_mut().unwrap();
        file.xlsx_sheet = "Data Set".into();
        file.xlsx_range = "B2:C5".into();
        file.headers = true;
        editor.read_file();
        assert!(editor.file.as_ref().unwrap().needs_read);
        assert!(editor.error.as_deref().unwrap().contains("C5"));
        editor.file.as_mut().unwrap().xlsx_range = "B2:C4".into();
        editor.read_file();
        assert!(!editor.file.as_ref().unwrap().needs_read);
        assert_eq!(editor.headers, ["Time", "Signal"]);
        app.commit_table(&editor).unwrap();
        for (top, formula) in [(80., "X := col(Data, 0)"), (120., "Y := col(Data, 1) * 2")] {
            app.document
                .insert(Pos2::new(12., top), editing::NewRegion::Formula(formula))
                .unwrap();
        }
        let plot = app
            .document
            .insert(
                Pos2::new(12., 160.),
                editing::NewRegion::Chart(&editing::ChartSpec::Vectors {
                    x: "X".into(),
                    y: "Y".into(),
                }),
            )
            .unwrap();
        let expected = [Some([1., 9.]), Some([2., 15.])];
        assert_eq!(
            app.document.plots[&plot].curves.as_ref().unwrap()[0].1,
            expected
        );
        let csv = app.document.sheet.export_csv(2, ',', None).unwrap();
        let reimported = data_io::parse_csv(&csv).unwrap();
        assert_eq!(reimported.values, [9., 15.]);
        let reopened =
            Worksheet::load(&app.document.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(
            reopened.plots[&plot].curves.as_ref().unwrap()[0].1,
            expected
        );
    }

    #[test]
    fn mixed_table_reopens_with_headers_and_chart_gaps() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let csv = "Time;Value;\"Note\r\ntext\"\n0;1;\"007\"\n1;;\"A & \"\"B\"\"\"\n2;4;\"x\"\n";
        let imported = data_io::parse_mixed_csv(csv, Some(';'), true).unwrap();
        let mut editor = TableEditor::empty("Data", imported.rows, imported.cols);
        editor.mixed = true;
        editor.headers = imported.headers.clone();
        editor.cells = imported
            .cells
            .iter()
            .map(|cell| cell.editor_text())
            .collect();
        app.commit_table(&editor).unwrap();
        for (top, formula) in [
            (100., "X := col(Data, 0)"),
            (135., "Y := col(Data, 1)"),
            (170., "Data[1, 2] ="),
        ] {
            app.document
                .insert(Pos2::new(12., top), editing::NewRegion::Formula(formula))
                .unwrap();
        }
        assert_eq!(app.document.sheet.display(3).unwrap(), "\"A & \"\"B\"\"\"");
        let plot = app
            .document
            .insert(
                Pos2::new(12., 210.),
                editing::NewRegion::Chart(&editing::ChartSpec::Vectors {
                    x: "X".into(),
                    y: "Y".into(),
                }),
            )
            .unwrap();
        let expected = [Some([0., 1.]), None, Some([2., 4.])];
        assert_eq!(
            app.document.plots[&plot].curves.as_ref().unwrap()[0].1,
            expected
        );
        app.replace(
            Worksheet::load(&app.document.export().unwrap(), "Копия".into(), None).unwrap(),
        );
        app.open_table_for_region(0);
        let mut editor = app.table_editor.take().unwrap();
        assert!(editor.mixed);
        assert_eq!(editor.headers, imported.headers);
        let saved = app
            .document
            .sheet
            .export_csv_with_headers(0, ';', None)
            .unwrap();
        assert_eq!(
            data_io::parse_mixed_csv(&saved, Some(';'), true).unwrap(),
            imported
        );
        assert!(app.document.sheet.export_prn(0).is_err());
        editor.headers[0] = "Seconds".into();
        editor.cells[4] = "3.5".into();
        app.commit_table(&editor).unwrap();
        assert_eq!(
            app.document.sheet.regions[0].visual.table_headers[0],
            "Seconds"
        );
        assert_eq!(
            app.document.plots[&plot].curves.as_ref().unwrap()[0].1[1],
            Some([1., 3.5])
        );
    }

    #[test]
    fn global_definition_syntax_evaluates_above_and_survives_export() {
        let mut doc = Worksheet::blank().unwrap();
        let eval_idx = doc
            .insert(
                Pos2::new(12., 20.),
                editing::NewRegion::Formula("g === 9.81"),
            )
            .unwrap();
        assert_eq!(eval_idx, 0);
        // Insert a formula ABOVE g === 9.81 (at top=5) that uses g
        let above = doc
            .insert(
                Pos2::new(12., 5.),
                editing::NewRegion::Formula("w := 2 * g ="),
            )
            .unwrap();
        assert_eq!(doc.sheet.display(above).unwrap(), "19.62");

        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(reopened.sheet.display(0).unwrap(), "19.62");
    }

    #[test]
    fn text_toolbar_format_survives_editing_export_and_undo() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let text = app
            .document
            .insert(
                Pos2::new(18., 24.),
                editing::NewRegion::StyledText(
                    "Расчёт & проверка\nИтог",
                    editing::TextStyle::Heading1,
                ),
            )
            .unwrap();
        let input = app
            .document
            .insert(Pos2::new(18., 200.), editing::NewRegion::Formula("x := 2"))
            .unwrap();
        app.document.update_input(input, Some(4.)).unwrap();
        app.select(text);
        let initial = app.document.sheet.regions[text].visual.text_format.unwrap();
        let format = TextFormat {
            font: TextFont::Times,
            size: 24,
            bold: false,
            italic: true,
            underline: true,
            alignment: TextAlignment::Center,
            script: TextScript::Baseline,
        };
        app.apply_text_format(text, format).unwrap();
        assert_eq!(
            app.document.sheet.regions[text].visual.text_format,
            Some(format)
        );
        assert_eq!(app.document.sheet.input_value(input), Some(4.));
        app.undo();
        assert_eq!(
            app.document.sheet.regions[text].visual.text_format,
            Some(initial)
        );
        app.redo();
        assert_eq!(
            app.document.sheet.regions[text].visual.text_format,
            Some(format)
        );
        app.document
            .replace_text(
                text,
                "Новый заголовок\nПараметры",
                editing::TextStyle::Heading1,
            )
            .unwrap();
        let copy = app.document.export().unwrap();
        let reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        assert_eq!(
            reopened.sheet.regions[text].visual.text_format,
            Some(format)
        );
        assert_eq!(reopened.sheet.regions[text].visual.heading, 1);
        assert_eq!(
            reopened.sheet.regions[text].text.as_deref(),
            Some("Новый заголовок\nПараметры")
        );
        assert_eq!(reopened.sheet.input_value(input), Some(4.));
        let html = reopened.build_html_report();
        assert!(html.contains("font-family:'Times New Roman',serif;font-size:24pt;font-weight:normal;font-style:italic;text-decoration:underline;text-align:center"));
        let id = reopened.sheet.regions[text].source_id.clone();
        let copied = editing::copy_regions(&copy, &[id]).unwrap();
        let (pasted, _) = editing::paste_regions(list_rs::BLANK, &copied, 18., 24.).unwrap();
        let pasted = Worksheet::load(&pasted, "Вставка".into(), None).unwrap();
        assert_eq!(pasted.sheet.regions[0].visual.text_format, Some(format));
    }

    #[test]
    fn file_properties_rebase_input_ranges_without_changing_history_on_cancel() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let xml = include_str!("../fixtures/editor-page-clipboard.xmcd");
        app.replace(Worksheet::load(xml, "Проверка".into(), None).unwrap());
        let index = app.document.by_id("2").unwrap();
        app.document.update_input(index, Some(5.)).unwrap();
        let before = app.document.xml.clone();
        let frame = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            )
        };
        app.open_file_properties();
        frame(&mut app, vec![]);
        assert!(!app.sheet_commands_available(&ctx));
        let title_id = ctx.memory(|m| m.focused()).unwrap();
        frame(&mut app, vec![egui::Event::Text("Черновик".into())]);
        assert!(ctx.read_response(title_id).unwrap().rect.width() >= 300.);
        assert_eq!(app.file_dialog.as_ref().unwrap().fields.title, "Черновик");
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(app.file_dialog.is_none());
        assert_eq!(app.document.xml, before);
        assert!(app.undo_stack.is_empty());

        let fields = editing::FileProperties {
            title: "Тест <1> & 2".into(),
            ..Default::default()
        };
        app.apply_file_properties(&fields).unwrap();
        app.apply_file_properties(&fields).unwrap();
        assert_eq!(app.undo_stack.len(), 1);
        assert!(app.document.unsaved);
        assert_eq!(app.document.sheet.input_value(index), Some(5.));
        let copy = app.document.export().unwrap();
        let reopened = Worksheet::load(&copy, "Копия".into(), None).unwrap();
        assert_eq!(editing::FileProperties::read(&copy).unwrap(), fields);
        assert_eq!(
            reopened
                .sheet
                .display(reopened.by_id("4").unwrap())
                .unwrap(),
            "25"
        );
        assert_eq!(reopened.page_settings.first_page, 7);
        assert_eq!(reopened.print_pages().len(), 2);
        app.undo();
        assert_eq!(app.document.xml, before);
        assert_eq!(app.document.sheet.input_value(index), Some(5.));
        app.redo();
        assert_eq!(app.document.export().unwrap(), copy);
    }

    #[test]
    fn print_shortcut_and_page_template_preserve_numbering_and_allow_undo() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let settings = editing::PageSettings {
            first_page: 7,
            ..editing::PageSettings::default()
        };
        app.document.set_page_settings(&settings).unwrap();
        let tick = |app: &mut Workbench, modifiers, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            )
        };
        let key = |key, modifiers, pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        let none = egui::Modifiers::NONE;
        let ctrl = egui::Modifiers::CTRL;
        let _ = tick(&mut app, ctrl, vec![key(Key::P, ctrl, true)]);
        assert!(matches!(app.report_dialog.as_ref(), Some(dialog)
            if matches!(dialog.format, ReportFormat::Print) && dialog.first == 7 && dialog.last == 7));
        let _ = tick(&mut app, none, vec![key(Key::P, ctrl, false)]);
        let _ = tick(&mut app, none, vec![key(Key::Escape, none, true)]);
        assert!(app.report_dialog.is_none());
        let _ = tick(&mut app, none, vec![key(Key::Escape, none, false)]);

        app.page_dialog = Some(app.document.page_settings.clone());
        let click = |app: &mut Workbench, label: &str| {
            let frame = tick(app, none, vec![]);
            let at = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing button {label}"));
            for pressed in [true, false] {
                let _ = tick(
                    app,
                    none,
                    vec![
                        egui::Event::PointerMoved(at),
                        egui::Event::PointerButton {
                            pos: at,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: none,
                        },
                    ],
                );
            }
        };
        let _ = tick(&mut app, none, vec![]);
        click(&mut app, "Шаблоны страницы");
        click(&mut app, "Широкие графики");
        assert_eq!(app.document.page_settings, settings);
        assert!(app.page_dialog.as_ref().unwrap().paper.unwrap().landscape);
        click(&mut app, "Применить");
        assert!(app.page_dialog.is_none());
        let reopened =
            Worksheet::load(&app.document.export().unwrap(), "Отчёт".into(), None).unwrap();
        assert!(reopened.page_settings.paper.unwrap().landscape);
        assert_eq!(reopened.page_settings.first_page, 7);
        app.undo();
        assert_eq!(app.document.page_settings, settings);
    }

    #[test]
    fn page_break_manager_removes_manual_break_and_undo_restores_it() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let note = app
            .document
            .insert(
                Pos2::new(25., 35.),
                editing::NewRegion::Text("Разрыв страницы"),
            )
            .unwrap();
        let marker = app
            .document
            .insert(Pos2::new(25., 100.), editing::NewRegion::PageBreak)
            .unwrap();
        app.document
            .insert(Pos2::new(25., 155.), editing::NewRegion::Formula("2^3 ="))
            .unwrap();
        let marker_id = app.document.sheet.regions[marker].source_id.clone();
        let pages = app.document.print_pages();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].region_indices, vec![note]);
        assert_eq!(pages[0].break_region, Some(marker));
        app.open_sheet_search(SheetSearchMode::PageBreaks);
        let tick = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.region_search_dialog(ctx),
            )
        };
        let _ = tick(&mut app, vec![]);
        let frame = tick(&mut app, vec![]);
        let remove = frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Удалить разрыв" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("manual break delete button");
        for pressed in [true, false] {
            let _ = tick(
                &mut app,
                vec![
                    egui::Event::PointerMoved(remove),
                    egui::Event::PointerButton {
                        pos: remove,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert_eq!(app.document.print_pages().len(), 1);
        assert!(app.document.by_id(&marker_id).is_err());
        assert_eq!(
            app.document.sheet.regions[note].text.as_deref(),
            Some("Разрыв страницы")
        );
        app.undo();
        let pages = app.document.print_pages();
        assert_eq!(pages.len(), 2);
        assert_eq!(
            pages[0].break_region,
            Some(app.document.by_id(&marker_id).unwrap())
        );
    }

    #[test]
    fn styled_text_page_break_settings_and_multipage_report_roundtrip() {
        let mut doc = Worksheet::blank().unwrap();
        let t_idx = doc
            .insert(
                Pos2::new(12., 10.),
                editing::NewRegion::StyledText("Введение", editing::TextStyle::Normal),
            )
            .unwrap();
        doc.replace_text(t_idx, "Отчёт по механике", editing::TextStyle::Heading1)
            .unwrap();
        doc.insert(
            Pos2::new(12., 60.),
            editing::NewRegion::Formula("m := 5 * kg"),
        )
        .unwrap();
        doc.insert(Pos2::new(12., 110.), editing::NewRegion::PageBreak)
            .unwrap();
        let spec = editing::ChartSpec::Function {
            expression: "x^2".into(),
            from: -2.,
            to: 2.,
        };
        doc.insert(Pos2::new(12., 150.), editing::NewRegion::Chart(&spec))
            .unwrap();
        let settings = editing::PageSettings {
            header: "Кафедра механики · {page}".into(),
            footer: "Лист · {title}".into(),
            show_page_numbers: true,
            page_height: 800.0,
            paper: Some(editing::PaperLayout {
                landscape: true,
                left: 18.,
                ..editing::PaperLayout::default()
            }),
            first_page: 5,
        };
        doc.set_page_settings(&settings).unwrap();

        let reopened = Worksheet::load(&doc.export().unwrap(), "Отчёт".into(), None).unwrap();
        assert_eq!(reopened.page_settings, settings);
        assert_eq!(reopened.sheet.regions[0].visual.heading, 1);
        let html = reopened.build_html_report();
        assert!(html.contains("Отчёт по механике"));
        assert!(html.contains("Кафедра механики · 5"));
        assert!(html.contains("Кафедра механики · 6"));
        assert!(html.contains("Стр. 5"));
        assert!(html.contains("Стр. 6"));
        assert!(html.contains("<svg class=\"chart-svg\""));

        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(reopened);
        app.print_preview = true;
        let frame = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1040., 800.))),
                ..Default::default()
            },
            |ctx| app.workspace(ctx),
        );
        for expected in ["Кафедра механики · 5", "Кафедра механики · 6", "Стр. 6"]
        {
            assert!(
                frame.shapes.iter().any(|shape| matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.text() == expected
                )),
                "{expected}"
            );
        }
    }

    #[test]
    fn mixed_paragraph_styles_survive_xmcd_clipboard_and_report() {
        use editing::TextStyle;

        let mut document = Worksheet::blank().unwrap();
        let original = "Расчёт балки\nМатериал\tСталь\nСверено инженером\n";
        let mut rich = StyledText::plain(original, TextFormat::for_heading(0));
        rich.apply_paragraph_format(0..0, |format| format.style = TextStyle::Heading1);
        let middle = "Расчёт балки\n".chars().count();
        rich.apply_paragraph_format(middle..middle, |format| {
            format.alignment = TextAlignment::Center;
        });
        let last = "Расчёт балки\nМатериал\tСталь\n".chars().count();
        rich.apply_paragraph_format(last..last, |format| {
            format.style = TextStyle::Heading2;
            format.alignment = TextAlignment::Right;
        });
        rich.apply(last..last + 7, |format| format.italic = true);

        let index = document
            .insert(Pos2::new(12., 20.), editing::NewRegion::Text(original))
            .unwrap();
        let id = document.sheet.regions[index].source_id.clone();
        let edited =
            editing::replace_rich_text_region(&document.xml, &id, &rich, TextStyle::Normal)
                .unwrap();
        let reopened = Worksheet::load(&edited, "Копия".into(), None).unwrap();
        let imported = reopened.sheet.regions[index]
            .visual
            .rich_text
            .as_ref()
            .unwrap();
        assert_eq!(imported.body, original);
        let formats: Vec<_> = imported.paragraphs().map(|p| p.format).collect();
        assert_eq!(
            formats,
            rich.paragraphs().map(|p| p.format).collect::<Vec<_>>()
        );
        assert!(imported.format_at(last).italic);

        let items = editing::copy_regions(&edited, &[id]).unwrap();
        let portable = editing::encode_region_clipboard(&items).unwrap();
        let items = editing::decode_region_clipboard(&portable).unwrap();
        let (pasted, _) = editing::paste_regions(list_rs::BLANK, &items, 30., 35.).unwrap();
        let pasted = Worksheet::load(&pasted, "Буфер".into(), None).unwrap();
        let cloned = pasted.sheet.regions[0].visual.rich_text.as_ref().unwrap();
        assert_eq!(cloned.body, original);
        assert_eq!(
            cloned.paragraphs().map(|p| p.format).collect::<Vec<_>>(),
            formats
        );

        let html = report::render_html_report(
            "Проверка",
            &reopened.sheet,
            &HashMap::new(),
            &reopened.page_settings,
            None,
        );
        assert!(html.contains(
            r#"<h1 class="txt" style="white-space:pre-wrap;tab-size:4;text-align:left">"#
        ));
        assert!(html.contains(
            r#"<h2 class="txt" style="white-space:pre-wrap;tab-size:4;text-align:right">"#
        ));
        assert!(html.contains("text-align:center"));
        assert!(html.contains("Материал\tСталь"));
    }

    #[test]
    fn lists_keep_their_items_and_restart_after_a_plain_paragraph() {
        let mut doc = Worksheet::blank().unwrap();
        let body = "Сталь\nБетон\nПроверить\nСверить\nПримечание\nПодписать";
        let mut rich = StyledText::plain(body, TextFormat::for_heading(0));
        let mut start = 0;
        for (line, list) in body.lines().zip([
            ParagraphList::Bulleted,
            ParagraphList::Bulleted,
            ParagraphList::Numbered,
            ParagraphList::Numbered,
            ParagraphList::None,
            ParagraphList::Numbered,
        ]) {
            rich.apply_paragraph_format(start..start, |format| format.list = list);
            start += line.chars().count() + 1;
        }
        rich.sync(&body.replace("Сверить", "Сверить\nУточнить"));
        let index = doc
            .insert(Pos2::new(12., 20.), editing::NewRegion::Text(body))
            .unwrap();
        let id = doc.sheet.regions[index].source_id.clone();
        let xml =
            editing::replace_rich_text_region(&doc.xml, &id, &rich, editing::TextStyle::Normal)
                .unwrap();
        let items = editing::copy_regions(&xml, &[id]).unwrap();
        let payload = editing::encode_region_clipboard(&items).unwrap();
        let items = editing::decode_region_clipboard(&payload).unwrap();
        let (copy, _) = editing::paste_regions(list_rs::BLANK, &items, 12., 20.).unwrap();
        let reopened = Worksheet::load(&copy, "Списки".into(), None).unwrap();
        let text = reopened.sheet.regions[0].visual.rich_text.as_ref().unwrap();
        assert_eq!(text.body, rich.body);
        assert_eq!(
            text.paragraphs()
                .map(|p| (p.format.list, p.number))
                .collect::<Vec<_>>(),
            [
                (ParagraphList::Bulleted, 0),
                (ParagraphList::Bulleted, 0),
                (ParagraphList::Numbered, 1),
                (ParagraphList::Numbered, 2),
                (ParagraphList::Numbered, 3),
                (ParagraphList::None, 0),
                (ParagraphList::Numbered, 1)
            ],
        );
        let html = report::render_html_report(
            "Списки",
            &reopened.sheet,
            &HashMap::new(),
            &reopened.page_settings,
            None,
        );
        assert_eq!(html.matches("<ul ").count(), 1);
        assert_eq!(html.matches("<ol ").count(), 2);
        assert_eq!(html.matches("<li>").count(), 6);
        assert!(html.contains("</li></ul><ol "));
    }

    #[test]
    fn text_selection_menu_uses_editor_clipboard_without_changing_other_styles() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/editor-page-clipboard.xmcd"),
                "Проверка текстового меню".into(),
                None,
            )
            .unwrap(),
        );
        let before = app.document.xml.clone();
        app.edit_text(app.document.by_id("1").unwrap());
        let tick = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.insert_dialog(ctx),
            )
        };
        let key = |key, modifiers, pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        tick(&mut app, Vec::new());
        let output = tick(&mut app, Vec::new());
        let field = output
            .shapes
            .iter()
            .rev()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "тест и тест" => {
                    Some(text)
                }
                _ => None,
            })
            .unwrap();
        let point = |index| {
            field.pos
                + field
                    .galley
                    .pos_from_cursor(egui::text::CCursor::new(index))
                    .center()
                    .to_vec2()
        };
        let pointer = |pos, button, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button,
            modifiers: egui::Modifiers::NONE,
        };
        let primary = egui::PointerButton::Primary;
        let secondary = egui::PointerButton::Secondary;
        let start = point(0);
        let end = point(4);
        tick(
            &mut app,
            vec![
                egui::Event::PointerMoved(start),
                pointer(start, primary, true),
            ],
        );
        tick(&mut app, vec![egui::Event::PointerMoved(end)]);
        tick(&mut app, vec![pointer(end, primary, false)]);
        let selection = |app: &Workbench| {
            let DraftRegion::Text { selection, .. } = &app.insertion.as_ref().unwrap().draft else {
                unreachable!()
            };
            selection.map(|range| range.as_sorted_char_range())
        };
        assert_eq!(selection(&app), Some(0..4));
        let center = point(2);
        tick(
            &mut app,
            vec![
                egui::Event::PointerMoved(center),
                pointer(center, secondary, true),
            ],
        );
        tick(&mut app, vec![pointer(center, secondary, false)]);
        assert_eq!(selection(&app), Some(0..4));
        let menu = tick(&mut app, Vec::new());
        let button = |output: &egui::FullOutput, caption| {
            output
                .shapes
                .iter()
                .rev()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let _ = button(&menu, "Копировать");
        // Dismiss the pointer menu, then reopen it without touching the mouse.
        tick(
            &mut app,
            vec![key(Key::Escape, egui::Modifiers::NONE, true)],
        );
        tick(
            &mut app,
            vec![key(Key::Escape, egui::Modifiers::NONE, false)],
        );
        assert!(!egui::Popup::is_any_open(&ctx));
        assert_eq!(selection(&app), Some(0..4));
        tick(&mut app, vec![key(Key::F10, egui::Modifiers::SHIFT, true)]);
        let menu = tick(&mut app, vec![key(Key::F10, egui::Modifiers::SHIFT, false)]);
        assert!(egui::Popup::is_any_open(&ctx));
        let _ = button(&menu, "Копировать");
        for _ in 0..2 {
            tick(
                &mut app,
                vec![key(Key::ArrowDown, egui::Modifiers::NONE, true)],
            );
            tick(
                &mut app,
                vec![key(Key::ArrowDown, egui::Modifiers::NONE, false)],
            );
            assert_eq!(selection(&app), Some(0..4));
        }
        let output = tick(&mut app, vec![key(Key::Enter, egui::Modifiers::NONE, true)]);
        tick(
            &mut app,
            vec![key(Key::Enter, egui::Modifiers::NONE, false)],
        );
        assert!(output.viewport_output.values().any(|output| {
            output
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::RequestCopy))
        }));
        let output = tick(&mut app, vec![egui::Event::Copy]);
        assert!(output
            .platform_output
            .commands
            .contains(&egui::OutputCommand::CopyText("тест".into())));

        tick(&mut app, vec![key(Key::F10, egui::Modifiers::SHIFT, true)]);
        let output = tick(&mut app, vec![key(Key::F10, egui::Modifiers::SHIFT, false)]);
        let paste = button(&output, "Вставить");
        tick(
            &mut app,
            vec![
                egui::Event::PointerMoved(paste),
                pointer(paste, primary, true),
            ],
        );
        let output = tick(&mut app, vec![pointer(paste, primary, false)]);
        assert!(output.viewport_output.values().any(|output| {
            output
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::RequestPaste))
        }));
        tick(&mut app, vec![egui::Event::Paste("новый".into())]);
        let DraftRegion::Text { body, rich, .. } = &app.insertion.as_ref().unwrap().draft else {
            unreachable!()
        };
        assert_eq!(body, "новый и тест");
        let rich = rich.as_ref().unwrap();
        assert!(rich.format_at(0).bold);
        assert!(rich.format_at(8).italic);
        assert_eq!(app.document.xml, before);
    }

    #[test]
    fn text_dialog_preserves_lists_indices_links_and_inline_calculations() {
        use egui::{Event, FullOutput, Modifiers, PointerButton};

        fn text_shape<'a>(frame: &'a FullOutput, text: &str) -> &'a egui::epaint::TextShape {
            frame
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(shape) if shape.galley.text() == text => Some(shape),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing rendered text: {text}"))
        }

        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let body = "Сталь\nБетон\nПроверить\nСверить\nПримечание: {{ 2^3 }}\nПодписать";
        let index = app
            .document
            .insert(Pos2::new(12., 20.), editing::NewRegion::Text(body))
            .unwrap();
        app.edit_text(index);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut time = 0.0;
        let mut tick = |events: Vec<Event>| {
            time += 0.35;
            let modifiers = events
                .iter()
                .find_map(|event| match event {
                    Event::PointerButton { modifiers, .. } => Some(*modifiers),
                    _ => None,
                })
                .unwrap_or_default();
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 650.))),
                    time: Some(time),
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.workspace(ctx);
                    app.insert_dialog(ctx);
                },
            )
        };
        tick(vec![]);
        let mut frame = tick(vec![]);
        for (first, last, label) in [
            ("Сталь", "Бетон", "Маркированный"),
            ("Проверить", "Сверить", "Нумерованный"),
            ("Подписать", "Подписать", "Нумерованный"),
        ] {
            let field = text_shape(&frame, body);
            let cursor = |byte| {
                let index = body[..byte].chars().count();
                let local = field
                    .galley
                    .pos_from_cursor(egui::text::CCursor::new(index));
                field.pos + local.center().to_vec2()
            };
            let start = cursor(body.find(first).unwrap());
            let end = cursor(body.find(last).unwrap() + last.len());
            tick(vec![Event::PointerMoved(start), button(start, true)]);
            tick(vec![Event::PointerMoved(end)]);
            frame = tick(vec![button(end, false)]);

            let control = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(shape)
                        if matches!(
                            shape.galley.text(),
                            "Без списка" | "Маркированный" | "Нумерованный"
                        ) =>
                    {
                        Some(shape.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("list control");
            tick(vec![Event::PointerMoved(control), button(control, true)]);
            tick(vec![button(control, false)]);
            frame = tick(vec![]);
            let option = text_shape(&frame, label).visual_bounding_rect().center();
            tick(vec![Event::PointerMoved(option), button(option, true)]);
            tick(vec![button(option, false)]);
            frame = tick(vec![]);
        }
        for (word, label) in [("Сталь", "x²"), ("Бетон", "x₂")] {
            let field = text_shape(&frame, body);
            let start_index = body[..body.find(word).unwrap()].chars().count();
            let cursor = |index| {
                field.pos
                    + field
                        .galley
                        .pos_from_cursor(egui::text::CCursor::new(index))
                        .center()
                        .to_vec2()
            };
            let start = cursor(start_index);
            let end = cursor(start_index + word.chars().count());
            tick(vec![Event::PointerMoved(start), button(start, true)]);
            tick(vec![Event::PointerMoved(end)]);
            frame = tick(vec![button(end, false)]);
            let control = text_shape(&frame, label).visual_bounding_rect().center();
            tick(vec![Event::PointerMoved(control), button(control, true)]);
            tick(vec![button(control, false)]);
            frame = tick(vec![]);
        }
        let link_button = text_shape(&frame, "Ссылка…")
            .visual_bounding_rect()
            .center();
        tick(vec![
            Event::PointerMoved(link_button),
            button(link_button, true),
        ]);
        tick(vec![button(link_button, false)]);
        let address = "https://example.com/guide?a=1&b=2";
        frame = tick(vec![Event::Text(address.into())]);
        let save_link = text_shape(&frame, "Применить ссылку")
            .visual_bounding_rect()
            .center();
        tick(vec![
            Event::PointerMoved(save_link),
            button(save_link, true),
        ]);
        tick(vec![button(save_link, false)]);
        frame = tick(vec![]);

        let math = text_shape(&frame, "Формулы в тексте")
            .visual_bounding_rect()
            .center();
        tick(vec![Event::PointerMoved(math), button(math, true)]);
        tick(vec![button(math, false)]);
        frame = tick(vec![]);
        let apply = text_shape(&frame, "Применить")
            .visual_bounding_rect()
            .center();
        tick(vec![Event::PointerMoved(apply), button(apply, true)]);
        tick(vec![button(apply, false)]);
        let sheet = tick(vec![]);
        let mut markers: Vec<_> = sheet
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if matches!(text.galley.text(), "•" | "1." | "2.") => {
                    Some((text.pos.y, text.galley.text()))
                }
                _ => None,
            })
            .collect();
        markers.sort_by(|left, right| left.0.total_cmp(&right.0));
        assert_eq!(
            markers
                .into_iter()
                .map(|(_, marker)| marker)
                .collect::<Vec<_>>(),
            ["•", "•", "1.", "2.", "1."],
            "{:?}",
            sheet
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some((text.pos, text.galley.text())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
        let link = text_shape(&sheet, "Бетон").visual_bounding_rect().center();
        let ctrl_click = |pressed| Event::PointerButton {
            pos: link,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::CTRL,
        };
        tick(vec![Event::PointerMoved(link), ctrl_click(true)]);
        let click = tick(vec![ctrl_click(false)]);
        assert!(click.platform_output.commands.iter().any(|command| {
            matches!(command, egui::OutputCommand::OpenUrl(open) if open.url == address)
        }));
        assert!(app.insertion.is_none());
        let xml = app.document.export().unwrap();
        let path =
            std::env::temp_dir().join(format!("list-rs-text-dialog-{}.xmcd", std::process::id()));
        editing::write_copy(&path, &xml).unwrap();
        let reopened = Worksheet::from_path(path.clone());
        std::fs::remove_file(&path).unwrap();
        let reopened = reopened.unwrap();
        assert_eq!(reopened.sheet.regions[index].text.as_deref(), Some(body));
        let html = reopened.build_html_report();
        assert_eq!(html.matches("<ul ").count(), 1);
        assert_eq!(html.matches("<ol ").count(), 2);
        assert!(html.contains("<sup "));
        assert!(html.contains(">Бетон</sub>"));
        let href = r#"href="https://example.com/guide?a=1&amp;b=2""#;
        assert!(html.contains(href));
        assert!(html.contains("Примечание: 2^3 = 8"));
        let source = &reopened.sheet.regions[index];
        let items = editing::copy_regions(&reopened.xml, &[source.source_id.clone()]).unwrap();
        let payload = editing::encode_region_clipboard(&items).unwrap();
        let mut target = Workbench::new(&ctx, None).unwrap();
        target
            .paste_system_text(&payload, Pos2::new(12., 20.), SheetPaste::Auto)
            .unwrap();
        let copied = target.document.build_html_report();
        assert!(copied.contains("<sup "));
        assert!(copied.contains(">Бетон</sub>"));
        assert!(copied.contains(href));
        assert!(copied.contains("Примечание: 2^3 = 8"));
        assert_eq!(copied.matches("<ol ").count(), 2);
    }

    #[test]
    fn program_piecewise_accumulation_and_ode_cauchy_survive_xmcd_roundtrip() {
        let mut doc = Worksheet::blank().unwrap();
        // Piecewise function with accumulation in a program block:
        // f(n) := prog(s <- 0; for(k, 1..n, if(k > 2, s <- s + k, s <- s + 1)); return(s))
        doc.insert(
            Pos2::new(12., 10.),
            editing::NewRegion::Formula(
                "f(n) := prog(s <- 0; for(k, 1..n, if(k > 2, s <- s + k, s <- s + 1)); return(s))",
            ),
        )
        .unwrap();
        let n_idx = doc
            .insert(Pos2::new(12., 50.), editing::NewRegion::Formula("N := 5"))
            .unwrap();
        let res_idx = doc
            .insert(Pos2::new(12., 90.), editing::NewRegion::Formula("f(N) ="))
            .unwrap();
        // 1 + 1 + 3 + 4 + 5 = 14
        assert_eq!(doc.sheet.display(res_idx).unwrap(), "14");

        // Update N -> 6: 14 + 6 = 20
        doc.update_input(n_idx, Some(6.)).unwrap();
        assert_eq!(doc.sheet.display(res_idx).unwrap(), "20");

        // Cauchy ODE: y'(x) = -2*x*y, y(0) = 1 -> analytical y(1) = exp(-1)
        doc.insert(
            Pos2::new(12., 140.),
            editing::NewRegion::Formula("g(x, y) := -2 * x * y"),
        )
        .unwrap();
        let ode_idx = doc
            .insert(
                Pos2::new(12., 180.),
                editing::NewRegion::Formula("odesolve(g, 0, 1, 1) ="),
            )
            .unwrap();
        let val: f64 = doc.sheet.display(ode_idx).unwrap().parse().unwrap();
        assert!((val - (-1.0_f64).exp()).abs() < 1e-7);

        // Export and reopen: both program and ODE survive XMCD round-trip
        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(reopened.sheet.display(res_idx).unwrap(), "20");
        let val2: f64 = reopened.sheet.display(ode_idx).unwrap().parse().unwrap();
        assert!((val2 - (-1.0_f64).exp()).abs() < 1e-7);
    }

    #[test]
    fn symbolic_eval_updates_on_input_change_preserves_domain_and_roundtrips() {
        let mut doc = Worksheet::blank().unwrap();
        let a_idx = doc
            .insert(Pos2::new(12., 10.), editing::NewRegion::Formula("a := 2"))
            .unwrap();
        let sym_idx = doc
            .insert(
                Pos2::new(12., 50.),
                editing::NewRegion::Formula("a * x + 3 * x ->"),
            )
            .unwrap();
        assert_eq!(doc.sheet.display(sym_idx).unwrap(), "5·x");

        // Update upstream input a := 5 -> symbolic result updates to 8·x
        doc.update_input(a_idx, Some(5.)).unwrap();
        assert_eq!(doc.sheet.display(sym_idx).unwrap(), "8·x");

        // Domain preservation: (x / x) -> 1 [x ≠ 0]
        let dom_idx = doc
            .insert(Pos2::new(12., 90.), editing::NewRegion::Formula("x / x ->"))
            .unwrap();
        let dom_res = doc.sheet.display(dom_idx).unwrap();
        assert!(dom_res.starts_with("1"));
        assert!(dom_res.contains("x ≠ 0"));

        // Symbolic derivative: sdiff(x^3 + a*x, x) -> 3·x^2 + 5
        let diff_idx = doc
            .insert(
                Pos2::new(12., 130.),
                editing::NewRegion::Formula("sdiff(x^3 + a*x, x) ->"),
            )
            .unwrap();
        assert_eq!(doc.sheet.display(diff_idx).unwrap(), "3·x^2 + 5");

        // Export and reopen preserves all symbolic results
        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(reopened.sheet.display(sym_idx).unwrap(), "8·x");
        assert_eq!(reopened.sheet.display(diff_idx).unwrap(), "3·x^2 + 5");
    }

    #[test]
    fn given_find_block_and_optimization_survive_xmcd_roundtrip() {
        let mut doc = Worksheet::blank().unwrap();
        doc.insert(Pos2::new(12., 10.), editing::NewRegion::Formula("x := 3"))
            .unwrap();
        doc.insert(Pos2::new(12., 40.), editing::NewRegion::Formula("y := 2"))
            .unwrap();
        doc.insert(Pos2::new(12., 70.), editing::NewRegion::Formula("Given"))
            .unwrap();
        doc.insert(
            Pos2::new(12., 100.),
            editing::NewRegion::Formula("x^2 + y^2 == 25"),
        )
        .unwrap();
        doc.insert(
            Pos2::new(12., 130.),
            editing::NewRegion::Formula("x - y == 1"),
        )
        .unwrap();
        doc.insert(
            Pos2::new(12., 160.),
            editing::NewRegion::Formula("sol := Find(x, y)"),
        )
        .unwrap();
        let sx = doc
            .insert(
                Pos2::new(12., 195.),
                editing::NewRegion::Formula("sol[0] ="),
            )
            .unwrap();
        let sy = doc
            .insert(
                Pos2::new(12., 225.),
                editing::NewRegion::Formula("sol[1] ="),
            )
            .unwrap();
        assert_eq!(doc.errors, 0);
        assert!((doc.sheet.display(sx).unwrap().parse::<f64>().unwrap() - 4.0).abs() < 1e-6);
        assert!((doc.sheet.display(sy).unwrap().parse::<f64>().unwrap() - 3.0).abs() < 1e-6);

        // Box-constrained maximize: -(x - 5)^2 on [0, 3] -> x = 3
        doc.insert(
            Pos2::new(12., 260.),
            editing::NewRegion::Formula("h(t) := -(t - 5)^2"),
        )
        .unwrap();
        let opt = doc
            .insert(
                Pos2::new(12., 295.),
                editing::NewRegion::Formula("maximize(h, 1, 0, 3) ="),
            )
            .unwrap();
        assert!((doc.sheet.display(opt).unwrap().parse::<f64>().unwrap() - 3.0).abs() < 1e-5);

        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(reopened.errors, 0);
        assert!((reopened.sheet.display(sx).unwrap().parse::<f64>().unwrap() - 4.0).abs() < 1e-6);
        assert!((reopened.sheet.display(opt).unwrap().parse::<f64>().unwrap() - 3.0).abs() < 1e-5);
    }

    #[test]
    fn surface_3d_rebuilds_from_input_and_preserves_view_angle_on_reopen() {
        let mut doc = Worksheet::blank().unwrap();
        let a_idx = doc
            .insert(Pos2::new(12., 10.), editing::NewRegion::Formula("A := 2"))
            .unwrap();
        let mut spec = editing::Plot3dSpec::default_surface();
        spec.source = editing::Plot3dSource::Function {
            expression: "A * (x^2 + y^2)".into(),
            x_from: -1.0,
            x_to: 1.0,
            y_from: -1.0,
            y_to: 1.0,
        };
        spec.grid = 7;
        let plot_idx = doc
            .insert(Pos2::new(12., 50.), editing::NewRegion::Plot3d(&spec))
            .unwrap();
        let zmax0 = doc.plots3d[&plot_idx].grid.as_ref().unwrap().z_max;
        assert!((zmax0 - 4.0).abs() < 1e-9);

        // Update input A -> 5 and check surface rebuilds (z_max = 5 * (1 + 1) = 10)
        doc.update_input(a_idx, Some(5.)).unwrap();
        let zmax1 = doc.plots3d[&plot_idx].grid.as_ref().unwrap().z_max;
        assert!((zmax1 - 10.0).abs() < 1e-9);

        // Rotate surface and save angle into XMCD
        doc.save_plot3d_angle(plot_idx, 64.0, 22.0).unwrap();

        // Also add contour plot from a 2x2 matrix
        doc.insert(
            Pos2::new(12., 420.),
            editing::NewRegion::Formula("M := [1, 2; 3, 4]"),
        )
        .unwrap();
        let contour_spec = editing::Plot3dSpec {
            mode: editing::Plot3dMode::Contour,
            source: editing::Plot3dSource::Matrix { name: "M".into() },
            yaw_deg: 38.0,
            pitch_deg: 30.0,
            grid: 10,
        };
        let c_idx = doc
            .insert(
                Pos2::new(12., 460.),
                editing::NewRegion::Plot3d(&contour_spec),
            )
            .unwrap();
        assert_eq!(doc.plots3d[&c_idx].grid.as_ref().unwrap().z_max, 4.0);

        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(reopened.plots3d.len(), 2);
        assert_eq!(reopened.skipped_visual, 0);
        assert_eq!(reopened.plots3d[&plot_idx].spec.yaw_deg, 64.0);
        assert_eq!(reopened.plots3d[&plot_idx].spec.pitch_deg, 22.0);
        assert!((reopened.plots3d[&plot_idx].grid.as_ref().unwrap().z_max - 10.0).abs() < 1e-9);
    }

    #[test]
    fn inline_formula_edit_and_program_local_indexed_array_survive_roundtrip() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        // Program building a local vector via v[k] <- k^2
        app.document
            .insert(
                Pos2::new(12., 10.),
                editing::NewRegion::Formula(
                    "squares(n) := prog(for(k, 0..n, v[k] <- k^2); return(v))",
                ),
            )
            .unwrap();
        let call_idx = app
            .document
            .insert(
                Pos2::new(12., 60.),
                editing::NewRegion::Formula("squares(3) ="),
            )
            .unwrap();
        assert_eq!(
            app.document.sheet.display(call_idx).unwrap(),
            "4×1 [0; 1; 4; 9]"
        );

        // Edit existing formula in-place on the sheet (without modal dialog)
        app.start_formula_inline(call_idx);
        assert!(app.editor.is_none());
        let mut ins = app.insertion.take().unwrap();
        assert_eq!(ins.replace_formula, Some(call_idx));
        if let DraftRegion::Formula {
            math,
            text,
            text_mode,
        } = &mut ins.draft
        {
            *math = MathEditor::from_source("squares(4) =");
            *text = math.to_source();
            *text_mode = false;
        }
        app.commit_insert(&ins, None).unwrap();
        assert_eq!(
            app.document.sheet.display(call_idx).unwrap(),
            "5×1 [0; 1; 4; 9; 16]"
        );

        // Undo restores squares(3) =
        app.undo();
        assert_eq!(
            app.document.sheet.display(call_idx).unwrap(),
            "4×1 [0; 1; 4; 9]"
        );

        // Redo and verify XMCD roundtrip
        app.redo();
        let reopened =
            Worksheet::load(&app.document.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(
            reopened.sheet.display(call_idx).unwrap(),
            "5×1 [0; 1; 4; 9; 16]"
        );
    }

    #[test]
    fn engineering_library_collapsible_areas_and_images_survive_roundtrip() {
        let mut doc = Worksheet::blank().unwrap();
        // Engineering functions: eigenvals, fft/ifft, cspline/interp, regress, pnorm, temperature C/°C/°F
        doc.insert(
            Pos2::new(12., 10.),
            editing::NewRegion::Formula("A := [2, 1; 1, 2]"),
        )
        .unwrap();
        let eig = doc
            .insert(
                Pos2::new(12., 45.),
                editing::NewRegion::Formula("eigenvals(A) ="),
            )
            .unwrap();
        assert!(doc.sheet.display(eig).unwrap().contains("3"));

        doc.insert(
            Pos2::new(12., 80.),
            editing::NewRegion::Formula("T := C(100)"),
        )
        .unwrap();
        let tc = doc
            .insert(Pos2::new(12., 115.), editing::NewRegion::Formula("T ="))
            .unwrap();
        doc.set_display_unit(tc, Some("°C")).unwrap();
        assert_eq!(doc.sheet.display(tc).unwrap(), "100 °C");
        doc.set_display_unit(tc, Some("°F")).unwrap();
        assert_eq!(doc.sheet.display(tc).unwrap(), "212 °F");

        // Collapsible area covering top 0..95 (hides A and T visually when collapsed, keeps calculation live)
        let area_id = doc.insert_area("Исходные данные", 0., 95.).unwrap();
        doc.toggle_area(&area_id).unwrap();
        assert!(doc.areas[0].collapsed);
        assert_eq!(doc.sheet.display(tc).unwrap(), "212 °F");

        // Embedded image survives XMCD roundtrip & appears in HTML report
        let img = editing::ImageSpec {
            name: "diagram.png".into(),
            mime: "image/png".into(),
            width: 120,
            height: 80,
            data_base64: editing::encode_base64(&[137, 80, 78, 71, 13, 10, 26, 10]),
        };
        let img_idx = doc
            .insert(Pos2::new(12., 160.), editing::NewRegion::Image(&img))
            .unwrap();
        assert_eq!(doc.images.get(&img_idx), Some(&img));
        assert_eq!(doc.skipped_visual, 0);

        let reopened = Worksheet::load(&doc.export().unwrap(), "Копия".into(), None).unwrap();
        assert_eq!(reopened.areas.len(), 1);
        assert!(reopened.areas[0].collapsed);
        assert_eq!(reopened.images.len(), 1);
        assert_eq!(reopened.skipped_visual, 0);
        assert_eq!(reopened.sheet.display(tc).unwrap(), "212 °F");
        let html = reopened.build_html_report();
        assert!(html.contains("data:image/png;base64,"));
    }

    #[test]
    fn auto_reload_picks_up_external_xmcd_updates_and_respects_unsaved_edits() {
        let path = std::env::temp_dir().join(format!(
            "list-rs-autoreload-test-{}.xmcd",
            std::process::id()
        ));
        let blank = include_str!("../examples/blank.xmcd");
        let (xml1, _) =
            editing::insert_region(blank, 12., 10., editing::NewRegion::Formula("a := 2")).unwrap();
        let (xml1, _) =
            editing::insert_region(&xml1, 12., 45., editing::NewRegion::Formula("a^2 =")).unwrap();
        std::fs::write(&path, &xml1).unwrap();

        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, Some(path.clone())).unwrap();
        assert_eq!(app.document.sheet.display(1).unwrap(), "4");

        // Simulate external MCP edit: rewrite file with a := 5 (different length triggers stamp change)
        let (xml2, _) =
            editing::insert_region(blank, 12., 10., editing::NewRegion::Formula("a := 50"))
                .unwrap();
        let (xml2, _) =
            editing::insert_region(&xml2, 12., 45., editing::NewRegion::Formula("a^2 =")).unwrap();
        std::fs::write(&path, &xml2).unwrap();

        assert!(app.reload_from_disk_if_changed());
        assert_eq!(app.document.sheet.display(1).unwrap(), "2500");

        // Local unsaved edit must NOT be overwritten by auto-reload
        app.document.update_input(0, Some(3.)).unwrap();
        assert!(app.document.unsaved);
        let (xml3, _) =
            editing::insert_region(blank, 12., 10., editing::NewRegion::Formula("a := 999"))
                .unwrap();
        std::fs::write(&path, &xml3).unwrap();
        assert!(!app.reload_from_disk_if_changed());
        assert_eq!(app.document.sheet.display(1).unwrap(), "9");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn chart_axis_markers_recalculate_and_survive_xmcd_round_trip() {
        let mut doc = Worksheet::blank().unwrap();
        let input = doc
            .insert(Pos2::new(16., 20.), editing::NewRegion::Formula("k := 2"))
            .unwrap();
        let chart = editing::ChartSpec::Function {
            expression: "x;100*x".into(),
            from: 1.,
            to: 4.,
        };
        let mut options = editing::ChartOptions {
            axis_markers: [[Some(2.), None], [Some(3.), None], [Some(1.), None]],
            y2_enabled: true,
            y2: Some(editing::SecondaryAxis {
                logarithmic: true,
                show_markers: true,
                marker_expressions: ["100*k".into(), "later".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        options.appearance.traces[1].secondary_y = true;
        let index = doc
            .insert(
                Pos2::new(16., 80.),
                editing::NewRegion::ChartConfigured(&chart, &options),
            )
            .unwrap();
        doc.insert(
            Pos2::new(16., 450.),
            editing::NewRegion::Formula("later := 220"),
        )
        .unwrap();
        assert_eq!(
            doc.plots[&index]
                .render_options
                .y2
                .as_ref()
                .unwrap()
                .marker_values,
            [Some(200.), None]
        );
        doc.update_input(input, Some(3.)).unwrap();
        assert_eq!(
            doc.plots[&index]
                .render_options
                .y2
                .as_ref()
                .unwrap()
                .marker_values,
            [Some(300.), None]
        );
        let xml = doc.export().unwrap();
        let reopened = Worksheet::load(&xml, "Chart".into(), None).unwrap();
        assert_eq!(reopened.plots[&index].options, options);
        let html = reopened.build_html_report();
        for class in ["chart-x-marker", "chart-y-marker", "chart-y2-marker"] {
            assert!(html.contains(class));
        }
        let polar = editing::ChartSpec::Polar {
            expression: "2".into(),
            from: 0.,
            to: std::f64::consts::TAU,
        };
        doc.insert(
            Pos2::new(16., 520.),
            editing::NewRegion::ChartConfigured(&polar, &options),
        )
        .unwrap();
        assert!(doc.build_html_report().contains("chart-radius-marker"));
    }

    #[test]
    fn tool_search_typing_and_enter_reveal_group_without_mutating_sheet() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.caret = Some(Pos2::new(20., 20.));
        app.tool_search.request_focus(&ctx);

        let tick = |app: &mut Workbench, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    app.tool_search.begin_frame(ctx);
                    app.tool_ribbon_panel(ctx);
                    app.route_sheet_typing(ctx);
                    app.workspace(ctx);
                },
            );
        };

        // Frame 1: focus lands in search input
        tick(&mut app, Vec::new());
        // Frame 2: type "  МАТР  " into search input -> must NOT create a formula on sheet
        tick(&mut app, vec![egui::Event::Text("  МАТР  ".into())]);
        assert!(app.insertion.is_none());
        assert!(app.document.sheet.regions.is_empty());
        assert!(app.tool_search.open);

        // Frame 3: press Enter -> opens "Вектор и матрица" and highlights it without inserting
        tick(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(app.palette_tab, math_view::PaletteTab::Matrix);
        assert!(app.ribbon_expanded);
        assert_eq!(
            app.tool_search.highlight,
            Some(tool_ribbon::SearchHighlight::Group(
                math_view::PaletteTab::Matrix
            ))
        );
        assert!(app.insertion.is_none());
        assert!(app.document.sheet.regions.is_empty());

        // Escape while search popup is open closes it without mutating the sheet
        app.tool_search.request_focus(&ctx);
        tick(&mut app, Vec::new());
        tick(
            &mut app,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!app.tool_search.open);
        assert!(app.document.sheet.regions.is_empty());
    }

    #[test]
    fn formula_context_menu_edits_the_draft_in_both_editors() {
        for inline in [true, false] {
            let ctx = egui::Context::default();
            let mut app = Workbench::new(&ctx, None).unwrap();
            let index = app
                .document
                .insert(Pos2::new(25., 35.), editing::NewRegion::Formula("2 + 3 ="))
                .unwrap();
            let source = app.document.xml.clone();
            let menu_id = if inline {
                app.start_formula_inline(index);
                egui::Id::new(("inline_formula_context", app.generation))
            } else {
                app.start_formula(index);
                egui::Id::new(("dialog_formula_context", app.generation))
            };
            let frame = |app: &mut Workbench, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.update(ctx, &[], false, |_| {}),
                )
            };
            let math = |app: &mut Workbench| {
                let math = if inline {
                    let DraftRegion::Formula { math, .. } =
                        &mut app.insertion.as_mut().unwrap().draft
                    else {
                        unreachable!()
                    };
                    math
                } else {
                    &mut app.editor.as_mut().unwrap().math
                };
                math.selected_items().map(|slot| slot.to_source())
            };
            let key = |key, modifiers, pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            };
            let open = |app: &mut Workbench| {
                frame(app, vec![key(Key::F10, egui::Modifiers::SHIFT, true)]);
                assert!(egui::Popup::is_id_open(&ctx, menu_id));
                frame(app, vec![key(Key::F10, egui::Modifiers::SHIFT, false)])
            };
            let click = |app: &mut Workbench, output: &egui::FullOutput, caption| {
                let pos = output
                    .shapes
                    .iter()
                    .find_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) if text.galley.text() == caption => {
                            Some(text.visual_bounding_rect().center())
                        }
                        _ => None,
                    })
                    .unwrap();
                let button = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                frame(app, vec![egui::Event::PointerMoved(pos), button(true)]);
                frame(app, vec![button(false)])
            };

            frame(&mut app, Vec::new());
            frame(&mut app, vec![key(Key::A, egui::Modifiers::CTRL, true)]);
            let selected = math(&mut app).unwrap();
            frame(&mut app, vec![key(Key::A, egui::Modifiers::CTRL, false)]);
            let output = if inline {
                let field = ctx
                    .read_response(egui::Id::new(("inline_math", app.generation)))
                    .unwrap();
                let pos = field.rect.center();
                for pressed in [true, false] {
                    frame(
                        &mut app,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Secondary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    );
                }
                assert!(egui::Popup::is_id_open(&ctx, menu_id));
                assert_eq!(math(&mut app).as_deref(), Some(selected.as_str()));
                frame(&mut app, Vec::new())
            } else {
                open(&mut app)
            };
            let cut = click(&mut app, &output, "Вырезать");
            assert!(cut
                .platform_output
                .commands
                .contains(&egui::OutputCommand::CopyText(selected.clone())));
            assert!(math(&mut app).is_none());
            assert_eq!(app.document.xml, source);

            let output = open(&mut app);
            let paste = click(&mut app, &output, "Вставить");
            assert!(paste.viewport_output.values().any(|output| {
                output
                    .commands
                    .iter()
                    .any(|command| matches!(command, egui::ViewportCommand::RequestPaste))
            }));
            frame(&mut app, vec![egui::Event::Paste(selected.clone())]);
            let output = open(&mut app);
            click(&mut app, &output, "Отменить");
            let output = open(&mut app);
            click(&mut app, &output, "Повторить");
            open(&mut app);
            frame(
                &mut app,
                vec![key(Key::Escape, egui::Modifiers::NONE, true)],
            );
            assert!(!egui::Popup::is_id_open(&ctx, menu_id));
            assert_eq!(app.document.xml, source);
            let text = if inline {
                let DraftRegion::Formula { text, .. } = &app.insertion.as_ref().unwrap().draft
                else {
                    unreachable!()
                };
                text
            } else {
                &app.editor.as_ref().unwrap().draft
            };
            assert_eq!(text, &selected);
        }
    }

    #[test]
    fn f2_keeps_the_current_formula_draft_and_respects_search_focus() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let index = app
            .document
            .insert(Pos2::new(12., 12.), editing::NewRegion::Formula("x := 2"))
            .unwrap();
        app.select(index);
        let f2 = |pressed| egui::Event::Key {
            key: Key::F2,
            physical_key: Some(Key::F2),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let tick = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            )
        };
        let _ = tick(&mut app, vec![f2(true)]);
        let Some(Insertion {
            draft: DraftRegion::Formula { math, .. },
            ..
        }) = &mut app.insertion
        else {
            panic!("F2 must open the selected formula");
        };
        *math = MathEditor::from_source("x := 7");
        let expected = math.to_source();
        let _ = tick(&mut app, vec![f2(false)]);
        let _ = tick(&mut app, vec![f2(true)]);
        assert!(matches!(
            app.insertion.as_ref().map(|insert| &insert.draft),
            Some(DraftRegion::Formula { math, .. }) if math.to_source() == expected
        ));
        assert_eq!(app.document.sheet.input_value(index), Some(2.));

        app.insertion = None;
        app.tool_search.request_focus(&ctx);
        let _ = tick(&mut app, vec![f2(false)]);
        let _ = tick(&mut app, vec![f2(true)]);
        assert!(app.insertion.is_none());
    }

    #[test]
    fn formula_catalog_inserts_into_current_slot_and_preserves_draft_in_help() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.apply_palette_action(math_view::PaletteAction::Fraction);
        let Some(DraftRegion::Formula { math, text, .. }) =
            app.insertion.as_mut().map(|insert| &mut insert.draft)
        else {
            panic!("expected a fraction draft");
        };
        math.insert_raw("2*");
        *text = math.to_source();
        let numerator_path = math.cursor.path.clone();
        let tick = |app: &mut Workbench, modifiers, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            )
        };
        let key = |key, modifiers, pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        };
        let none = egui::Modifiers::NONE;
        let ctrl = egui::Modifiers::CTRL;
        let _ = tick(&mut app, none, vec![]);
        let _ = tick(&mut app, ctrl, vec![key(Key::U, ctrl, true)]);
        assert!(app.formula_catalog.is_some());
        let _ = tick(
            &mut app,
            none,
            vec![
                key(Key::U, ctrl, false),
                egui::Event::Text("megapascal".into()),
            ],
        );
        let _ = tick(&mut app, none, vec![key(Key::Enter, none, true)]);
        assert!(app.formula_catalog.is_none());
        let Some(DraftRegion::Formula { math, .. }) =
            app.insertion.as_ref().map(|insert| &insert.draft)
        else {
            panic!("catalog must preserve the draft");
        };
        assert_eq!(math.cursor.path, numerator_path);
        assert_eq!(math.slot_at(&numerator_path).unwrap().to_source(), "2*MPa");
        let draft = math.to_source();
        let _ = tick(&mut app, none, vec![key(Key::Enter, none, false)]);
        let _ = tick(&mut app, none, vec![key(Key::F1, none, true)]);
        let frame = tick(&mut app, none, vec![key(Key::F1, none, false)]);
        assert!(frame.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.text() == "Пример записи: 2 * MPa ="
        )));
        let _ = tick(&mut app, none, vec![key(Key::Escape, none, true)]);
        assert!(app.formula_catalog.is_none());
        assert!(matches!(app.insertion.as_ref().map(|insert| &insert.draft),
            Some(DraftRegion::Formula { math, .. }) if math.to_source() == draft));
        assert!(app.document.sheet.regions.is_empty());

        app.insertion = None;
        let _ = tick(
            &mut app,
            ctrl,
            vec![key(Key::Escape, none, false), key(Key::E, ctrl, true)],
        );
        let _ = tick(
            &mut app,
            none,
            vec![
                key(Key::E, ctrl, false),
                egui::Event::Text("логарифм log".into()),
            ],
        );
        let _ = tick(&mut app, none, vec![key(Key::ArrowDown, none, true)]);
        let _ = tick(&mut app, none, vec![key(Key::Enter, none, true)]);
        assert!(matches!(app.insertion.as_ref().map(|insert| &insert.draft),
            Some(DraftRegion::Formula { math, .. }) if math.to_source() == "log()" && math.cursor.offset == 4));
        app.tool_search.highlight = Some(tool_ribbon::SearchHighlight::Item {
            group: math_view::PaletteTab::Symbolic,
            item_id: "sym.sin",
        });
        let shift = egui::Modifiers::SHIFT;
        let frame = tick(
            &mut app,
            shift,
            vec![key(Key::Enter, none, false), key(Key::F1, shift, true)],
        );
        assert!(frame.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.text() == "sin(π / 2) = 1"
        )));
    }

    #[test]
    fn calculation_journal_tracks_pending_and_full_runs_in_evaluation_order() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (row, formula) in ["z := 2", "a := 1/z", "a =", "other := 9"]
            .into_iter()
            .enumerate()
        {
            app.document
                .insert(
                    Pos2::new(25., 35. + 55. * row as f32),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
        }
        app.set_automatic_recalculation(false);
        app.document.update_input(0, Some(0.)).unwrap();
        let revision = app.document.recovery_revision;
        app.trace_calculations = true;
        app.recalculate(Recalculation::Pending);
        let steps = |app: &Workbench| {
            app.current_calculation_trace()
                .unwrap()
                .steps
                .iter()
                .map(|step| (step.index, step.failed))
                .collect::<Vec<_>>()
        };
        assert_eq!(steps(&app), vec![(0, false), (1, true), (2, true)]);
        assert_eq!(app.document.sheet.display(3).unwrap(), "9");
        assert!(!app.document.calculation_pending());
        app.recalculate(Recalculation::Full);
        assert_eq!(
            steps(&app),
            vec![(0, false), (1, true), (2, true), (3, false)]
        );
        assert_eq!(app.document.recovery_revision, revision);
        app.document.update_input(0, Some(2.)).unwrap();
        assert!(app.current_calculation_trace().is_none());
    }

    #[test]
    fn search_reload_reference_refresh_and_warning_shortcuts_are_distinct() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "list-shortcuts-{}-{}",
            std::process::id(),
            app.generation
        ));
        std::fs::create_dir(&dir).unwrap();
        let leaf = dir.join("leaf.xmcd");
        let main = dir.join("main.xmcd");
        let input_xml = |formula| {
            editing::insert_region(
                list_rs::BLANK,
                25.,
                35.,
                editing::NewRegion::Formula(formula),
            )
            .unwrap()
            .0
        };
        editing::write_copy(&leaf, &input_xml("x := 2")).unwrap();
        let (xml, _) = editing::insert_region(
            list_rs::BLANK,
            25.,
            35.,
            editing::NewRegion::Reference("leaf.xmcd"),
        )
        .unwrap();
        let (xml, result_id) =
            editing::insert_region(&xml, 25., 95., editing::NewRegion::Formula("x =")).unwrap();
        editing::write_copy(&main, &xml).unwrap();
        app.replace(Worksheet::from_path(main.clone()).unwrap());
        let result = app.document.by_id(&result_id).unwrap();
        assert_eq!(app.document.sheet.display(result).unwrap(), "2");
        let key = |app: &mut Workbench, key, modifiers| {
            for pressed in [true, false] {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                        modifiers,
                        events: vec![egui::Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed,
                            repeat: false,
                            modifiers,
                        }],
                        ..Default::default()
                    },
                    |ctx| app.update(ctx, &[], false, |_| {}),
                );
            }
        };
        key(&mut app, Key::K, egui::Modifiers::CTRL);
        assert!(app.tool_search.is_blocking_sheet(&ctx));
        key(&mut app, Key::Escape, egui::Modifiers::NONE);
        key(
            &mut app,
            Key::R,
            egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
        );
        assert!(!app.warn_redefinitions);
        assert!(app.load.is_none());
        assert!(!app.reload_pending);
        std::fs::write(&leaf, input_xml("x := 4")).unwrap();
        key(&mut app, Key::F5, egui::Modifiers::NONE);
        assert_eq!(app.document.sheet.display(result).unwrap(), "4");
        assert!(app.status.starts_with("Подключения обновлены"));
        app.document.unsaved = true;
        key(&mut app, Key::R, egui::Modifiers::CTRL);
        assert!(app.reload_pending);
        assert_eq!(std::fs::read_to_string(&main).unwrap(), xml);
        std::fs::remove_file(main).unwrap();
        std::fs::remove_file(leaf).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn definition_warnings_link_regions_without_changing_binding_order() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (row, formula) in ["x := 2", "x =", "x := 5", "x ="].into_iter().enumerate() {
            app.document
                .insert(
                    Pos2::new(25., 35. + 55. * row as f32),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
        }
        assert_eq!(app.document.sheet.redefinitions(), &[(2, 0)]);
        assert_eq!(app.document.sheet.display(1).unwrap(), "2");
        assert_eq!(app.document.sheet.display(3).unwrap(), "5");
        let revision = app.document.recovery_revision;
        app.select(3);
        app.open_sheet_search(SheetSearchMode::Redefinitions);
        let tick = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.region_search_dialog(ctx),
            )
        };
        let _ = tick(&mut app, vec![]);
        let frame = tick(&mut app, vec![]);
        let prior = frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Предыдущее" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("previous definition button");
        for pressed in [true, false] {
            let _ = tick(
                &mut app,
                vec![
                    egui::Event::PointerMoved(prior),
                    egui::Event::PointerButton {
                        pos: prior,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.jump, Some(0));
        assert!(app.region_search.is_none());
        assert_eq!(app.document.recovery_revision, revision);
        assert!(app.undo_stack.is_empty());
    }

    #[test]
    fn disabled_plots_survive_recalculation_report_and_xmcd_reopening() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let chart = editing::ChartSpec::Function {
            expression: "x^2".into(),
            from: -2.,
            to: 2.,
        };
        let plot = editing::Plot3dSpec::default_surface();
        let first = app
            .document
            .insert(Pos2::new(25., 25.), editing::NewRegion::Chart(&chart))
            .unwrap();
        let second = app
            .document
            .insert(Pos2::new(25., 355.), editing::NewRegion::Plot3d(&plot))
            .unwrap();
        assert!(app.document.plots[&first].curves.is_ok());
        assert!(app.document.plots3d[&second].grid.is_ok());
        for index in [first, second] {
            app.select(index);
            let menu = SheetMenu {
                anchor: Pos2::ZERO,
                at: Pos2::ZERO,
                target: SheetMenuTarget::Region(
                    app.document.sheet.regions[index].source_id.clone(),
                ),
            };
            let tick = |app: &mut Workbench, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .show(ctx, |ui| app.sheet_menu_items(ui, &menu));
                    },
                )
            };
            let frame = tick(&mut app, vec![]);
            let toggle = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == "Отключить вычисление графика" =>
                    {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("plot toggle in context menu");
            for pressed in [true, false] {
                let _ = tick(
                    &mut app,
                    vec![
                        egui::Event::PointerMoved(toggle),
                        egui::Event::PointerButton {
                            pos: toggle,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            assert!(
                app.document.sheet.regions[index]
                    .visual
                    .plot_calculation_disabled
            );
            assert_eq!(app.selected_calculation(), None);
        }
        app.recalculate(Recalculation::Full);
        assert_eq!(
            app.document.plots[&first].curves.as_ref().unwrap_err(),
            list_rs::sheet::DISABLED_PLOT
        );
        assert_eq!(
            app.document.plots3d[&second].grid.as_ref().unwrap_err(),
            list_rs::sheet::DISABLED_PLOT
        );
        assert_eq!(
            app.document
                .build_html_report()
                .matches(list_rs::sheet::DISABLED_PLOT)
                .count(),
            2
        );

        app.undo();
        assert!(app.document.plots3d[&second].grid.is_ok());
        app.redo();
        let xml = app.document.export().unwrap();
        let path = std::env::temp_dir().join(format!(
            "list-disabled-plots-{}-{}.xmcd",
            std::process::id(),
            app.generation
        ));
        editing::write_copy(&path, &xml).unwrap();
        let reopened = Worksheet::from_path(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(
            reopened.sheet.regions[first]
                .visual
                .plot_calculation_disabled
        );
        assert!(
            reopened.sheet.regions[second]
                .visual
                .plot_calculation_disabled
        );
        assert!(!reopened.calculation_pending());
        let enabled = editing::set_plot_calculation_disabled(
            &reopened.xml,
            &reopened.sheet.regions[first].source_id,
            false,
        )
        .unwrap();
        let enabled = reopened.rebuild(&enabled, None).unwrap();
        assert!(enabled.plots[&first].curves.is_ok());
        assert!(enabled.plots3d[&second].grid.is_err());
    }

    #[test]
    fn manual_mode_keeps_independent_branches_pending_and_saves_current_inputs() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (row, formula) in ["x := 2", "y := 10", "x^2 =", "y + 1 ="]
            .into_iter()
            .enumerate()
        {
            app.document
                .insert(
                    Pos2::new(25., 35. + 55. * row as f32),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
        }
        app.set_automatic_recalculation(false);
        assert!(!app.document.calculation_pending());
        assert_eq!(app.document.update_input(0, Some(3.)).unwrap(), 0);
        assert_eq!(app.document.update_input(1, Some(20.)).unwrap(), 0);
        assert_eq!(app.document.sheet.input_value(0), Some(3.));
        assert!(app.document.sheet.calculation_pending(2));
        assert!(app.document.sheet.calculation_pending(3));
        assert!(!app.calculations_ready_for_export());

        app.select(2);
        let hotkey = |app: &mut Workbench, modifiers, pressed| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    modifiers,
                    events: vec![egui::Event::Key {
                        key: Key::F9,
                        physical_key: Some(Key::F9),
                        pressed,
                        repeat: false,
                        modifiers,
                    }],
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            );
        };
        hotkey(&mut app, egui::Modifiers::NONE, true);
        hotkey(&mut app, egui::Modifiers::NONE, false);
        assert_eq!(app.document.sheet.display(2).unwrap(), "9");
        assert!(!app.document.sheet.calculation_pending(2));
        assert!(app.document.sheet.calculation_pending(3));

        app.document.apply_formula(2, "x^3 =").unwrap();
        assert!(app.document.sheet.calculation_pending(2));
        assert_eq!(app.document.sheet.input_value(1), Some(20.));
        let xml = app.document.export().unwrap();
        let path = std::env::temp_dir().join(format!(
            "list-manual-{}-{}.xmcd",
            std::process::id(),
            app.generation
        ));
        editing::write_copy(&path, &xml).unwrap();
        let reopened = Worksheet::from_path(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(!reopened.automatic_recalculation);
        assert_eq!(reopened.sheet.input_value(0), Some(3.));
        assert_eq!(reopened.sheet.input_value(1), Some(20.));
        assert!(reopened.sheet.calculation_pending(2));
        assert!(reopened.sheet.display(2).is_err());

        hotkey(&mut app, egui::Modifiers::CTRL, true);
        hotkey(&mut app, egui::Modifiers::CTRL, false);
        assert_eq!(app.document.sheet.display(2).unwrap(), "27");
        assert_eq!(app.document.sheet.display(3).unwrap(), "21");
        assert!(!app.document.calculation_pending());
        assert!(app.calculations_ready_for_export());

        app.document.update_input(1, Some(30.)).unwrap();
        app.set_automatic_recalculation(true);
        assert_eq!(app.document.sheet.display(3).unwrap(), "31");
        app.undo();
        assert!(!app.document.automatic_recalculation);
        assert!(app.document.sheet.calculation_pending(3));
        assert_eq!(app.document.sheet.input_value(1), Some(30.));
    }

    #[test]
    fn disabling_a_formula_preserves_input_overrides_and_round_trips() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let input = app
            .document
            .insert(Pos2::new(45., 60.), editing::NewRegion::Formula("x := 2"))
            .unwrap();
        let output = app
            .document
            .insert(Pos2::new(45., 120.), editing::NewRegion::Formula("x^2 ="))
            .unwrap();
        app.document.update_input(input, Some(3.)).unwrap();
        app.select(input);
        assert_eq!(app.document.sheet.display(output).unwrap(), "9");
        let region_id = app.document.sheet.regions[input].source_id.clone();
        let menu = SheetMenu {
            anchor: Pos2::ZERO,
            at: Pos2::ZERO,
            target: SheetMenuTarget::Region(region_id.clone()),
        };
        let tick = |app: &mut Workbench, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| app.sheet_menu_items(ui, &menu));
                },
            )
        };
        for label in [
            "Отключить вычисление формулы",
            "Включить вычисление формулы",
        ] {
            let frame = tick(&mut app, Vec::new());
            let pos = frame
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.galley.rect.center() + text.pos.to_vec2())
                    }
                    _ => None,
                })
                .expect("calculation toggle must be visible");
            for pressed in [true, false] {
                let _ = tick(
                    &mut app,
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
            if app.document.sheet.regions[input].calculation_disabled() {
                assert_eq!(app.document.errors, 1);
                assert_eq!(app.selected_calculation(), None);
                assert_eq!(
                    app.document.sheet.calculation_error_origin(output),
                    Some((input, "вычисление отключено"))
                );
                let dir = std::env::temp_dir();
                let path = dir.join(format!(
                    "list-disabled-{}-{}.xmcd",
                    std::process::id(),
                    app.generation
                ));
                editing::write_copy(&path, &app.document.export().unwrap()).unwrap();
                let mut reopened = Worksheet::from_path(path.clone()).unwrap();
                std::fs::remove_file(path).unwrap();
                let input = reopened.by_id(&region_id).unwrap();
                assert!(reopened.sheet.regions[input].calculation_disabled());
                reopened
                    .set_formula_calculation_disabled(input, false)
                    .unwrap();
                assert_eq!(reopened.sheet.input_value(input), Some(3.));
                assert_eq!(reopened.sheet.display(output).unwrap(), "9");
            }
        }
        assert!(!app.document.sheet.regions[input].calculation_disabled());
        assert_eq!(app.document.sheet.display(output).unwrap(), "9");
        app.undo();
        assert!(app.document.sheet.regions[input].calculation_disabled());
        app.undo();
        assert!(app.document.sheet.edited(input));
        assert_eq!(app.document.sheet.display(output).unwrap(), "9");
        app.redo();
        assert!(app.document.sheet.regions[input].calculation_disabled());
        app.redo();
        assert_eq!(app.document.sheet.display(output).unwrap(), "9");
    }

    #[test]
    fn calculation_shortcuts_and_error_list_follow_worksheet_dependencies() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        for (row, formula) in [
            "z := 2",
            "bad := 1/z",
            "dep := bad + 2",
            "dep =",
            "other := 9",
        ]
        .into_iter()
        .enumerate()
        {
            app.document
                .insert(
                    Pos2::new(25., 35. + 65. * row as f32),
                    editing::NewRegion::Formula(formula),
                )
                .unwrap();
        }
        app.document.update_input(0, Some(0.)).unwrap();
        let revision = app.document.recovery_revision;
        app.select(1);
        let tick = |app: &mut Workbench, modifiers, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            )
        };
        let f9 = |modifiers, pressed| egui::Event::Key {
            key: Key::F9,
            physical_key: Some(Key::F9),
            pressed,
            repeat: false,
            modifiers,
        };
        let none = egui::Modifiers::NONE;
        let ctrl = egui::Modifiers::CTRL;
        let _ = tick(&mut app, none, vec![f9(none, true)]);
        assert!(app.status.ends_with("вычислений 3"), "{}", app.status);
        let _ = tick(&mut app, none, vec![f9(none, false)]);
        let _ = tick(&mut app, ctrl, vec![f9(ctrl, true)]);
        assert!(app.status.ends_with("формул 5"), "{}", app.status);
        assert_eq!(app.document.errors, 3);
        assert_eq!(app.document.recovery_revision, revision);
        assert!(app.undo_stack.is_empty());
        assert_eq!(
            app.document.sheet.calculation_error_origin(3),
            Some((1, "деление на ноль"))
        );

        app.open_sheet_search(SheetSearchMode::CalculationErrors);
        let _ = tick(&mut app, ctrl, vec![f9(ctrl, false)]);
        let frame = tick(&mut app, none, vec![]);
        let dep = frame
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().contains("· dep · Причина в") => {
                    Some(text.galley.rect.center() + text.pos.to_vec2())
                }
                _ => None,
            })
            .expect("dependent error must be shown");
        let pointer = |pressed| egui::Event::PointerButton {
            pos: dep,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: none,
        };
        let _ = tick(
            &mut app,
            none,
            vec![egui::Event::PointerMoved(dep), pointer(true)],
        );
        let _ = tick(&mut app, none, vec![pointer(false)]);
        assert!(app.region_search.is_none());
        assert_eq!(app.selected, Some(1));
        assert!(app.error.as_deref().unwrap().ends_with("деление на ноль"));
        assert_eq!(app.document.recovery_revision, revision);
        assert!(app.undo_stack.is_empty());

        app.document.update_input(0, Some(2.)).unwrap();
        assert_eq!(app.document.sheet.display(3).unwrap(), "2.5");
        assert_eq!(app.document.errors, 0);
    }

    #[test]
    fn standard_toolbar_wraps_when_commands_exceed_the_available_width() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let panel = |app: &mut Workbench, width| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 560.))),
                    ..Default::default()
                },
                |ctx| app.toolbar(ctx),
            );
            egui::containers::panel::PanelState::load(&ctx, egui::Id::new("toolbar"))
                .unwrap()
                .rect
        };
        let wide = panel(&mut app, 1280.);
        let narrow = panel(&mut app, 540.);
        assert!(narrow.height() > wide.height());
        assert!(narrow.right() <= 540., "{narrow:?}");
    }

    #[test]
    fn cut_regions_keeps_a_pasteable_copy_and_can_be_undone() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let index = app
            .document
            .insert(Pos2::new(12., 12.), editing::NewRegion::Formula("x := 2"))
            .unwrap();
        app.select(index);
        app.remove_selected(true, &ctx);
        assert!(app.document.sheet.regions.is_empty());
        assert_eq!(app.clipboard.len(), 1);

        app.paste_clipboard();
        assert_eq!(app.document.sheet.input_value(0), Some(2.));
        app.undo();
        assert!(app.document.sheet.regions.is_empty());
        app.undo();
        assert_eq!(app.document.sheet.input_value(0), Some(2.));
    }

    #[test]
    fn inline_matrix_navigation_does_not_activate_the_menu_bar() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let tick = |app: &mut Workbench, events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 680.))),
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &[], false, |_| {}),
            );
        };
        // The user can release Ctrl before the next frame is drawn.
        let key = |key, modifiers| {
            [true, false]
                .map(|pressed| egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .to_vec()
        };
        let plain = |k| key(k, egui::Modifiers::NONE);
        tick(&mut app, vec![]);
        tick(&mut app, key(Key::K, egui::Modifiers::CTRL));
        tick(&mut app, vec![egui::Event::Text("матр".into())]);
        tick(&mut app, plain(Key::Enter));
        assert_eq!(app.palette_tab, math_view::PaletteTab::Matrix);
        assert!(app.insertion.is_none());
        assert!(app.document.sheet.regions.is_empty());
        app.apply_tool_action(tool_ribbon::ToolAction::Math(
            math_view::PaletteAction::Matrix(2, 2),
        ));
        tick(&mut app, vec![]);
        tick(&mut app, vec![]);
        for digit in 1..=4 {
            tick(&mut app, vec![egui::Event::Text(digit.to_string())]);
            tick(
                &mut app,
                plain(if digit == 4 {
                    Key::ArrowRight
                } else {
                    Key::Tab
                }),
            );
        }
        tick(&mut app, vec![egui::Event::Text("=".into())]);
        tick(&mut app, plain(Key::Enter));
        assert!(!egui::Popup::is_any_open(&ctx), "Enter opened a popup");
        assert!(app.insertion.is_none());
        assert_eq!(app.document.sheet.display(0).unwrap(), "2×2 [1, 2; 3, 4]");
        assert!(!ctx.wants_keyboard_input());
        tick(&mut app, key(Key::Z, egui::Modifiers::CTRL));
        assert!(app.document.sheet.regions.is_empty());
    }

    #[test]
    fn tool_ribbon_renders_cleanly_at_narrow_width_and_inserts_via_actions() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 560.))),
                ..Default::default()
            },
            |ctx| {
                app.tool_search.begin_frame(ctx);
                app.menu_bar(ctx, &[]);
                app.toolbar(ctx);
                app.format_bar(ctx);
                app.tool_ribbon_panel(ctx);
                app.footer(ctx);
                app.sidebar(ctx);
                app.workspace(ctx);
            },
        );
        app.apply_tool_action(tool_ribbon::ToolAction::CustomMatrix);
        assert!(app.insertion.is_some());
        app.insertion = None;
        app.apply_tool_action(tool_ribbon::ToolAction::ChartXY);
        assert!(matches!(
            app.insertion.as_ref().map(|i| &i.draft),
            Some(DraftRegion::Chart(_))
        ));
    }
    #[test]
    fn native_output_table_paints_cells_and_repaints_after_input_change() {
        let ctx = egui::Context::default();
        let mut app = Workbench::new(&ctx, None).unwrap();
        app.replace(
            Worksheet::load(
                include_str!("../fixtures/mathcad15-output-table.xmcd"),
                "Таблица".into(),
                None,
            )
            .unwrap(),
        );
        let frame = |app: &mut Workbench| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1040., 800.))),
                    ..Default::default()
                },
                |ctx| app.workspace(ctx),
            )
        };
        let has_cell = |frame: &egui::FullOutput, expected: &str| {
            frame.shapes.iter().any(|shape| {
                matches!(
                    &shape.shape, egui::Shape::Text(text) if text.galley.text() == expected
                )
            })
        };
        let original = frame(&mut app);
        assert!(has_cell(&original, "2.000"));
        assert!(has_cell(&original, "5.000"));
        app.document.update_input(0, Some(11.)).unwrap();
        let updated = frame(&mut app);
        assert!(has_cell(&updated, "11.000"));
        assert!(has_cell(&updated, "5.000"));
        assert!(!has_cell(&updated, "2.000"));
    }
}
