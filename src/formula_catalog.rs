use crate::{math_view::PaletteAction, tool_ribbon};
use eframe::egui;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Function,
    Unit,
    Operator,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Function => "Функции",
            Self::Unit => "Единицы",
            Self::Operator => "Операторы",
        }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    name: &'static str,
    token: &'static str,
    group: &'static str,
    detail: &'static str,
    aliases: &'static [&'static str],
    action: PaletteAction,
}

const UNITS: &[(&str, &str, &str, &str)] = &[
    ("m", "Метр", "meter metre", "Длина"),
    ("nm", "Нанометр", "nanometer", "Длина"),
    ("mm", "Миллиметр", "millimeter", "Длина"),
    ("µm", "Микрометр", "micrometer um", "Длина"),
    ("cm", "Сантиметр", "centimeter", "Длина"),
    ("dm", "Дециметр", "decimeter", "Длина"),
    ("km", "Километр", "kilometer", "Длина"),
    ("in", "Дюйм", "inch", "Длина"),
    ("ft", "Фут", "foot feet", "Длина"),
    ("yd", "Ярд", "yard", "Длина"),
    ("mi", "Миля", "mile", "Длина"),
    ("mg", "Миллиграмм", "milligram", "Масса"),
    ("g", "Грамм", "gram", "Масса"),
    ("kg", "Килограмм", "kilogram", "Масса"),
    ("lb", "Фунт", "pound lbs", "Масса"),
    ("tonne", "Тонна", "metric ton", "Масса"),
    ("ns", "Наносекунда", "nanosecond", "Время"),
    ("µs", "Микросекунда", "microsecond us", "Время"),
    ("ms", "Миллисекунда", "millisecond", "Время"),
    ("s", "Секунда", "second", "Время"),
    ("min", "Минута", "minute", "Время"),
    ("hr", "Час", "hour", "Время"),
    ("day", "Сутки", "day", "Время"),
    ("mN", "Миллиньютон", "millinewton", "Сила"),
    ("N", "Ньютон", "newton", "Сила"),
    ("kN", "Килоньютон", "kilonewton", "Сила"),
    ("MN", "Меганьютон", "meganewton", "Сила"),
    ("Pa", "Паскаль", "pascal", "Давление"),
    ("kPa", "Килопаскаль", "kilopascal", "Давление"),
    ("MPa", "Мегапаскаль", "megapascal", "Давление"),
    ("GPa", "Гигапаскаль", "gigapascal", "Давление"),
    ("bar", "Бар", "bar", "Давление"),
    ("atm", "Атмосфера", "atmosphere", "Давление"),
    (
        "psi",
        "Фунт на квадратный дюйм",
        "pounds per square inch",
        "Давление",
    ),
    ("mmHg", "Миллиметр ртутного столба", "mercury", "Давление"),
    ("J", "Джоуль", "joule", "Энергия"),
    ("mJ", "Миллиджоуль", "millijoule", "Энергия"),
    ("kJ", "Килоджоуль", "kilojoule", "Энергия"),
    ("MJ", "Мегаджоуль", "megajoule", "Энергия"),
    ("Wh", "Ватт-час", "watt hour", "Энергия"),
    ("kWh", "Киловатт-час", "kilowatt hour", "Энергия"),
    ("cal", "Калория", "calorie", "Энергия"),
    ("kcal", "Килокалория", "kilocalorie", "Энергия"),
    ("W", "Ватт", "watt", "Мощность"),
    ("mW", "Милливатт", "milliwatt", "Мощность"),
    ("kW", "Киловатт", "kilowatt", "Мощность"),
    ("MW", "Мегаватт", "megawatt", "Мощность"),
    ("hp", "Лошадиная сила", "horsepower", "Мощность"),
    ("Hz", "Герц", "hertz", "Частота"),
    ("kHz", "Килогерц", "kilohertz", "Частота"),
    ("MHz", "Мегагерц", "megahertz", "Частота"),
    ("GHz", "Гигагерц", "gigahertz", "Частота"),
    (
        "rpm",
        "Обороты в минуту",
        "revolutions per minute",
        "Частота",
    ),
    ("A", "Ампер", "ampere", "Электричество"),
    ("mA", "Миллиампер", "milliampere", "Электричество"),
    ("kA", "Килоампер", "kiloampere", "Электричество"),
    ("V", "Вольт", "volt", "Электричество"),
    ("mV", "Милливольт", "millivolt", "Электричество"),
    ("kV", "Киловольт", "kilovolt", "Электричество"),
    ("Ω", "Ом", "ohm", "Электричество"),
    ("kΩ", "Килоом", "kiloohm", "Электричество"),
    ("MΩ", "Мегаом", "megaohm", "Электричество"),
    ("C", "Кулон", "coulomb", "Электричество"),
    ("dyn", "Дина", "dyne", "Сила"),
    ("lbf", "Фунт-сила", "pound force", "Сила"),
    ("erg", "Эрг", "erg", "Энергия"),
    (
        "Δ°C",
        "Разность температур в градусах Цельсия",
        "ddegC delta Celsius",
        "Температура",
    ),
    (
        "Δ°F",
        "Разность температур в градусах Фаренгейта",
        "ddegF delta Fahrenheit",
        "Температура",
    ),
    ("°R", "Градус Ранкина", "Rankine", "Температура"),
    ("K", "Кельвин", "kelvin", "Температура"),
    ("°C", "Градус Цельсия", "celsius degC", "Температура"),
    ("°F", "Градус Фаренгейта", "fahrenheit degF", "Температура"),
    ("mol", "Моль", "mole", "Количество вещества"),
    ("cd", "Кандела", "candela", "Сила света"),
    ("L", "Литр", "liter litre", "Объём"),
    ("mL", "Миллилитр", "milliliter", "Объём"),
    ("rad", "Радиан", "radian", "Угол"),
    ("deg", "Градус", "degree", "Угол"),
];

