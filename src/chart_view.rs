use eframe::egui::{
    self, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind,
};
use list_rs::{
    editing::{
        chart_column_width, stem_base_fraction, AxisNumber, AxisPlacement, ChartAppearance,
        ChartLine, ChartMarker, ChartOptions, ChartSpec, ChartTraceStyle, LegendPlacement,
        SecondaryAxis,
    },
    number, Calc,
};
use std::ops::RangeInclusive;

pub type Curves = Vec<(String, Vec<Option<[f64; 2]>>)>;

#[derive(Clone, Copy, Default)]
pub enum TraceMode {
    #[default]
    Hover,
    Data,
    Cursor,
}

#[derive(Clone, Copy)]
pub struct TraceSample {
    pub coordinates: [f64; 2],
    pub y2: Option<f64>,
    pub series: Option<usize>,
}

impl TraceSample {
    pub fn value(self, axis: usize) -> Option<f64> {
        if axis == 2 {
            self.y2
        } else {
            self.coordinates.get(axis).copied()
        }
    }
}

pub const AXIS_NAMES: [&str; 3] = ["X", "Y", "Y2"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub factor: f64,
    /// X, Y and Y2 intervals before the factor is applied, in linear or log10 coordinates.
    /// The third interval is ignored if the graph has no secondary axis.
    pub frame: Option<[[f64; 2]; 3]>,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            factor: 1.,
            frame: None,
        }
    }
}

#[derive(Default)]
pub struct ChartRender {
    pub sample: Option<TraceSample>,
    pub transform: Option<PlotTransform>,
}

#[derive(Clone, Copy, Debug)]
pub struct PlotTransform {
    pub grid: Rect,
    bounds: [[f64; 2]; 3],
    logarithmic: [bool; 3],
    secondary: bool,
}

impl PlotTransform {
    fn project(&self, [x, y]: [f64; 2], secondary: bool) -> Option<Pos2> {
        let y_axis = if secondary { 2 } else { 1 };
        let mx = map_coord(x, self.logarithmic[0])?;
        let my = map_coord(y, self.logarithmic[y_axis])?;
        let [xmin, xmax] = self.bounds[0];
        let [ymin, ymax] = self.bounds[y_axis];
        let grid = self.grid;
        let pixel = Pos2::new(
            grid.left() + ((mx - xmin) / (xmax - xmin)) as f32 * grid.width(),
            grid.bottom() - ((my - ymin) / (ymax - ymin)) as f32 * grid.height(),
        );
        pixel.is_finite().then_some(pixel)
    }

    fn mapped_at(&self, pixel: Pos2) -> [f64; 3] {
        let grid = self.grid;
        let x = f64::from((pixel.x - grid.left()) / grid.width());
        let y = f64::from((grid.bottom() - pixel.y) / grid.height());
        let fractions = [x, y, y];
        std::array::from_fn(|i| {
            let [min, max] = self.bounds[i];
            let amount = fractions[i];
            (1. - amount) * min + amount * max
        })
    }

    fn data_at(&self, pixel: Pos2) -> [f64; 3] {
        let mapped = self.mapped_at(pixel);
        std::array::from_fn(|i| unmap_coord(mapped[i], self.logarithmic[i]))
    }

    fn trace_sample(&self, pixel: Pos2, point: Option<([f64; 2], usize, bool)>) -> TraceSample {
        let [mut x, mut y, mut y2] = self.data_at(pixel);
        let series = point.map(|([px, py], series, secondary)| {
            x = px;
            if secondary {
                y2 = py;
            } else {
                y = py;
            }
            series
        });
        TraceSample {
            coordinates: [x, y],
            y2: self.secondary.then_some(y2),
            series,
        }
    }

    /// Returns sorted intervals in the same coordinates as a viewport frame.
    pub fn selection(&self, start: Pos2, end: Pos2) -> Option<[[f64; 2]; 3]> {
        if !start.is_finite() || !end.is_finite() || !self.grid.contains(start) {
            return None;
        }
        let selected = Rect::from_two_pos(start, self.grid.clamp(end));
        if selected.width() < 4. || selected.height() < 4. {
            return None;
        }
        let low = self.mapped_at(selected.left_bottom());
        let high = self.mapped_at(selected.right_top());
        let bounds = std::array::from_fn(|i| {
            if i == 2 && !self.secondary {
                [0., 1.]
            } else {
                [low[i], high[i]]
            }
        });
        valid_bounds(bounds).then_some(bounds)
    }

    pub fn radial_guide(&self, end: Pos2) -> Option<(Pos2, f32)> {
        let origin = self.project([0., 0.], false)?;
        let radius = origin.distance(self.grid.clamp(end));
        radius.is_finite().then_some((origin, radius))
    }

    pub fn radial_selection(&self, end: Pos2) -> Option<[[f64; 2]; 3]> {
        if !end.is_finite() || self.radial_guide(end)?.1 < 4. {
            return None;
        }
        let [x, y, _] = self.data_at(self.grid.clamp(end));
        let radius = x.hypot(y);
        let bounds = [[-radius, radius], [-radius, radius], [0., 1.]];
        valid_bounds(bounds).then_some(bounds)
    }

    pub fn data_bounds(&self) -> [[f64; 2]; 3] {
        std::array::from_fn(|i| self.bounds[i].map(|v| unmap_coord(v, self.logarithmic[i])))
    }
}

fn valid_bounds(bounds: [[f64; 2]; 3]) -> bool {
    bounds.into_iter().all(|[min, max]| {
        let span = max - min;
        span.is_finite() && span > 0.
    })
}

const COLORS: [Color32; 4] = [
    Color32::from_rgb(0, 111, 105),
    Color32::from_rgb(156, 65, 31),
    Color32::from_rgb(74, 78, 163),
    Color32::from_rgb(128, 57, 116),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftMode {
    Function,
    Vectors,
    Parametric,
    Polar,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartTab {
    Axes,
    Traces,
    Numbers,
    Labels,
    Defaults,
    #[default]
    Data,
}

pub struct Draft {
    mode: DraftMode,
    expression: String,
    from: String,
    to: String,
    x: String,
    y: String,
    x_expr: String,
    y_expr: String,
    log_x: bool,
    log_y: bool,
    equal_scale: bool,
    markers: bool,
    show_legend: bool,
    x_min: String,
    x_max: String,
    y_min: String,
    y_max: String,
    x_label: String,
    y_label: String,
    show_y2: bool,
    y2: SecondaryAxis,
    committed_y2: Option<SecondaryAxis>,
    y2_min: String,
    y2_max: String,
    y2_marker_inputs: [String; 2],
    axis_marker_inputs: [[String; 2]; 3],
    polar_degrees: bool,
    polar_clockwise: bool,
    appearance: ChartAppearance,
    pub tab: ChartTab,
    pub save_defaults: bool,
    show_help: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            mode: DraftMode::Function,
            expression: "sin(x)".into(),
            from: "-6.28".into(),
            to: "6.28".into(),
            x: "X".into(),
            y: "Y".into(),
            x_expr: "cos(t)".into(),
            y_expr: "sin(t)".into(),
            log_x: false,
            log_y: false,
            equal_scale: false,
            markers: false,
            show_legend: true,
            x_min: String::new(),
            x_max: String::new(),
            y_min: String::new(),
            y_max: String::new(),
            x_label: String::new(),
            y_label: String::new(),
            show_y2: false,
            y2: SecondaryAxis::default(),
            committed_y2: None,
            y2_min: String::new(),
            y2_max: String::new(),
            y2_marker_inputs: Default::default(),
            axis_marker_inputs: Default::default(),
            polar_degrees: false,
            polar_clockwise: false,
            appearance: Default::default(),
            tab: ChartTab::Data,
            save_defaults: false,
            show_help: false,
        }
    }
}

impl Draft {
    pub fn vectors_preset() -> Self {
        Self {
            mode: DraftMode::Vectors,
            ..Self::default()
        }
    }

    pub fn parametric_preset() -> Self {
        Self {
            mode: DraftMode::Parametric,
            from: "0".into(),
            to: "6.283185".into(),
            x_expr: "cos(t)".into(),
            y_expr: "sin(t)".into(),
            equal_scale: true,
            ..Self::default()
        }
    }

    pub fn polar_preset() -> Self {
        Self {
            mode: DraftMode::Polar,
            expression: "1 + cos(θ)".into(),
            from: "0".into(),
            to: "6.283185".into(),
            equal_scale: true,
            ..Self::default()
        }
    }

    pub fn from_spec(spec: &ChartSpec, options: &ChartOptions) -> Self {
        let mut draft = Self::default();
        match spec {
            ChartSpec::Function {
                expression,
                from,
                to,
            } => {
                draft.mode = DraftMode::Function;
                draft.expression = expression.clone();
                draft.from = from.to_string();
                draft.to = to.to_string();
            }
            ChartSpec::Vectors { x, y } => {
                draft.mode = DraftMode::Vectors;
                draft.x = x.clone();
                draft.y = y.clone();
            }
            ChartSpec::Parametric {
                x_expr,
                y_expr,
                from,
                to,
            } => {
                draft.mode = DraftMode::Parametric;
                draft.x_expr = x_expr.clone();
                draft.y_expr = y_expr.clone();
                draft.from = from.to_string();
                draft.to = to.to_string();
            }
            ChartSpec::Polar {
                expression,
                from,
                to,
            } => {
                draft.mode = DraftMode::Polar;
                draft.expression = expression.clone();
                draft.from = from.to_string();
                draft.to = to.to_string();
            }
        }
        draft.set_format(options);
        draft.tab = ChartTab::Axes;
        draft
    }

    pub fn set_format(&mut self, options: &ChartOptions) {
        self.appearance = options.appearance.clone();
        self.log_x = options.log_x;
        self.log_y = options.log_y;
        self.equal_scale = options.equal_scale;
        self.markers = options.markers;
        self.show_legend = options.show_legend;
        self.x_min = options.x_min.map(|v| v.to_string()).unwrap_or_default();
        self.x_max = options.x_max.map(|v| v.to_string()).unwrap_or_default();
        self.y_min = options.y_min.map(|v| v.to_string()).unwrap_or_default();
        self.y_max = options.y_max.map(|v| v.to_string()).unwrap_or_default();
        self.x_label = options.x_label.clone();
        self.y_label = options.y_label.clone();
        self.show_y2 = options.y2_enabled;
        self.polar_degrees = options.polar_degrees;
        self.polar_clockwise = options.polar_clockwise;
        self.y2 = options.y2.clone().unwrap_or_default();
        self.remember_applied_format(options);
        self.y2_min = self.y2.min.map(|v| v.to_string()).unwrap_or_default();
        self.y2_max = self.y2.max.map(|v| v.to_string()).unwrap_or_default();
        self.y2_marker_inputs = std::array::from_fn(|i| {
            if self.y2.marker_expressions[i].is_empty() {
                self.y2.marker_values[i]
                    .map(|v| v.to_string())
                    .unwrap_or_default()
            } else {
                self.y2.marker_expressions[i].clone()
            }
        });
        self.axis_marker_inputs = options
            .axis_markers
            .map(|markers| markers.map(|value| value.map(|v| v.to_string()).unwrap_or_default()));
    }

    pub fn remember_applied_format(&mut self, options: &ChartOptions) {
        self.committed_y2 = options.y2.clone();
    }

    pub fn toggle_help(&mut self) {
        self.show_help = !self.show_help;
    }