const FUNCTIONS: &[(&str, &str, &str, &str)] = &[
    (
        "APPENDPRN",
        "Добавление строк в PRN",
        "APPENDPRN(\"файл.prn\", M)",
        "Файловые данные",
    ),
    (
        "atan2",
        "Арктангенс по двум координатам",
        "atan2(x, y)",
        "Тригонометрия",
    ),
    (
        "log",
        "Логарифм по заданному основанию",
        "log(x, b)",
        "Анализ",
    ),
    ("round", "Округление", "round(x, n)", "Числа"),
    ("interp", "Интерполяция", "interp(vs, vx, vy, x)", "Анализ"),
    (
        "WRITECSV",
        "Запись таблицы CSV",
        "WRITECSV(M, \"файл.csv\")",
        "Файловые данные",
    ),
    (
        "WRITEPRN",
        "Запись матрицы в PRN",
        "WRITEPRN(\"файл.prn\", M)",
        "Файловые данные",
    ),
    (
        "READCSV",
        "Чтение таблицы CSV",
        "READCSV(\"файл.csv\")",
        "Файловые данные",
    ),
    (
        "READPRN",
        "Чтение матрицы из PRN",
        "READPRN(\"файл.prn\")",
        "Файловые данные",
    ),
    (
        "F",
        "Абсолютная температура по Фаренгейту",
        "F(t)",
        "Температура",
    ),
];

fn math_tool(item: &tool_ribbon::ToolItem) -> Option<(Kind, &'static str, PaletteAction)> {
    let tool_ribbon::ToolAction::Math(action) = item.action else {
        return None;
    };
    let token = match action {
        PaletteAction::Call(token) => return Some((Kind::Function, token, action)),
        PaletteAction::Sqrt => "sqrt",
        PaletteAction::Abs => "abs",
        PaletteAction::Derivative => "diff",
        PaletteAction::Raw(token) => token,
        _ => item.short_label,
    };
    Some((Kind::Operator, token, action))
}

fn token_kind(token: &str) -> Option<Kind> {
    if token.is_empty() {
        return None;
    }
    if FUNCTIONS.iter().any(|entry| entry.0 == token) {
        return Some(Kind::Function);
    }
    if UNITS.iter().any(|entry| entry.0 == token) {
        return Some(Kind::Unit);
    }
    tool_ribbon::TOOLS
        .iter()
        .filter_map(math_tool)
        .find_map(|(kind, name, _)| (name == token).then_some(kind))
}

fn entries(kind: Kind) -> Vec<Entry> {
    if kind == Kind::Unit {
        return UNITS
            .iter()
            .map(|&(token, name, detail, group)| Entry {
                name,
                token,
                detail,
                group,
                aliases: &[],
                action: PaletteAction::Unit(token),
            })
            .collect();
    }
    let mut result: Vec<_> = tool_ribbon::TOOLS
        .iter()
        .filter_map(|item| {
            let (item_kind, token, action) = math_tool(item)?;
            if item_kind != kind {
                return None;
            }
            Some(Entry {
                name: item.name,
                token,
                group: tool_ribbon::group_meta(item.group).title,
                detail: item.tooltip,
                aliases: item.synonyms,
                action,
            })
        })
        .collect();
    if kind == Kind::Function {
        result.extend(FUNCTIONS.iter().map(|&(token, name, detail, group)| Entry {
            name,
            token,
            detail,
            group,
            aliases: &[],
            action: PaletteAction::Call(token),
        }));
    }
    result
}

fn matched(entry: &Entry, terms: &[String]) -> bool {
    terms.iter().all(|term| {
        [entry.name, entry.token, entry.group, entry.detail]
            .into_iter()
            .chain(entry.aliases.iter().copied())
            .any(|value| value.to_lowercase().contains(term))
    })
}

pub struct Catalog {
    kind: Kind,
    group: Option<&'static str>,
    query: String,
    selected: usize,
    focus: bool,
    help: bool,
    command: Option<&'static tool_ribbon::ToolItem>,
}

impl Catalog {
    pub fn new(kind: Kind) -> Self {
        Self {
            kind,
            group: None,
            query: String::new(),
            selected: 0,
            focus: true,
            help: false,
            command: None,
        }
    }

    pub fn help(token: &str) -> Self {
        let mut catalog = Self::new(Kind::Function);
        catalog.help = true;
        if !token.is_empty() {
            catalog.kind = token_kind(token).unwrap_or(Kind::Function);
            catalog.query = token.to_owned();
        }
        catalog
    }

    pub fn recognizes(token: &str) -> bool {
        token_kind(token).is_some()
    }

    pub fn command_help(command: &'static tool_ribbon::ToolItem) -> Self {
        let mut catalog = Self::help("");
        catalog.command = Some(command);
        catalog
    }