    pub fn fields(&mut self, ui: &mut egui::Ui, defaults: Option<&ChartOptions>, editing: bool) {
        ui.horizontal_wrapped(|ui| {
            for (tab, name) in [
                (ChartTab::Axes, "Оси X, Y"),
                (ChartTab::Traces, "Трассировка"),
                (ChartTab::Numbers, "Формат числа"),
                (ChartTab::Labels, "Подписи"),
                (ChartTab::Defaults, "По умолчанию"),
                (ChartTab::Data, "Данные"),
            ] {
                ui.selectable_value(&mut self.tab, tab, name);
            }
        });
        ui.separator();
        if self.show_help {
            ui.label(match self.tab {
                ChartTab::Axes => {
                    "Оставьте границу пустой, чтобы определить её автоматически по данным."
                }
                ChartTab::Traces => {
                    "Параметры строк относятся к кривым в порядке ввода на вкладке «Данные»."
                }
                ChartTab::Numbers => {
                    "В общем формате порог n включает экспоненциальную запись от 10^n по модулю. Для дробей знаменатель до 100."
                }
                ChartTab::Labels => "Оставьте подпись пустой, чтобы скрыть её.",
                ChartTab::Defaults => {
                    "Умолчания хранятся в листе и применяются при вставке новых графиков."
                }
                ChartTab::Data => {
                    "Выберите способ построения и введите выражения или имена массивов."
                }
            });
        }
        match self.tab {
            ChartTab::Axes => {
                if self.mode != DraftMode::Polar {
                    ui.checkbox(&mut self.show_y2, "Вторая ось Y2")
                        .on_hover_text("Назначьте кривые на вкладке «Трассировка». При выключении настройки Y2 сохраняются.");
                }
                for (i, (name, log, min, max)) in [
                    ("X", &mut self.log_x, &mut self.x_min, &mut self.x_max),
                    ("Y", &mut self.log_y, &mut self.y_min, &mut self.y_max),
                ]
                .into_iter()
                .enumerate()
                {
                    ui.group(|ui| {
                        ui.strong(format!("Ось {name}"));
                        ui.horizontal_wrapped(|ui| {
                            if self.mode != DraftMode::Polar {
                                ui.checkbox(log, "Логарифмическая");
                            }
                            ui.checkbox(&mut self.appearance.grid[i], "Линии сетки");
                            ui.checkbox(&mut self.appearance.numbers[i], "Нумерация");
                        });
                        ui.horizontal_wrapped(|ui| {
                            field(ui, "Мин", min, 76.);
                            field(ui, "Макс", max, 76.);
                            ui.label("Делений");
                            ui.add(
                                egui::DragValue::new(&mut self.appearance.divisions[i])
                                    .range(1..=20),
                            );
                        });
                    });
                }
                for (axis, label) in ["Метки X", "Метки Y", "Метки радиуса"]
                    .into_iter()
                    .enumerate()
                {
                    if (axis == 2) == (self.mode == DraftMode::Polar) {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(label);
                            for (i, input) in self.axis_marker_inputs[axis].iter_mut().enumerate() {
                                field(ui, if i == 0 { "1" } else { "2" }, input, 64.);
                            }
                        });
                    }
                }
                if self.show_y2 && self.mode != DraftMode::Polar {
                    ui.group(|ui| {
                        ui.strong("Ось Y2");
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut self.y2.logarithmic, "Логарифмическая");
                            ui.checkbox(&mut self.y2.grid, "Линии сетки");
                            ui.color_edit_button_srgb(&mut self.y2.grid_color)
                                .on_hover_text("Цвет линий сетки Y2");
                            ui.checkbox(&mut self.y2.numbers, "Нумерация");
                        });
                        ui.horizontal_wrapped(|ui| {
                            field(ui, "Мин", &mut self.y2_min, 76.);
                            field(ui, "Макс", &mut self.y2_max, 76.);
                            ui.label("Делений");
                            ui.add(egui::DragValue::new(&mut self.y2.divisions).range(1..=20));
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut self.y2.show_markers, "Показывать метки");
                            ui.add_enabled_ui(self.y2.show_markers, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.color_edit_button_srgb(&mut self.y2.marker_color)
                                        .on_hover_text("Цвет меток Y2");
                                    for (input, label) in
                                        self.y2_marker_inputs.iter_mut().zip(["1", "2"])
                                    {
                                        field(ui, label, input, 60.);
                                    }
                                });
                            });
                        });
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    ui.strong("Отображение осей");
                    for (placement, name) in AxisPlacement::ALL {
                        ui.radio_value(&mut self.appearance.axes, placement, name);
                    }
                });
                ui.checkbox(&mut self.equal_scale, "Одинаковый масштаб")
                    .on_hover_text("Один масштаб для X и левой оси Y.");
            }
            ChartTab::Traces => {
                let is_polar = self.mode == DraftMode::Polar;
                let show_errors = self.mode == DraftMode::Vectors;
                let show_y2 = self.show_y2 && !is_polar;
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.show_legend, "Показывать легенду");
                    ui.checkbox(&mut self.markers, "Маркеры точек")
                        .on_hover_text("Показывать символы «Авто» на сплошных и штриховых линиях.");
                });
                ui.add_enabled_ui(self.show_legend, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Положение легенды");
                        let placement = &mut self.appearance.legend_placement;
                        let selected = LegendPlacement::ALL
                            .iter()
                            .find(|(value, _)| value == placement)
                            .map_or("", |(_, name)| *name);
                        egui::ComboBox::from_id_salt("legend_placement")
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for (value, name) in LegendPlacement::ALL {
                                    ui.selectable_value(placement, value, name);
                                }
                            });
                    });
                });
                egui::ScrollArea::horizontal()
                    .id_salt("trace_tables")
                    .show(ui, |ui| {
                        egui::Grid::new("chart_trace_styles")
                            .striped(true)
                            .show(ui, |ui| {
                                ui.strong("Кривая");
                                if show_y2 {
                                    ui.strong("Ось");
                                }
                                for heading in ["Подпись в легенде", "Линия", "Толщина", "Цвет"]
                                {
                                    ui.strong(heading);
                                }
                                ui.end_row();
                                for (i, trace) in self.appearance.traces.iter_mut().enumerate() {
                                    ui.label((i + 1).to_string());
                                    if show_y2 {
                                        ui.horizontal(|ui| {
                                            ui.selectable_value(&mut trace.secondary_y, false, "Y");
                                            ui.selectable_value(&mut trace.secondary_y, true, "Y2");
                                        });
                                    }
                                    ui.add(
                                        egui::TextEdit::singleline(&mut trace.label)
                                            .desired_width(118.)
                                            .char_limit(120),
                                    );
                                    let line = trace.line.for_plot(is_polar);
                                    let name = ChartLine::ALL
                                        .iter()
                                        .find(|(style, _)| *style == line)
                                        .map_or("", |(_, name)| *name);
                                    egui::ComboBox::from_id_salt(("trace_line", i))
                                        .selected_text(name)
                                        .show_ui(ui, |ui| {
                                            for (style, name) in ChartLine::ALL {
                                                if style.for_plot(is_polar) == style {
                                                    ui.selectable_value(
                                                        &mut trace.line,
                                                        style,
                                                        name,
                                                    );
                                                }
                                            }
                                        });
                                    ui.add_enabled(
                                        !matches!(line, ChartLine::Points | ChartLine::Columns),
                                        egui::DragValue::new(&mut trace.width)
                                            .range(0..=8)
                                            .custom_formatter(|value, _| {
                                                if value == 0. {
                                                    "Авто".into()
                                                } else {
                                                    format!("{value:.0}")
                                                }
                                            }),
                                    )
                                    .on_hover_text("Толщина линии в пунктах. 0 — стандартная.");
                                    ui.horizontal(|ui| {
                                        let [r, g, b, _] = COLORS[i].to_array();
                                        let mut rgb = trace.color.unwrap_or([r, g, b]);
                                        if ui.color_edit_button_srgb(&mut rgb).changed() {
                                            trace.color = Some(rgb);
                                        }
                                        if trace.color.is_some()
                                            && ui.small_button("Сброс").clicked()
                                        {
                                            trace.color = None;
                                        }
                                    });
                                    ui.end_row();
                                }
                            });
                        ui.separator();
                        egui::Grid::new("chart_trace_markers")
                            .striped(true)
                            .show(ui, |ui| {
                                for heading in ["Кривая", "Символ", "Размер", "Шаг"]
                                {
                                    ui.strong(heading);
                                }
                                if show_errors {
                                    ui.strong("Погрешность Y");
                                }
                                ui.end_row();
                                for (i, trace) in self.appearance.traces.iter_mut().enumerate() {
                                    ui.label((i + 1).to_string());
                                    marker_fields(ui, i, trace);
                                    if show_errors {
                                        ui.add(egui::TextEdit::singleline(&mut trace.y_error)
                                            .desired_width(112.)
                                            .hint_text("Переменная"))
                                            .on_hover_text("Имя скаляра или вектора выше графика. Погрешность откладывается в обе стороны по оси ряда.");
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            }
            ChartTab::Numbers => {
                for (kind, name) in AxisNumber::ALL {
                    ui.radio_value(&mut self.appearance.number, kind, name);
                }
                ui.horizontal(|ui| {
                    ui.label("Десятичных знаков");
                    ui.add(egui::DragValue::new(&mut self.appearance.digits).range(0..=12));
                });
                ui.checkbox(
                    &mut self.appearance.trailing_zeros,
                    "Показывать конечные нули",
                );
                let threshold = &mut self.appearance.exponential_threshold;
                ui.add_enabled_ui(self.appearance.number == AxisNumber::General, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Порог экспоненциальной записи")
                            .on_hover_text("Общий формат использует эту запись при |число| ≥ 10^n. При n = 3 порог равен 1000. Правило для малых чисел сохраняется.");
                        let mut automatic = threshold.is_none();
                        ui.checkbox(&mut automatic, "Авто")
                            .on_hover_text("Использовать обычный порог общего формата.");
                        let mut exponent = threshold.unwrap_or(4);
                        ui.add_enabled(
                            !automatic,
                            egui::DragValue::new(&mut exponent)
                                .range(0..=ChartAppearance::MAX_EXPONENTIAL_THRESHOLD)
                                .prefix("10^"),
                        )
                        .on_hover_text("Целый показатель степени n. Например, 3 для 1000.");
                        *threshold = (!automatic).then_some(exponent);
                    });
                });
            }
            ChartTab::Labels => {
                field(ui, "Заголовок", &mut self.appearance.title, 260.);
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.appearance.title_below, false, "Сверху");
                    ui.radio_value(&mut self.appearance.title_below, true, "Снизу");
                });
                field(ui, "Ось X", &mut self.x_label, 280.);
                field(ui, "Ось Y", &mut self.y_label, 280.);
                if self.show_y2 && self.mode != DraftMode::Polar {
                    field(ui, "Ось Y2", &mut self.y2.label, 280.);
                }
            }
            ChartTab::Defaults => {
                if ui.button("Использовать умолчания").clicked() {
                    let errors = self
                        .appearance
                        .traces
                        .each_mut()
                        .map(|trace| std::mem::take(&mut trace.y_error));
                    self.set_format(defaults.unwrap_or(&ChartOptions::default()));
                    for (trace, error) in self.appearance.traces.iter_mut().zip(errors) {
                        trace.y_error = error;
                    }
                }
                if editing {
                    ui.checkbox(
                        &mut self.save_defaults,
                        "Сохранить формат как умолчание этого листа",
                    );
                }
            }
            ChartTab::Data => self.data_fields(ui),
        }
    }

    fn data_fields(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.mode, DraftMode::Function, "y(x)");
            ui.selectable_value(&mut self.mode, DraftMode::Vectors, "Данные X, Y");
            ui.selectable_value(&mut self.mode, DraftMode::Parametric, "Параметр.");
            ui.selectable_value(&mut self.mode, DraftMode::Polar, "Полярный");
        });
        ui.add_space(6.);
        match self.mode {
            DraftMode::Function => {
                field(ui, "y =", &mut self.expression, 310.);
                ui.label("До четырёх кривых через «;», например sin(x); cos(x)");
                ui.horizontal(|ui| {
                    field(ui, "x от", &mut self.from, 80.);
                    field(ui, "до", &mut self.to, 80.);
                });
            }
            DraftMode::Vectors => {
                field(ui, "Массив X", &mut self.x, 260.);
                field(ui, "Массив Y", &mut self.y, 260.);
                ui.label("Имена массивов/диапазонов выше графика (несколько серий через «;»).");
            }
            DraftMode::Parametric => {
                field(ui, "x(t) =", &mut self.x_expr, 295.);
                field(ui, "y(t) =", &mut self.y_expr, 295.);
                ui.label("Параметр t или θ (до четырёх пар через «;»).");
                ui.horizontal(|ui| {
                    field(ui, "t от", &mut self.from, 80.);
                    field(ui, "до", &mut self.to, 80.);
                });
            }
            DraftMode::Polar => {
                field(ui, "r(θ) =", &mut self.expression, 295.);
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.polar_degrees, false, "Радианы");
                    ui.selectable_value(&mut self.polar_degrees, true, "Градусы");
                    ui.checkbox(&mut self.polar_clockwise, "По часовой стрелке");
                });
                ui.label("Угол θ (или t) задан в выбранных единицах. До четырёх кривых через «;».");
                ui.horizontal(|ui| {
                    field(ui, "θ от", &mut self.from, 80.);
                    field(ui, "до", &mut self.to, 80.);
                });
            }
        }
    }

    pub fn spec(&self) -> Calc<ChartSpec> {
        match self.mode {
            DraftMode::Function => Ok(ChartSpec::Function {
                expression: self.expression.trim().into(),
                from: number(self.from.trim())?,
                to: number(self.to.trim())?,
            }),
            DraftMode::Vectors => Ok(ChartSpec::Vectors {
                x: self.x.trim().into(),
                y: self.y.trim().into(),
            }),
            DraftMode::Parametric => Ok(ChartSpec::Parametric {
                x_expr: self.x_expr.trim().into(),
                y_expr: self.y_expr.trim().into(),
                from: number(self.from.trim())?,
                to: number(self.to.trim())?,
            }),
            DraftMode::Polar => Ok(ChartSpec::Polar {
                expression: self.expression.trim().into(),
                from: number(self.from.trim())?,
                to: number(self.to.trim())?,
            }),
        }
    }

    pub fn options(&self) -> Calc<ChartOptions> {
        let opt = |s: &str| -> Calc<Option<f64>> {
            let t = s.trim();
            if t.is_empty() {
                Ok(None)
            } else {
                Ok(Some(number(t)?))
            }
        };
        let x_min = opt(&self.x_min)?;
        let x_max = opt(&self.x_max)?;
        let y_min = opt(&self.y_min)?;
        let y_max = opt(&self.y_max)?;
        if let (Some(a), Some(b)) = (x_min, x_max) {
            if a >= b {
                return Err("X мин должен быть меньше X макс".into());
            }
        }
        if let (Some(a), Some(b)) = (y_min, y_max) {
            if a >= b {
                return Err("Y мин должен быть меньше Y макс".into());
            }
        }
        let log_x = self.mode != DraftMode::Polar && self.log_x;
        let log_y = self.mode != DraftMode::Polar && self.log_y;
        if log_x && (x_min.is_some_and(|v| v <= 0.) || x_max.is_some_and(|v| v <= 0.)) {
            return Err("Для логарифмической шкалы X пределы должны быть > 0".into());
        }
        if log_y && (y_min.is_some_and(|v| v <= 0.) || y_max.is_some_and(|v| v <= 0.)) {
            return Err("Для логарифмической шкалы Y пределы должны быть > 0".into());
        }
        let parse_y2 = || -> Calc<SecondaryAxis> {
            let min = opt(&self.y2_min)?;
            let max = opt(&self.y2_max)?;
            if matches!((min, max), (Some(a), Some(b)) if a >= b) {
                return Err("Y2 мин должен быть меньше Y2 макс".into());
            }
            if self.y2.logarithmic && [min, max].into_iter().flatten().any(|v| v <= 0.) {
                return Err("Для логарифмической шкалы Y2 пределы должны быть > 0".into());
            }
            let mut marker_values = [None; 2];
            for (i, input) in self.y2_marker_inputs.iter().enumerate() {
                marker_values[i] = match opt(input) {
                    Ok(value) => value,
                    Err(_) if !self.y2.show_markers => self
                        .committed_y2
                        .as_ref()
                        .and_then(|axis| axis.marker_values[i]),
                    Err(_) => None,
                };
            }
            if self.y2.logarithmic
                && self.y2.show_markers
                && marker_values.iter().flatten().any(|&value| value <= 0.)
            {
                return Err("Для логарифмической шкалы Y2 метки должны быть > 0".into());
            }
            Ok(SecondaryAxis {
                min,
                max,
                marker_values,
                marker_expressions: std::array::from_fn(|i| {
                    let text = self.y2_marker_inputs[i].trim();
                    if opt(text).is_err() && self.y2.show_markers {
                        text.into()
                    } else if !self.y2.show_markers {
                        self.committed_y2
                            .as_ref()
                            .map(|axis| axis.marker_expressions[i].clone())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    }
                }),
                label: self.y2.label.trim().into(),
                ..self.y2.clone()
            })
        };
        let y2 = match parse_y2() {
            Ok(axis) => {
                (self.show_y2 || self.committed_y2.is_some() || axis != SecondaryAxis::default())
                    .then_some(axis)
            }
            Err(error) if self.show_y2 && self.mode != DraftMode::Polar => return Err(error),
            Err(_) => self.committed_y2.clone(),
        };
        let mut axis_markers = [[None; 2]; 3];
        for (axis, values) in self.axis_marker_inputs.iter().enumerate() {
            for (slot, input) in values.iter().enumerate() {
                let value = opt(input)?;
                let positive = [self.log_x, self.log_y, true][axis];
                let visible = (axis == 2) == (self.mode == DraftMode::Polar);
                if visible && positive && value.is_some_and(|value| value <= 0.) {
                    return Err("Метки радиуса и логарифмических осей должны быть > 0".into());
                }
                axis_markers[axis][slot] = value;
            }
        }
        Ok(ChartOptions {
            axis_markers,
            polar_degrees: self.polar_degrees,
            polar_clockwise: self.polar_clockwise,
            log_x,
            log_y,
            equal_scale: self.equal_scale,
            markers: self.markers,
            show_legend: self.show_legend,
            x_min,
            x_max,
            y_min,
            y_max,
            x_label: self.x_label.trim().into(),
            y_label: self.y_label.trim().into(),
            y2_enabled: self.show_y2 && y2.is_some(),
            y2,
            appearance: self.appearance.clone(),
            error_margins: Default::default(),
        })
    }
}