    pub fn show(&mut self, ctx: &egui::Context) -> (Option<PaletteAction>, bool) {
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("formula_catalog")).show(ctx, |ui| {
            ui.set_width(480.);
            ui.horizontal(|ui| {
                ui.heading(if self.command.is_some() {
                    "Справка по команде"
                } else if self.help {
                    "Справка по формуле"
                } else {
                    "Каталог формулы"
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("Закрыть").clicked();
                });
            });
            if let Some(command) = self.command {
                ui.label(command.name);
                if command.tooltip != command.name {
                    ui.label(command.tooltip);
                }
                if let Some(shortcut) = command.shortcut {
                    ui.label(shortcut);
                }
                if let tool_ribbon::ToolAction::Math(PaletteAction::Call(token)) = command.action {
                    if let Some(example) = example(token) {
                        ui.label(example);
                    }
                }
                return None;
            }
            ui.horizontal(|ui| {
                for kind in [Kind::Function, Kind::Unit, Kind::Operator] {
                    if ui
                        .selectable_label(kind == self.kind, kind.label())
                        .clicked()
                    {
                        self.kind = kind;
                        self.group = None;
                        self.selected = 0;
                    }
                }
            });
            let entries = entries(self.kind);
            let mut groups: Vec<_> = entries.iter().map(|entry| entry.group).collect();
            groups.sort_unstable();
            groups.dedup();
            let old_group = self.group;
            egui::ComboBox::from_id_salt("formula_catalog_group")
                .selected_text(self.group.unwrap_or("Все разделы"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.group, None, "Все разделы");
                    for group in groups {
                        ui.selectable_value(&mut self.group, Some(group), group);
                    }
                });
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Название, обозначение или раздел")
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut self.focus) {
                search.request_focus();
            }
            if search.changed() || self.group != old_group {
                self.selected = 0;
            }
            let terms: Vec<_> = self
                .query
                .split_whitespace()
                .map(str::to_lowercase)
                .collect();
            let mut hits: Vec<_> = entries
                .into_iter()
                .filter(|entry| {
                    self.group.is_none_or(|group| group == entry.group) && matched(entry, &terms)
                })
                .collect();
            if !terms.is_empty() {
                let query = self.query.trim();
                hits.sort_by_key(|entry| {
                    (
                        entry.token != query,
                        !entry.token.eq_ignore_ascii_case(query),
                    )
                });
            }
            self.selected = self.selected.min(hits.len().saturating_sub(1));
            let mut moved = false;
            if search.has_focus() {
                if ui.input_mut(|input| {
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                }) {
                    self.selected = (self.selected + 1).min(hits.len().saturating_sub(1));
                    moved = true;
                }
                if ui
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
                {
                    self.selected = self.selected.saturating_sub(1);
                    moved = true;
                }
            }
            egui::ScrollArea::vertical()
                .id_salt("catalog_results")
                .max_height(225.)
                .show(ui, |ui| {
                    for (index, entry) in hits.iter().enumerate() {
                        let label = if self.kind == Kind::Unit {
                            format!("{} · {} · {}", entry.token, entry.name, entry.group)
                        } else {
                            format!("{} · {}", entry.name, entry.group)
                        };
                        let row = ui
                            .selectable_label(index == self.selected, label)
                            .on_hover_text(entry.detail);
                        if row.clicked() {
                            self.selected = index;
                        }
                        if moved && index == self.selected {
                            row.scroll_to_me(None);
                        }
                    }
                });
            let Some(entry) = hits.get(self.selected) else {
                ui.label("Совпадений нет");
                return None;
            };
            ui.separator();
            ui.label(entry.detail);
            if self.kind == Kind::Unit {
                match entry.token {
                    "°C" => {
                        ui.label("Разность: 2 * °C. Абсолютная температура: C(20).");
                    }
                    "°F" => {
                        ui.label("Разность: 2 * °F. Абсолютная температура: F(68).");
                    }
                    token => {
                        ui.label(format!("Пример записи: 2 * {token} ="));
                    }
                }
            } else if let Some(example) = example(entry.token) {
                ui.label(example);
            }
            let enter = !self.help
                && (search.has_focus() || search.lost_focus())
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            (!self.help && (ui.button("Вставить").clicked() || enter)).then_some(entry.action)
        });
        (
            modal.inner,
            close || modal.inner.is_some() || modal.should_close(),
        )
    }
}

fn example(token: &str) -> Option<&'static str> {
    Some(match token {
        "sin" => "sin(π / 2) = 1",
        "cos" => "cos(0) = 1",
        "ln" => "ln(e) = 1",
        "log" => "log(8, 2) = 3",
        "round" => "round(1.234, 2) = 1.23",
        "sqrt" => "sqrt(9) = 3",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use list_rs::math_editor::MathEditor;

    #[test]
    fn catalog_unit_multiplies_a_number_in_one_undo_step() {
        let action = entries(Kind::Unit)
            .into_iter()
            .find(|entry| entry.token == "MPa")
            .unwrap()
            .action;
        for (start, expected) in [
            ("2", "2*MPa"),
            ("2*", "2*MPa"),
            ("2 * ", "2 * MPa"),
            ("2.5", "2.5*MPa"),
            ("2e-3", "2e-3*MPa"),
            ("", "MPa"),
            ("x2", "x2MPa"),
            ("p := 30", "p := 30*MPa"),
            ("2 ", "2 *MPa"),
        ] {
            let mut editor = MathEditor::empty();
            editor.insert_raw(start);
            assert!(action.apply(&mut editor));
            assert_eq!(editor.to_source(), expected);
            assert!(editor.undo());
            assert_eq!(editor.to_source(), start);
        }
        let mut editor = MathEditor::empty();
        editor.insert_fraction();
        editor.insert_raw("3");
        let path = editor.cursor.path.clone();
        action.apply(&mut editor);
        assert_eq!(editor.slot_at(&path).unwrap().to_source(), "3*MPa");
        editor.select_slot(path.clone());
        action.apply(&mut editor);
        assert_eq!(editor.slot_at(&path).unwrap().to_source(), "MPa");
    }
}