fn marker_fields(ui: &mut egui::Ui, series: usize, trace: &mut ChartTraceStyle) {
    let selected = ChartMarker::ALL
        .iter()
        .find(|(shape, _)| *shape == trace.marker)
        .map_or("", |(_, name)| *name);
    egui::ComboBox::from_id_salt(("trace_marker", series))
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (shape, name) in ChartMarker::ALL {
                ui.selectable_value(&mut trace.marker, shape, name);
            }
        });

    let enabled = trace.marker != ChartMarker::None;
    // Represent Auto immediately below the first numeric size, so a single step selects 3.
    let mut size = u16::from(trace.marker_size.max(2));
    if ui
        .add_enabled(enabled, automatic_drag(&mut size, 2..=16))
        .on_hover_text("Размер символа в пунктах. 0 — стандартный размер.")
        .changed()
    {
        trace.marker_size = if size == 2 { 0 } else { size as u8 };
    }
    ui.add_enabled(enabled, automatic_drag(&mut trace.marker_every, 0..=1000))
        .on_hover_text("Ставить символ через указанное число точек. 0 — автоматический шаг.");
}

fn automatic_drag(value: &mut u16, range: RangeInclusive<u16>) -> egui::DragValue<'_> {
    let automatic = f64::from(*range.start());
    egui::DragValue::new(value)
        .range(range)
        .custom_formatter(move |value, _| {
            if value == automatic {
                "Авто".into()
            } else {
                format!("{value:.0}")
            }
        })
        .custom_parser(move |text| {
            let text = text.trim();
            if text.to_lowercase() == "авто" {
                Some(automatic)
            } else {
                text.parse().ok()
            }
        })
}

fn field(ui: &mut egui::Ui, label: &str, value: &mut String, width: f32) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        ui.add(
            egui::TextEdit::singleline(value)
                .desired_width(width.min(ui.available_width().max(48.)))
                .char_limit(512),
        );
    });
}

fn tick(n: f64) -> String {
    if n.abs() >= 10_000. || (n.abs() > 0. && n.abs() < 0.001) {
        format!("{n:.1e}")
    } else {
        let s = format!("{n:.3}");
        s.trim_end_matches('0').trim_end_matches('.').into()
    }
}

fn map_coord(v: f64, log: bool) -> Option<f64> {
    if log {
        (v > 0. && v.is_finite()).then(|| v.log10())
    } else {
        v.is_finite().then_some(v)
    }
}

fn paint_marker(
    painter: &Painter,
    center: Pos2,
    diameter: f32,
    marker: ChartMarker,
    color: Color32,
) {
    let r = diameter / 2.;
    let top = center - vec2(0., r);
    let bottom = center + vec2(0., r);
    let upper_left = center - vec2(r, r);
    let lower_right = center + vec2(r, r);
    let lower_left = center + vec2(-r, r);
    match marker {
        ChartMarker::Circle => {
            painter.circle_filled(center, r, color);
        }
        ChartMarker::CircleOutline => {
            painter.circle_stroke(center, r, Stroke::new(1.5_f32, color));
        }
        ChartMarker::Square => {
            painter.rect_filled(Rect::from_min_max(upper_left, lower_right), 0., color);
        }
        ChartMarker::Diamond => {
            painter.add(Shape::convex_polygon(
                vec![top, center + vec2(r, 0.), bottom, center - vec2(r, 0.)],
                color,
                Stroke::NONE,
            ));
        }
        ChartMarker::Triangle => {
            painter.add(Shape::convex_polygon(
                vec![top, lower_right, lower_left],
                color,
                Stroke::NONE,
            ));
        }
        ChartMarker::Cross => {
            let stroke = Stroke::new(1.5_f32, color);
            painter.line_segment([upper_left, lower_right], stroke);
            painter.line_segment([center + vec2(r, -r), lower_left], stroke);
        }
        ChartMarker::Auto | ChartMarker::None => {}
    }
}

fn unmap_coord(u: f64, log: bool) -> f64 {
    if log {
        10_f64.powf(u)
    } else {
        u
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    painter: &Painter,
    rect: Rect,
    data: &Calc<Curves>,
    options: &ChartOptions,
    is_polar: bool,
    viewport: Viewport,
    hover: Option<Pos2>,
    selected: bool,
    trace_mode: TraceMode,
    background: Option<Color32>,
) -> ChartRender {
    let line = Color32::from_rgb(218, 228, 232);
    let ink = Color32::from_rgb(47, 70, 81);
    let painter = painter.with_clip_rect(rect);
    painter.rect(
        rect,
        7.,
        background.unwrap_or(Color32::WHITE),
        Stroke::new(1_f32, if selected { COLORS[0] } else { line }),
        StrokeKind::Inside,
    );
    let Ok(curves) = data else {
        painter.text(
            rect.left_top() + vec2(10., 12.),
            Align2::LEFT_TOP,
            data.as_ref().unwrap_err(),
            FontId::proportional(12.),
            COLORS[1],
        );
        return ChartRender::default();
    };
    let appearance = &options.appearance;
    let title = appearance.title.trim();
    let top_title = if !title.is_empty() && !appearance.title_below {
        20.
    } else {
        0.
    };
    let bottom_title = if !title.is_empty() && appearance.title_below {
        20.
    } else {
        0.
    };
    let placement = options.show_legend.then_some(appearance.legend_placement);
    let top_pad = if placement == Some(LegendPlacement::Above) {
        32.
    } else {
        14.
    } + top_title;
    let bottom_legend = if placement == Some(LegendPlacement::Below) {
        20.
    } else {
        0.
    };
    let bottom_pad =
        if options.x_label.is_empty() { 33. } else { 44. } + bottom_title + bottom_legend;
    let left_pad = if options.y_label.is_empty() { 56. } else { 66. };
    let y2 = options.secondary_axis(is_polar);
    let right_pad = y2.filter(|axis| axis.numbers).map_or(15., |_| 60.);
    let grid = Rect::from_min_max(
        rect.min + vec2(left_pad, top_pad),
        rect.max - vec2(right_pad, bottom_pad),
    );
    if !grid.is_finite() || grid.width() < 20. || grid.height() < 15. {
        return ChartRender::default();
    }

    let logarithmic = options.axis_logarithmic(is_polar);
    let [log_x, log_y, _] = logarithmic;
    let Some(mut bounds) = options.mapped_bounds(
        curves
            .iter()
            .enumerate()
            .map(|(i, (_, points))| (i, points.as_slice())),
        is_polar,
    ) else {
        painter.text(
            grid.left_top() + vec2(8., 8.),
            Align2::LEFT_TOP,
            "Нет положительных точек для выбранной шкалы",
            FontId::proportional(12.),
            COLORS[1],
        );
        return ChartRender::default();
    };

    if let Some(frame) = viewport.frame.filter(|&frame| valid_bounds(frame)) {
        let visible_axes = if y2.is_some() { 3 } else { 2 };
        bounds[..visible_axes].copy_from_slice(&frame[..visible_axes]);
    }
    if !valid_bounds(bounds) {
        return ChartRender::default();
    }

    // Apply equal scale (1:1) when requested or in polar mode (without log axes).
    if (options.equal_scale || is_polar) && !log_x && !log_y {
        let pixels = [f64::from(grid.width()), f64::from(grid.height())];
        let [units_x, units_y] = std::array::from_fn(|i| (bounds[i][1] - bounds[i][0]) / pixels[i]);
        let units_per_pixel = units_x.max(units_y);
        for (i, bound) in bounds[..2].iter_mut().enumerate() {
            let [min, max] = *bound;
            let center = min + (max - min) * 0.5;
            let half_span = (0.5 * pixels[i]) * units_per_pixel;
            *bound = [center - half_span, center + half_span];
        }
        if !valid_bounds(bounds) {
            return ChartRender::default();
        }
    }

    // Apply interactive zoom around the center of the current frame.
    let zoom = if viewport.factor.is_finite() {
        viewport.factor.clamp(0.25, 16.0)
    } else {
        1.
    };
    if (zoom - 1.0).abs() > 1e-6 {
        let scaled = std::array::from_fn(|i| {
            let [min, max] = bounds[i];
            if i == 2 && y2.is_none() {
                return [min, max];
            }
            let half_span = (max - min) * 0.5;
            let center = min + half_span;
            let half = half_span / zoom;
            [center - half, center + half]
        });
        if valid_bounds(scaled) {
            bounds = scaled;
        }
    }

    let [[xmin, xmax], [ymin, ymax], _] = bounds;
    let transform = PlotTransform {
        grid,
        bounds,
        logarithmic,
        secondary: y2.is_some(),
    };

    let y2_grid_color = y2.map_or(line, |axis| {
        let [r, g, b] = axis.grid_color;
        Color32::from_rgb(r, g, b)
    });
    for (axis, (divisions, show_grid, show_numbers)) in [
        (
            appearance.divisions[0],
            appearance.grid[0],
            appearance.numbers[0],
        ),
        (
            appearance.divisions[1],
            appearance.grid[1],
            appearance.numbers[1],
        ),
    ]
    .into_iter()
    .chain(y2.map(|axis| (axis.divisions, axis.grid, axis.numbers)))
    .enumerate()
    {
        let count = divisions.clamp(1, 20);
        let [min, max] = bounds[axis];
        for i in 0..=count {
            let ratio = f32::from(i) / f32::from(count);
            let (pos, align) = if axis == 0 {
                let x = egui::lerp(grid.x_range(), ratio);
                if show_grid {
                    painter.vline(x, grid.y_range(), Stroke::new(1_f32, line));
                }
                (Pos2::new(x, grid.bottom() + 6.), Align2::CENTER_TOP)
            } else {
                let y = egui::lerp(grid.y_range(), 1. - ratio);
                if axis == 2 {
                    if show_grid {
                        painter.extend(Shape::dashed_line(
                            &[Pos2::new(grid.left(), y), Pos2::new(grid.right(), y)],
                            Stroke::new(1_f32, y2_grid_color),
                            4.,
                            3.,
                        ));
                    }
                    (Pos2::new(grid.right() + 6., y), Align2::LEFT_CENTER)
                } else {
                    if show_grid {
                        painter.hline(grid.x_range(), y, Stroke::new(1_f32, line));
                    }
                    (Pos2::new(grid.left() - 6., y), Align2::RIGHT_CENTER)
                }
            };
            if show_numbers {
                let value = min + (max - min) * f64::from(ratio);
                painter.text(
                    pos,
                    align,
                    appearance.tick(unmap_coord(value, logarithmic[axis])),
                    FontId::proportional(10.),
                    ink,
                );
            }
        }
    }
    let marker_color = Color32::from_rgb(185, 54, 54);
    if is_polar {
        let canvas = painter.with_clip_rect(grid);
        if let Some(center) = transform.project([0., 0.], false) {
            for radius in options.radial_markers([bounds[0], bounds[1]]) {
                if let Some(edge) = transform.project([radius, 0.], false) {
                    canvas.circle_stroke(
                        center,
                        edge.x - center.x,
                        Stroke::new(1_f32, marker_color),
                    );
                    canvas.text(
                        Pos2::new(
                            edge.x.clamp(grid.left(), grid.right()),
                            center.y.clamp(grid.top(), grid.bottom()),
                        ),
                        Align2::RIGHT_BOTTOM,
                        appearance.tick(radius),
                        FontId::proportional(10.),
                        marker_color,
                    );
                }
            }
        }
    } else {
        for (value, fraction) in options.marker_positions(0, bounds[0], log_x) {
            let x = egui::lerp(grid.x_range(), fraction as f32);
            painter.vline(x, grid.y_range(), Stroke::new(1_f32, marker_color));
            painter.text(
                Pos2::new(x, grid.top() + 3.),
                Align2::CENTER_TOP,
                appearance.tick(value),
                FontId::proportional(10.),
                marker_color,
            );
        }
        for (value, fraction) in options.marker_positions(1, bounds[1], log_y) {
            let y = egui::lerp(grid.y_range(), 1. - fraction as f32);
            painter.hline(grid.x_range(), y, Stroke::new(1_f32, marker_color));
            painter.text(
                Pos2::new(grid.left() + 4., (y - 2.).max(grid.top() + 12.)),
                Align2::LEFT_BOTTOM,
                appearance.tick(value),
                FontId::proportional(10.),
                marker_color,
            );
        }
    }
    if let Some(axis) = y2 {
        let [r, g, b] = axis.marker_color;
        let color = Color32::from_rgb(r, g, b);
        for (value, fraction) in axis.visible_markers(bounds[2]) {
            let y = egui::lerp(grid.y_range(), 1. - fraction as f32);
            painter.hline(grid.x_range(), y, Stroke::new(1_f32, color));
            painter.text(
                Pos2::new(grid.right() - 4., (y - 2.).max(grid.top() + 12.)),
                Align2::RIGHT_BOTTOM,
                appearance.tick(value),
                FontId::proportional(10.),
                color,
            );
        }
    }
    if !title.is_empty() {
        let y = if appearance.title_below {
            rect.bottom() - 11.
        } else {
            rect.top() + 11.
        };
        painter.text(
            Pos2::new(rect.center().x, y),
            Align2::CENTER_CENTER,
            title,
            FontId::proportional(13.),
            ink,
        );
    }

    let axis = Stroke::new(1_f32, Color32::from_rgb(144, 162, 170));
    let [at_x, at_y] = appearance
        .axes
        .positions([bounds[0], bounds[1]], [log_x, log_y]);
    if let Some(x) = at_x {
        painter.vline(egui::lerp(grid.x_range(), x as f32), grid.y_range(), axis);
    }
    if let Some(y) = at_y {
        painter.hline(
            grid.x_range(),
            egui::lerp(grid.y_range(), 1. - y as f32),
            axis,
        );
    }
    if y2.is_some() && appearance.axes != AxisPlacement::Hidden {
        painter.vline(grid.right(), grid.y_range(), axis);
    }

    let canvas = painter.with_clip_rect(grid);
    if is_polar {
        if let Some(origin) = transform.project([0., 0.], false) {
            let max_r = xmax.abs().max(xmin.abs()).max(ymax.abs()).max(ymin.abs());
            let px_per_unit = grid.width() / (xmax - xmin) as f32;
            for k in 1..=4 {
                let r_px = (max_r * (k as f64 / 4.0)) as f32 * px_per_unit;
                if r_px > 4.0 && r_px < grid.width().max(grid.height()) * 1.5 {
                    canvas.circle_stroke(origin, r_px, Stroke::new(0.8_f32, line));
                }
            }
        }
    }

    if !options.x_label.is_empty() {
        painter.text(
            Pos2::new(
                grid.center().x,
                rect.bottom() - 4. - bottom_title - bottom_legend,
            ),
            Align2::CENTER_BOTTOM,
            &options.x_label,
            FontId::proportional(11.),
            ink,
        );
    }
    if !options.y_label.is_empty() {
        painter.text(
            Pos2::new(rect.left() + 6., grid.top() - 2.),
            Align2::LEFT_BOTTOM,
            &options.y_label,
            FontId::proportional(11.),
            ink,
        );
    }
    if let Some(y2) = y2.filter(|axis| !axis.label.is_empty()) {
        painter
            .with_clip_rect(Rect::from_min_max(rect.center_top(), rect.max))
            .text(
                Pos2::new(rect.right() - 6., grid.top() - 2.),
                Align2::RIGHT_BOTTOM,
                &y2.label,
                FontId::proportional(11.),
                ink,
            );
    }

    let mut closest = None;
    let mut best = match trace_mode {
        TraceMode::Hover => 120.,
        _ => f32::INFINITY,
    };
    let mouse = hover.filter(|&pos| grid.contains(pos));
    let snap = mouse.filter(|_| !matches!(trace_mode, TraceMode::Cursor));
    let default_style = ChartTraceStyle::default();
    for (series, (_, points)) in curves.iter().enumerate() {
        let style = appearance.traces.get(series).unwrap_or(&default_style);
        let line = style.line.for_plot(is_polar);
        let secondary = options.trace_uses_y2(series, is_polar);
        let y_axis = if secondary { 2 } else { 1 };
        let color = style
            .color
            .map(|[r, g, b]| Color32::from_rgb(r, g, b))
            .unwrap_or(COLORS[series % COLORS.len()]);
        let mut run: Vec<Pos2> = Vec::new();
        let mut markers = Vec::new();
        let marker = style.marker_shape(options.markers);
        let diameter = style.marker_diameter(5.6);
        let marker_bounds = grid.expand(diameter / 2. + 1.);
        let valid_count = points.iter().flatten().count();
        let marker_step = style.marker_stride((valid_count / 60).max(1));
        let legacy_marker =
            style.marker == ChartMarker::Auto && style.marker_size == 0 && style.marker_every == 0;
        let mut drawn_pts = 0usize;
        let stroke = Stroke::new(style.line_width(1.7), color);
        let baseline = grid.bottom()
            - grid.height() * stem_base_fraction(bounds[y_axis], logarithmic[y_axis]) as f32;
        let column_width = if line == ChartLine::Columns {
            chart_column_width(
                points.iter().flatten().filter_map(|&point| {
                    transform.project(point, secondary).map(|p| f64::from(p.x))
                }),
                f64::from(grid.width()),
            ) as f32
        } else {
            0.
        };
        let polar_origin = is_polar
            .then(|| transform.project([0., 0.], false))
            .flatten();
        for (index, point) in points
            .iter()
            .copied()
            .chain(std::iter::once(None))
            .enumerate()
        {
            if let Some(values) = point {
                if let Some(pixel) = transform.project(values, secondary) {
                    let [x, y] = values;
                    if let Some([lo, hi]) = options.y_error_bounds(series, index, y) {
                        if let Some(top) = transform.project([x, hi], secondary) {
                            let base = transform.project([x, lo], secondary);
                            canvas.line_segment(
                                [top, base.unwrap_or(Pos2::new(top.x, grid.bottom()))],
                                stroke,
                            );
                            for end in [Some(top), base].into_iter().flatten() {
                                canvas
                                    .line_segment([end - vec2(3., 0.), end + vec2(3., 0.)], stroke);
                            }
                        }
                    }
                    let point_marker = marker.filter(|_| drawn_pts % marker_step == 0);
                    if let Some(mouse) = snap.filter(|_| {
                        grid.contains(pixel)
                            && (style.line != ChartLine::Points || point_marker.is_some())
                    }) {
                        let distance = mouse.distance_sq(pixel);
                        if distance < best {
                            best = distance;
                            closest = Some((
                                pixel,
                                transform.trace_sample(pixel, Some((values, series, secondary))),
                                color,
                            ));
                        }
                    }
                    if let Some(shape) = point_marker.filter(|_| marker_bounds.contains(pixel)) {
                        markers.push((pixel, diameter, shape));
                    }
                    drawn_pts += 1;
                    match line {
                        ChartLine::Stems => {
                            let base = polar_origin.unwrap_or(Pos2::new(pixel.x, baseline));
                            canvas.line_segment([base, pixel], stroke);
                        }
                        ChartLine::Columns => {
                            let half = column_width / 2.;
                            canvas.rect_filled(
                                Rect::from_two_pos(
                                    Pos2::new(pixel.x - half, baseline),
                                    Pos2::new(pixel.x + half, pixel.y),
                                ),
                                0.,
                                color,
                            );
                        }
                        ChartLine::Points => {}
                        _ => {
                            if style.line == ChartLine::Steps {
                                if let Some(previous) = run.last() {
                                    run.push(Pos2::new(pixel.x, previous.y));
                                }
                            }
                            run.push(pixel);
                        }
                    }
                    continue;
                }
            }
            if !run.is_empty() {
                if run.len() == 1 {
                    if legacy_marker
                        && (marker.is_none() || (drawn_pts - 1) % marker_step != 0)
                        && grid.expand(3.).contains(run[0])
                    {
                        markers.push((run[0], 6., ChartMarker::Circle));
                    }
                    run.clear();
                } else if style.line == ChartLine::Dashed {
                    canvas.extend(Shape::dashed_line(
                        &run,
                        Stroke::new(style.line_width(1.7), color),
                        7.,
                        4.,
                    ));
                    run.clear();
                } else {
                    canvas.add(Shape::line(
                        std::mem::take(&mut run),
                        Stroke::new(style.line_width(1.7), color),
                    ));
                }
            }
        }
        for (pixel, diameter, shape) in markers {
            paint_marker(&canvas, pixel, diameter, shape, color);
        }
    }

    if let Some(mouse) = mouse.filter(|_| matches!(trace_mode, TraceMode::Cursor)) {
        closest = Some((mouse, transform.trace_sample(mouse, None), ink));
    }
    if let Some((dot, sample, color)) = closest {
        let [x, y] = sample.coordinates;
        let guide = Stroke::new(0.8_f32, Color32::from_rgb(180, 194, 200));
        canvas.vline(dot.x, grid.y_range(), guide);
        canvas.hline(grid.x_range(), dot.y, guide);
        canvas.circle_filled(dot, 4., color);
        let readout = if is_polar {
            let (radius, angle) = options.polar_coordinates(x, y);
            let units = if options.polar_degrees {
                "°"
            } else {
                " рад"
            };
            format!(
                "x = {}   y = {}   r = {}   θ = {}{units}",
                tick(x),
                tick(y),
                tick(radius),
                tick(angle)
            )
        } else if let Some(y2) = sample.y2 {
            format!("x = {}   y = {}   y2 = {}", tick(x), tick(y), tick(y2))
        } else {
            format!("x = {}   y = {}", tick(x), tick(y))
        };
        painter.text(
            rect.right_bottom() - vec2(12., 7. + bottom_title + bottom_legend),
            Align2::RIGHT_BOTTOM,
            readout,
            FontId::proportional(10.),
            ink,
        );
    }
    if let Some(placement) = placement {
        let corner = placement.corner_box(
            [
                f64::from(grid.left()),
                f64::from(grid.top()),
                f64::from(grid.right()),
                f64::from(grid.bottom()),
            ],
            curves.len(),
        );
        if let Some(panel) = corner.as_ref() {
            painter.rect(
                Rect::from_min_size(
                    Pos2::new(panel.x as f32, panel.y as f32),
                    vec2(panel.width as f32, panel.height as f32),
                ),
                3.,
                Color32::from_white_alpha(245),
                Stroke::new(1_f32, line),
                StrokeKind::Inside,
            );
        }
        let column_width = rect.width() / curves.len().max(1) as f32;
        for (series, (name, _)) in curves.iter().enumerate() {
            let (label_at, width, row_height) = if let Some(panel) = corner.as_ref() {
                (
                    Pos2::new(
                        panel.x as f32 + 5.,
                        panel.row_y(series, curves.len()) as f32,
                    ),
                    panel.width as f32 - 10.,
                    (panel.height as f32 - 8.) / curves.len() as f32,
                )
            } else if !placement.is_corner() {
                let y = if placement == LegendPlacement::Below {
                    rect.bottom() - bottom_title - 17.
                } else {
                    rect.top() + 12. + top_title
                };
                (
                    Pos2::new(rect.left() + 10. + series as f32 * column_width, y),
                    (column_width - 12.).max(0.),
                    16.,
                )
            } else {
                break;
            };
            let style = appearance.traces.get(series).unwrap_or(&default_style);
            let color = style
                .color
                .map(|[r, g, b]| Color32::from_rgb(r, g, b))
                .unwrap_or(COLORS[series % COLORS.len()]);
            let label = if style.label.trim().is_empty() {
                name
            } else {
                &style.label
            };
            let legend = Rect::from_min_size(label_at, vec2(width, row_height));
            let swatch_painter = painter.with_clip_rect(legend);
            let swatch_y = label_at.y + 6.;
            let swatch = [
                Pos2::new(label_at.x, swatch_y),
                Pos2::new(label_at.x + 12., swatch_y),
            ];
            let stroke = Stroke::new(style.line_width(2.), color);
            match style.line.for_plot(is_polar) {
                ChartLine::Points => {}
                ChartLine::Dashed => {
                    swatch_painter.extend(Shape::dashed_line(&swatch, stroke, 4., 3.));
                }
                ChartLine::Steps => {
                    let mid = label_at.x + 6.;
                    swatch_painter.add(Shape::line(
                        vec![
                            swatch[0] + vec2(0., 3.),
                            Pos2::new(mid, swatch_y + 3.),
                            Pos2::new(mid, swatch_y - 3.),
                            swatch[1] - vec2(0., 3.),
                        ],
                        stroke,
                    ));
                }
                ChartLine::Stems => {
                    for x in [label_at.x + 3., label_at.x + 9.] {
                        swatch_painter.line_segment(
                            [Pos2::new(x, swatch_y + 4.), Pos2::new(x, swatch_y - 3.)],
                            stroke,
                        );
                    }
                }
                ChartLine::Columns => {
                    for x in [label_at.x + 3., label_at.x + 9.] {
                        swatch_painter.rect_filled(
                            Rect::from_min_max(
                                Pos2::new(x - 2., swatch_y - 4.),
                                Pos2::new(x + 2., swatch_y + 4.),
                            ),
                            0.,
                            color,
                        );
                    }
                }
                ChartLine::Solid => {
                    swatch_painter.line_segment(swatch, stroke);
                }
            }
            if let Some(marker) = style.marker_shape(options.markers) {
                paint_marker(
                    &swatch_painter,
                    swatch[0].lerp(swatch[1], 0.5),
                    style.marker_diameter(5.6).min(12.),
                    marker,
                    color,
                );
            }
            swatch_painter.text(
                label_at + vec2(16., 0.),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(11.5),
                color,
            );
        }
    }
    ChartRender {
        sample: closest.map(|(_, sample, _)| sample),
        transform: Some(transform),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chart_draws_steps_radial_stems_and_columns() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(430., 320.));
        let curves = Ok(vec![(
            "Ряд".into(),
            vec![
                Some([1., 1.]),
                Some([2., 2.]),
                None,
                Some([3., 3.]),
                Some([4., 1.]),
            ],
        )]);
        let color = Color32::from_rgb(15, 25, 30);
        for line in [ChartLine::Steps, ChartLine::Stems, ChartLine::Columns] {
            let mut options = ChartOptions {
                show_legend: false,
                ..Default::default()
            };
            options.appearance.traces[0] = ChartTraceStyle {
                line,
                marker: ChartMarker::CircleOutline,
                color: Some([15, 25, 30]),
                ..Default::default()
            };
            let mut origin = None;
            let is_polar = line == ChartLine::Stems;
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                let plot = draw(
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    &curves,
                    &options,
                    is_polar,
                    Viewport::default(),
                    None,
                    false,
                    TraceMode::Hover,
                    None,
                );
                origin = plot.transform.and_then(|t| t.project([0., 0.], false));
            });
            let markers: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Circle(circle) if circle.stroke.color == color => Some(circle),
                    _ => None,
                })
                .collect();
            assert_eq!(markers.len(), 4);
            assert!(markers
                .iter()
                .all(|circle| circle.fill == Color32::TRANSPARENT));
            if is_polar {
                let stems: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::LineSegment { points, stroke } if stroke.color == color => {
                            Some(points)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(stems.len(), 4);
                assert!(stems.iter().all(|pts| Some(pts[0]) == origin));
            } else if line == ChartLine::Columns {
                let columns: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
                        _ => None,
                    })
                    .collect();
                assert_eq!(columns.len(), 4);
                assert!(columns
                    .iter()
                    .all(|rect| rect.bottom() == columns[0].bottom()
                        && rect.width() > 1.
                        && rect.height() > 0.));
            } else {
                let paths: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Path(path) if path.points.len() == 3 => Some(&path.points),
                        _ => None,
                    })
                    .collect();
                assert_eq!(paths.len(), 2);
                assert!(paths
                    .iter()
                    .all(|pts| pts[0].y == pts[1].y && pts[1].x == pts[2].x));
            }
        }
    }

    #[test]
    fn chart_paints_trace_markers_with_independent_size_and_stride() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(400., 300.));
        let square_color = Color32::from_rgb(20, 40, 60);
        let mut options = ChartOptions {
            log_x: true,
            x_min: Some(1.),
            x_max: Some(256.),
            y_min: Some(0.),
            y_max: Some(3.),
            ..Default::default()
        };
        options.appearance.traces[0] = ChartTraceStyle {
            line: ChartLine::Points,
            marker: ChartMarker::Square,
            marker_size: 16,
            marker_every: 2,
            color: Some([20, 40, 60]),
            ..Default::default()
        };
        options.appearance.traces[1] = ChartTraceStyle {
            marker: ChartMarker::Circle,
            marker_size: 8,
            marker_every: 2,
            ..Default::default()
        };
        options.appearance.traces[2].marker = ChartMarker::None;
        let curves = Ok(vec![
            (
                "Квадраты".into(),
                vec![
                    Some([1., 1.]),
                    Some([2., 1.]),
                    None,
                    Some([-1., 1.]),
                    Some([4., 1.]),
                    Some([8., 1.]),
                    Some([16., 1.]),
                    Some([4096., 1.]),
                ],
            ),
            ("Круги".into(), vec![Some([2., 2.]), Some([4., 2.])]),
            ("Скрытый символ".into(), vec![Some([32., 0.5])]),
        ]);
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            draw(
                &ctx.layer_painter(egui::LayerId::background()),
                rect,
                &curves,
                &options,
                false,
                Viewport::default(),
                None,
                false,
                TraceMode::Hover,
                None,
            );
        });
        let grid = Rect::from_min_max(egui::pos2(56., 32.), egui::pos2(385., 267.));
        let squares: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Rect(shape) if shape.fill == square_color => {
                    Some((clipped.clip_rect, shape.rect))
                }
                _ => None,
            })
            .collect();
        assert_eq!(squares.len(), 4);
        for (square, expected_x) in squares.iter().zip([56., 138.25, 220.5]) {
            assert_eq!(square.0, grid);
            assert_eq!(square.1.center().x, expected_x);
            assert_eq!(square.1.size(), vec2(16., 16.));
        }
        assert_eq!(squares[3].1.size(), vec2(12., 12.));
        let circles: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                Shape::Circle(shape) => Some((clipped.clip_rect, shape.fill, shape.radius)),
                _ => None,
            })
            .collect();
        assert_eq!(circles.len(), 2);
        assert_eq!(circles[0], (grid, COLORS[1], 4.));
        assert_eq!((circles[1].1, circles[1].2), (COLORS[1], 4.));
    }

    #[test]
    fn chart_trace_snaps_across_series_and_inverts_the_zoomed_log_scale() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(400., 300.));
            let options = ChartOptions {
                log_x: true,
                show_legend: false,
                x_min: Some(1.),
                x_max: Some(1000.),
                y_min: Some(0.),
                y_max: Some(10.),
                ..Default::default()
            };
            let curves = Ok(vec![
                ("a".into(), vec![Some([1., 1.]), None, Some([1.0e8, 5.])]),
                ("b".into(), vec![Some([-1., 5.]), Some([31.6, 5.])]),
            ]);
            let viewport = Viewport {
                factor: 2.,
                ..Viewport::default()
            };
            let center = Pos2::new(220.5, 140.5);
            let snap = draw(
                &painter,
                rect,
                &curves,
                &options,
                false,
                viewport,
                Some(center),
                false,
                TraceMode::Data,
                None,
            )
            .sample
            .unwrap();
            assert_eq!(snap.series, Some(1));
            assert_eq!(snap.coordinates, [31.6, 5.]);
            let cursor = draw(
                &painter,
                rect,
                &curves,
                &options,
                false,
                viewport,
                Some(Pos2::new(56. + (385. - 56.) / 4., center.y)),
                false,
                TraceMode::Cursor,
                None,
            )
            .sample
            .unwrap();
            assert!(cursor.series.is_none());
            assert!((cursor.coordinates[0] - 10_f64.powf(1.125)).abs() < 1e-10);
            assert_eq!(cursor.coordinates[1], 5.);
            assert!(draw(
                &painter,
                rect,
                &curves,
                &options,
                false,
                viewport,
                Some(Pos2::new(20., center.y)),
                false,
                TraceMode::Data,
                None,
            )
            .sample
            .is_none());
        });
    }

    #[test]
    fn chart_zoom_rectangle_clips_and_normalizes_then_zooms_around_its_center() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(471., 247.));
            let options = ChartOptions {
                show_legend: false,
                x_min: Some(0.),
                x_max: Some(8.),
                y_min: Some(-2.),
                y_max: Some(2.),
                ..Default::default()
            };
            let curves = Ok(vec![(
                "Линия".into(),
                vec![Some([0., -2.]), Some([8., 2.])],
            )]);
            let render = |viewport| {
                draw(
                    &painter,
                    rect,
                    &curves,
                    &options,
                    false,
                    viewport,
                    None,
                    false,
                    TraceMode::Hover,
                    None,
                )
                .transform
                .unwrap()
            };
            let base = render(Viewport::default());
            assert_eq!(base.data_bounds()[..2], [[0., 8.], [-2., 2.]]);
            let upper_right = base.grid.left_top() + vec2(300., 50.);
            let lower_left = base.grid.left_bottom();
            let drag_end = lower_left + vec2(-40., 60.);
            let frame = base.selection(upper_right, drag_end);
            assert_eq!(frame, Some([[0., 6.], [-2., 1.], [0., 1.]]));
            assert_eq!(base.selection(lower_left, upper_right), frame);
            assert_eq!(base.selection(drag_end, upper_right), None);
            assert_eq!(
                base.selection(lower_left, lower_left + vec2(3., -30.)),
                None
            );
            assert_eq!(base.selection(upper_right, Pos2::new(f32::NAN, 0.)), None);

            let zoomed = render(Viewport { factor: 2., frame });
            assert_eq!(zoomed.data_bounds()[..2], [[1.5, 4.5], [-1.25, 0.25]]);
            let repeated = zoomed.selection(
                zoomed.grid.left_top() + vec2(100., 50.),
                zoomed.grid.right_bottom() - vec2(100., 50.),
            );
            assert_eq!(repeated, Some([[2.25, 3.75], [-0.875, -0.125], [0., 1.]]));
        });
    }

    #[test]
    fn chart_zoom_rectangle_reuses_mapped_coordinates_on_log_axes() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(471., 247.));
            let options = ChartOptions {
                show_legend: false,
                log_x: true,
                log_y: true,
                x_min: Some(1.),
                x_max: Some(10_000.),
                y_min: Some(0.01),
                y_max: Some(100.),
                ..Default::default()
            };
            let curves = Ok(vec![(
                "Линия".into(),
                vec![Some([1., 0.01]), Some([10_000., 100.])],
            )]);
            let render = |viewport, hover| {
                draw(
                    &painter,
                    rect,
                    &curves,
                    &options,
                    false,
                    viewport,
                    hover,
                    false,
                    TraceMode::Cursor,
                    None,
                )
            };
            let base = render(Viewport::default(), None).transform.unwrap();
            let frame = base.selection(
                base.grid.left_top() + vec2(100., 50.),
                base.grid.right_bottom() - vec2(100., 50.),
            );
            assert_eq!(frame, Some([[1., 3.], [-1., 1.], [0., 1.]]));
            let zoomed = render(Viewport { factor: 1., frame }, Some(base.grid.center()));
            let bounds = zoomed.transform.unwrap().data_bounds();
            assert_eq!(bounds[0], [10., 1000.]);
            assert!((bounds[1][0] - 0.1).abs() < 1e-12);
            assert_eq!(bounds[1][1], 10.);
            assert_eq!(zoomed.sample.unwrap().coordinates, [100., 1.]);
        });
    }

    #[test]
    fn chart_zoom_rectangle_keeps_equal_scale_and_rejects_invalid_frames() {
        let ctx = egui::Context::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(471., 247.));
            let curves = Ok(vec![("Линия".into(), vec![Some([0., 0.]), Some([8., 8.])])]);
            for is_polar in [false, true] {
                let options = ChartOptions {
                    show_legend: false,
                    equal_scale: !is_polar,
                    ..Default::default()
                };
                let render = |viewport| {
                    draw(
                        &painter,
                        rect,
                        &curves,
                        &options,
                        is_polar,
                        viewport,
                        None,
                        false,
                        TraceMode::Hover,
                        None,
                    )
                    .transform
                    .unwrap()
                };
                let zoomed = render(Viewport {
                    factor: 1.,
                    frame: Some([[3., 5.], [3., 5.], [0., 1.]]),
                });
                assert_eq!(zoomed.data_bounds()[..2], [[2., 6.], [3., 5.]]);
                let baseline = render(Viewport::default());
                let invalid = render(Viewport {
                    factor: f64::NAN,
                    frame: Some([[3., 3.], [f64::NAN, 5.], [0., 1.]]),
                });
                assert_eq!(invalid.data_bounds(), baseline.data_bounds());
            }
        });
    }

    #[test]
    fn chart_draft_preserves_last_applied_secondary_axis_when_hidden() {
        let mut draft = Draft::default();
        assert_eq!(draft.options().unwrap(), ChartOptions::default());
        draft.show_y2 = true;
        draft.y2_min = "0.1".into();
        draft.y2_max = "1000".into();
        draft.y2.logarithmic = true;
        draft.y2.label = "Давление".into();
        draft.appearance.traces[1].secondary_y = true;
        let enabled = draft.options().unwrap();
        draft.remember_applied_format(&enabled);

        draft.show_y2 = false;
        draft.y2_min = "0.2".into();
        let disabled = draft.options().unwrap();
        assert!(!disabled.y2_enabled);
        assert_eq!(disabled.y2.as_ref().unwrap().min, Some(0.2));
        draft.remember_applied_format(&disabled);

        draft.y2_max = "0.1".into();
        draft.show_legend = false;
        let options = draft.options().unwrap();
        assert!(!options.show_legend);
        assert!(!options.y2_enabled);
        assert_eq!(options.y2, disabled.y2);
        assert!(options.appearance.traces[1].secondary_y);
        draft.show_y2 = true;
        assert!(draft.options().is_err());

        draft.mode = DraftMode::Polar;
        let polar = draft.options().unwrap();
        assert!(polar.y2_enabled);
        assert_eq!(polar.y2, disabled.y2);
        assert!(polar.secondary_axis(true).is_none());

        let mut reopened = Draft::default();
        reopened.set_format(&disabled);
        assert_eq!(reopened.options().unwrap(), disabled);
        reopened.show_y2 = true;
        let reenabled = reopened.options().unwrap();
        assert_eq!(reenabled.secondary_axis(false), disabled.y2.as_ref());
        assert!(reenabled.appearance.traces[1].secondary_y);
    }

    #[test]
    fn chart_axis_markers_narrow_trace_controls_switch_both_ways() {
        let ctx = egui::Context::default();
        let mut draft = Draft {
            show_y2: true,
            tab: ChartTab::Traces,
            ..Default::default()
        };
        let draw = |draft: &mut Draft, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(365., 420.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(280.)
                            .show(ui, |ui| draft.fields(ui, None, true));
                    });
                },
            )
        };
        draw(&mut draft, vec![]);
        let frame = draw(&mut draft, vec![]);
        let control = |label| {
            frame
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(text)
                        if text.galley.text() == label
                            && s.clip_rect.contains(text.visual_bounding_rect().center()) =>
                    {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap()
        };
        for (label, secondary) in [("Y2", true), ("Y", false)] {
            let pos = control(label);
            draw(
                &mut draft,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            draw(
                &mut draft,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert_eq!(
                draft.options().unwrap().appearance.traces[0].secondary_y,
                secondary
            );
        }
    }

    #[test]
    fn secondary_axis_marker_inputs_allow_blank_and_validate_logarithmic_levels() {
        let mut draft = Draft::default();
        draft.show_y2 = true;
        draft.y2.logarithmic = true;
        draft.y2.show_markers = true;
        draft.y2_marker_inputs = ["0".into(), String::new()];
        assert!(draft.options().is_err());
        draft.y2_marker_inputs[0] = "100,5".into();
        let options = draft.options().unwrap();
        assert_eq!(
            options.y2.as_ref().unwrap().marker_values,
            [Some(100.5), None]
        );
        draft.set_format(&options);
        draft.y2.show_markers = false;
        draft.y2_marker_inputs[0] = "bad".into();
        let axis = draft.options().unwrap().y2.unwrap();
        assert!(!axis.show_markers);
        assert_eq!(axis.marker_values, [Some(100.5), None]);
        assert_eq!(axis.visible_markers([1., 3.]).count(), 0);
    }

    #[test]
    fn chart_uses_independent_y2_bounds_in_drawing_tracing_and_zoom() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(516., 347.));
        let curves = Ok(vec![
            ("Основная".into(), vec![Some([0., 2.]), Some([8., 4.])]),
            (
                "Правая".into(),
                vec![Some([0., 10.]), Some([4., 100.]), Some([8., 1000.])],
            ),
        ]);
        let mut options = ChartOptions {
            show_legend: false,
            x_min: Some(0.),
            x_max: Some(8.),
            y2_enabled: true,
            y2: Some(SecondaryAxis {
                logarithmic: true,
                label: "Правая шкала".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        options.appearance.traces[1].secondary_y = true;
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let render = |options, viewport, hover, mode, polar| {
                draw(
                    &painter, rect, &curves, options, polar, viewport, hover, false, mode, None,
                )
            };
            let base = render(&options, Viewport::default(), None, TraceMode::Data, false)
                .transform
                .unwrap();
            let [x, y, y2] = base.data_bounds();
            assert_eq!(x, [0., 8.]);
            assert_eq!(y, [1.9, 4.1]);
            assert!((y2[0] - 10_f64.powf(0.9)).abs() < 1e-9);
            assert!((y2[1] - 10_f64.powf(3.1)).abs() < 1e-9);
            let grid = base.grid;
            let snap = render(
                &options,
                Viewport::default(),
                Some(grid.center()),
                TraceMode::Data,
                false,
            )
            .sample
            .unwrap();
            assert_eq!(snap.series, Some(1));
            assert_eq!(snap.value(0), Some(4.));
            assert!((snap.value(1).unwrap() - 3.).abs() < 1e-9);
            assert_eq!(snap.value(2), Some(100.));
            let frame = base.selection(
                grid.left_top() + grid.size() / 4.,
                grid.right_bottom() - grid.size() / 4.,
            );
            let zoomed = render(
                &options,
                Viewport { factor: 1., frame },
                Some(grid.center()),
                TraceMode::Cursor,
                false,
            );
            let [x, y, y2] = zoomed.transform.unwrap().data_bounds();
            assert_eq!(x, [2., 6.]);
            assert!((y[0] - 2.45).abs() < 1e-9 && (y[1] - 3.55).abs() < 1e-9);
            assert!((y2[0] - 10_f64.powf(1.45)).abs() < 1e-9);
            assert!((y2[1] - 10_f64.powf(2.55)).abs() < 1e-9);
            assert!((zoomed.sample.unwrap().value(2).unwrap() - 100.).abs() < 1e-9);
            let reset = render(&options, Viewport::default(), None, TraceMode::Hover, false)
                .transform
                .unwrap();
            assert_eq!(reset.data_bounds(), base.data_bounds());
            let polar = render(&options, Viewport::default(), None, TraceMode::Hover, true)
                .transform
                .unwrap();
            assert!(!polar.secondary);
        });
        assert!(output.shapes.iter().any(|shape| {
            matches!(&shape.shape, Shape::Text(text) if text.galley.text() == "Правая шкала")
        }));
    }
}
