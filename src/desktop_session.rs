use super::{
    desktop_panels, math_view::PaletteTab, tool_ribbon, Calc, Open, Workbench, Worksheet, MENU_BG,
};
use eframe::egui::{self, Frame, Key, Modifiers};
use list_rs::mcp_json::{parse_json, Json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Instant;

mod recovery;
use recovery::{Found, Recovery};

const RECENT_LIMIT: usize = 12;

pub(super) fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PanelSettings {
    toolbar: bool,
    format_bar: bool,
    palette: bool,
    expanded: bool,
    group: PaletteTab,
    inputs: bool,
    grid: bool,
    outlines: bool,
    additional: desktop_panels::Layout,
}

impl PanelSettings {
    fn read(editor: &Workbench) -> Self {
        Self {
            toolbar: editor.show_toolbar,
            format_bar: editor.show_format_bar,
            palette: editor.show_palette,
            expanded: editor.ribbon_expanded,
            group: editor.palette_tab,
            inputs: editor.show_inputs,
            grid: editor.show_grid,
            outlines: editor.show_regions,
            additional: editor.additional_panels,
        }
    }

    fn apply(self, editor: &mut Workbench) {
        editor.show_toolbar = self.toolbar;
        editor.show_format_bar = self.format_bar;
        editor.show_palette = self.palette;
        editor.ribbon_expanded = self.expanded;
        editor.palette_tab = self.group;
        editor.show_inputs = self.inputs;
        editor.show_grid = self.grid;
        editor.show_regions = self.outlines;
        editor.additional_panels = self.additional;
    }

    fn from_json(json: &Json, defaults: Self) -> Self {
        let get = |key, fallback| json.get(key).and_then(Json::as_bool).unwrap_or(fallback);
        let tag = json.get("group").and_then(Json::as_str);
        let group = tool_ribbon::GROUPS
            .iter()
            .find(|group| Some(group.id) == tag)
            .map_or(defaults.group, |group| group.tab);
        Self {
            toolbar: get("toolbar", defaults.toolbar),
            format_bar: get("format_bar", defaults.format_bar),
            palette: get("palette", defaults.palette),
            expanded: get("expanded", defaults.expanded),
            group,
            inputs: get("inputs", defaults.inputs),
            grid: get("grid", defaults.grid),
            outlines: get("outlines", defaults.outlines),
            additional: json
                .get("additional")
                .map_or(defaults.additional, |layout| {
                    desktop_panels::Layout::from_json(layout, defaults.additional)
                }),
        }
    }

    fn to_json(self) -> Json {
        let group = tool_ribbon::GROUPS
            .iter()
            .find(|meta| meta.tab == self.group);
        Json::obj(vec![
            ("toolbar", Json::Bool(self.toolbar)),
            ("format_bar", Json::Bool(self.format_bar)),
            ("palette", Json::Bool(self.palette)),
            ("expanded", Json::Bool(self.expanded)),
            ("group", group.map_or(Json::Null, |meta| Json::s(meta.id))),
            ("inputs", Json::Bool(self.inputs)),
            ("grid", Json::Bool(self.grid)),
            ("outlines", Json::Bool(self.outlines)),
            ("additional", self.additional.to_json()),
        ])
    }
}

struct Preferences {
    path: Option<PathBuf>,
    recent: Vec<PathBuf>,
    panels: PanelSettings,
}

impl Preferences {
    fn load(path: Option<PathBuf>, panels: PanelSettings) -> Self {
        let json = path.as_deref().and_then(|path| {
            let metadata = std::fs::metadata(path).ok()?;
            if metadata.len() > 256 * 1024 {
                return None;
            }
            parse_json(&std::fs::read_to_string(path).ok()?).ok()
        });
        let recent = json
            .as_ref()
            .and_then(|json| json.get("recent")?.as_array())
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(PathBuf::from)
            .take(RECENT_LIMIT)
            .collect();
        let panels = json
            .as_ref()
            .and_then(|json| json.get("panels"))
            .map_or(panels, |json| PanelSettings::from_json(json, panels));
        Self {
            path,
            recent,
            panels,
        }
    }

    fn record_open(&mut self, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if self.recent.first() == Some(&path) {
            return;
        }
        self.recent.retain(|other| !same_path(other, &path));
        self.recent.insert(0, path);
        self.recent.truncate(RECENT_LIMIT);
        self.save();
    }

    fn save(&self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let Some(parent) = path.parent() else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let temp = parent.join(format!("session-{}-{}.tmp", std::process::id(), next_id()));
        let json = Json::obj(vec![
            (
                "recent",
                Json::arr(
                    self.recent
                        .iter()
                        .filter_map(|path| path.to_str())
                        .map(Json::s)
                        .collect(),
                ),
            ),
            ("panels", self.panels.to_json()),
        ]);
        if list_rs::editing::write_copy(&temp, &json.to_json_string()).is_ok()
            && std::fs::rename(&temp, path).is_err()
        {
            let _ = std::fs::remove_file(temp);
        }
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    left == right
        || left
            .canonicalize()
            .ok()
            .zip(right.canonicalize().ok())
            .is_some_and(|(left, right)| left == right)
}

#[derive(Clone, Copy)]
enum Confirmation {
    Tab,
    Exit,
}

enum TabAction {
    Select(usize),
    Close(usize),
    Add,
}

struct RecoveryDialog {
    found: Found,
    confirm_discard: bool,
    error: Option<String>,
}

pub(super) struct Session {
    editors: Vec<Workbench>,
    active: usize,
    load: Option<mpsc::Receiver<Calc<Worksheet>>>,
    confirmation: Option<Confirmation>,
    allow_exit: bool,
    prefs: Preferences,
    recovery: Option<Recovery>,
    recovery_dialog: Option<RecoveryDialog>,
    recovery_error: Option<String>,
}

impl Session {
    pub(super) fn new(editor: Workbench) -> Self {
        let path = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("List-rs").join("session.json"));
        Self::with_preferences(editor, path)
    }

    fn with_preferences(mut editor: Workbench, path: Option<PathBuf>) -> Self {
        let recovery = path
            .as_deref()
            .map(|path| Recovery::new(path.with_file_name("recovery")));
        let mut prefs = Preferences::load(path, PanelSettings::read(&editor));
        prefs.panels.apply(&mut editor);
        if let Some(path) = &editor.document.path {
            prefs.record_open(path.clone());
        }
        let mut session = Self {
            editors: vec![editor],
            active: 0,
            load: None,
            confirmation: None,
            allow_exit: false,
            prefs,
            recovery,
            recovery_dialog: None,
            recovery_error: None,
        };
        session.find_recovery(false);
        session
    }

    fn find_recovery(&mut self, show_empty: bool) {
        let Some(recovery) = &self.recovery else {
            if show_empty {
                self.editors[self.active].error = Some("Папка восстановления недоступна".into());
            }
            return;
        };
        match recovery.discover() {
            Ok(found) if !found.files.is_empty() => {
                self.recovery_dialog = Some(RecoveryDialog {
                    found,
                    confirm_discard: false,
                    error: None,
                });
            }
            Ok(_) if show_empty => {
                self.editors[self.active].status = "Копий для восстановления нет".into()
            }
            Ok(_) => {}
            Err(error) => self.recovery_error = Some(error),
        }
    }

    fn sync_recovery(&mut self, ctx: &egui::Context) {
        if self.allow_exit {
            return;
        }
        if let Some(recovery) = &mut self.recovery {
            match recovery.save_changed(&self.editors, Instant::now()) {
                Err(error) => self.recovery_error = Some(error),
                Ok(true) => self.recovery_error = None,
                Ok(false) => {}
            }
            if self.editors.iter().any(|editor| editor.document.unsaved) {
                ctx.request_repaint_after(recovery::INTERVAL);
            }
        }
    }

    fn finish_recovery(&mut self) {
        if let Some(recovery) = &mut self.recovery {
            recovery.finish();
        }
    }

    fn show_recovery(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.recovery_dialog.take() else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("recover_tabs")).show(ctx, |ui| {
            ui.set_width(420.);
            ui.heading("Восстановление листов");
            let selected = dialog.found.files.iter().any(|file| file.checked);
            if dialog.confirm_discard {
                ui.label("Удалить выбранные резервные копии?");
            } else {
                ui.label("Выберите листы, которые нужно открыть с несохранёнными правками.");
                egui::ScrollArea::vertical()
                    .max_height(240.)
                    .show(ui, |ui| {
                        for file in &mut dialog.found.files {
                            ui.checkbox(&mut file.checked, &file.title);
                        }
                    });
            }
            if let Some(error) = &dialog.error {
                ui.label(error);
            }
            ui.horizontal_wrapped(|ui| {
                if dialog.confirm_discard {
                    (
                        false,
                        ui.button("Удалить копии").clicked(),
                        ui.button("Назад").clicked(),
                    )
                } else {
                    (
                        ui.add_enabled(selected, egui::Button::new("Восстановить"))
                            .clicked(),
                        ui.add_enabled(selected, egui::Button::new("Удалить выбранные…"))
                            .clicked(),
                        ui.button("Позже").clicked(),
                    )
                }
            })
            .inner
        });
        if response.should_close() || (response.inner.2 && !dialog.confirm_discard) {
            return;
        }
        if response.inner.2 {
            dialog.confirm_discard = false;
        } else if response.inner.1 && !dialog.confirm_discard {
            dialog.confirm_discard = true;
        } else if response.inner.0 || response.inner.1 {
            self.process_recovery(&mut dialog, response.inner.1, ctx);
            dialog.confirm_discard = false;
        }
        if !dialog.found.files.is_empty() {
            self.recovery_dialog = Some(dialog);
        }
    }

    fn process_recovery(
        &mut self,
        dialog: &mut RecoveryDialog,
        discard: bool,
        ctx: &egui::Context,
    ) {
        let recovery = self.recovery.as_mut().unwrap();
        let mut restored = Vec::new();
        dialog.error = None;
        dialog.found.files.retain(|file| {
            if !file.checked {
                return true;
            }
            let result = if discard {
                file.remove()
            } else {
                file.read().and_then(|document| {
                    let mut editor = Workbench::with_document(ctx, document, None);
                    editor.status = "Восстановлена копия с несохранёнными правками".into();
                    recovery.adopt(file, &editor)?;
                    restored.push(editor);
                    Ok(())
                })
            };
            if let Err(error) = result {
                dialog.error = Some(error);
                return true;
            }
            false
        });
        if !restored.is_empty() {
            self.editors.extend(restored);
            self.switch(self.editors.len() - 1, ctx);
        }
    }

    fn switch(&mut self, index: usize, ctx: &egui::Context) {
        if self.active == index {
            return;
        }
        self.capture_panels();
        let old = &mut self.editors[self.active];
        egui::Popup::close_id(ctx, old.sheet_menu_id());
        old.tool_search = tool_ribbon::SearchState::default();
        if let Some(animation) = &mut old.animation {
            animation.playing = false;
        }
        old.drag = None;
        old.resize_drag = None;
        old.marquee = None;
        let clipboard = std::mem::take(&mut old.clipboard);
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
        self.active = index;
        let new = &mut self.editors[index];
        new.clipboard = clipboard;
        self.prefs.panels.apply(new);
        if let Some(draft) = &mut new.insertion {
            draft.focus = true;
        }
    }

    fn capture_panels(&mut self) {
        let panels = PanelSettings::read(&self.editors[self.active]);
        if self.prefs.panels != panels {
            self.prefs.panels = panels;
            self.prefs.save();
        }
    }

    fn add_sheet(&mut self, document: Worksheet, ctx: &egui::Context) {
        if let Some(path) = &document.path {
            self.prefs.record_open(path.clone());
        }
        self.editors
            .push(Workbench::with_document(ctx, document, None));
        self.switch(self.editors.len() - 1, ctx);
    }

    fn open_file(&mut self, path: PathBuf, ctx: &egui::Context) {
        if let Some(index) = self.editors.iter().position(|editor| {
            editor
                .document
                .path
                .as_deref()
                .is_some_and(|existing| same_path(existing, &path))
        }) {
            self.prefs.record_open(path);
            self.switch(index, ctx);
            return;
        }
        if self.load.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        self.load = Some(receiver);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Worksheet::from_path(path));
            ctx.request_repaint();
        });
    }

    fn poll_open(&mut self, ctx: &egui::Context) {
        if self.confirmation.is_some() || self.editors[self.active].has_modal() {
            return;
        }
        let Some(receiver) = &self.load else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Disconnected) => Err("Не удалось загрузить лист".into()),
            Err(mpsc::TryRecvError::Empty) => return,
        };
        self.load = None;
        match result {
            Ok(document) => self.add_sheet(document, ctx),
            Err(error) => {
                let active = &mut self.editors[self.active];
                active.status = "Лист не открыт".into();
                active.error = Some(error);
            }
        }
    }

    fn is_dirty(&self, index: usize) -> bool {
        let editor = &self.editors[index];
        editor.document.unsaved || editor.has_draft()
    }

    fn request_tab_close(&mut self, index: usize, ctx: &egui::Context) {
        if self.is_dirty(index) {
            self.switch(index, ctx);
            self.confirmation = Some(Confirmation::Tab);
        } else {
            self.remove_tab(index, ctx);
        }
    }

    fn remove_tab(&mut self, index: usize, ctx: &egui::Context) {
        let id = self.editors[index].recovery_id;
        if self.editors.len() == 1 {
            match Worksheet::blank() {
                Ok(document) => self.editors[0].replace(document),
                Err(error) => self.editors[0].error = Some(error),
            }
        } else if index == self.active {
            let next = if index + 1 == self.editors.len() {
                index - 1
            } else {
                index + 1
            };
            self.switch(next, ctx);
            self.editors.remove(index);
            if index < self.active {
                self.active -= 1;
            }
        } else {
            self.editors.remove(index);
            if index < self.active {
                self.active -= 1;
            }
        }
        if let Some(recovery) = &mut self.recovery {
            if let Err(error) = recovery.forget(id) {
                self.recovery_error = Some(error);
            }
        }
    }

    fn request_exit(&mut self, start: usize, ctx: &egui::Context) {
        if let Some(dirty) = (start..self.editors.len()).find(|&index| self.is_dirty(index)) {
            self.switch(dirty, ctx);
            self.confirmation = Some(Confirmation::Exit);
        } else {
            self.finish_recovery();
            self.allow_exit = true;
            self.confirmation = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn show_confirmation(&mut self, ctx: &egui::Context) {
        let Some(confirmation) = self.confirmation else {
            return;
        };
        let editor = &mut self.editors[self.active];
        let response =
            egui::Modal::new(egui::Id::new("close_sheet_confirmation")).show(ctx, |ui| {
                ui.heading("Есть несохранённые изменения");
                ui.label(&editor.document.name);
                if editor.has_draft() {
                    ui.label(
                        "Чтобы сохранить черновик, отмените закрытие и примените правку на листе.",
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    (
                        ui.add_enabled(!editor.has_draft(), egui::Button::new("Сохранить копию…"))
                            .clicked(),
                        ui.button("Продолжить без сохранения").clicked(),
                        ui.button("Отмена").clicked(),
                    )
                })
                .inner
            });
        if response.inner.1 || (response.inner.0 && editor.save_copy()) {
            self.confirmation = None;
            match confirmation {
                Confirmation::Tab => self.remove_tab(self.active, ctx),
                Confirmation::Exit => self.request_exit(self.active + 1, ctx),
            }
        } else if response.inner.2 || response.should_close() {
            self.confirmation = None;
        }
    }

    fn run_command(&mut self, command: Open, ctx: &egui::Context) {
        match command {
            Open::Picker if self.load.is_none() => {
                let mut dialog =
                    rfd::FileDialog::new().add_filter("Лист Mathcad", &["xmcd", "xmcdz"]);
                if let Some(parent) = self.editors[self.active]
                    .document
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                {
                    dialog = dialog.set_directory(parent);
                }
                if let Some(path) = dialog.pick_file() {
                    self.open_file(path, ctx);
                }
            }
            Open::Picker => {}
            Open::File(path) => self.open_file(path, ctx),
            Open::Recovery => self.find_recovery(true),
            Open::Blank | Open::Demo => {
                let result = if matches!(command, Open::Blank) {
                    Worksheet::blank()
                } else {
                    Worksheet::chart_example()
                };
                match result {
                    Ok(document) => self.add_sheet(document, ctx),
                    Err(error) => self.editors[self.active].error = Some(error),
                }
            }
            Open::CloseTab => self.request_tab_close(self.active, ctx),
            Open::Exit => self.request_exit(0, ctx),
        }
    }

    fn navigate_tabs(&mut self, ctx: &egui::Context) {
        let (backward, forward, close) = ctx.input_mut(|input| {
            (
                input.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab),
                input.consume_key(Modifiers::CTRL, Key::Tab),
                input.consume_key(Modifiers::CTRL, Key::W),
            )
        });
        if close {
            self.request_tab_close(self.active, ctx);
        } else if backward || forward {
            let count = self.editors.len();
            let index = if backward {
                (self.active + count - 1) % count
            } else {
                (self.active + 1) % count
            };
            self.switch(index, ctx);
        }
    }
}

impl Session {
    fn update_frame(&mut self, ctx: &egui::Context) {
        if !self.allow_exit && ctx.input(|input| input.viewport().close_requested()) {
            if self.confirmation.is_some()
                || self
                    .editors
                    .iter()
                    .enumerate()
                    .any(|(index, _)| self.is_dirty(index))
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if self.confirmation.is_none() {
                    self.recovery_dialog = None;
                    self.request_exit(0, ctx);
                }
            } else {
                self.finish_recovery();
                self.allow_exit = true;
            }
        }
        if self.recovery_dialog.is_none() {
            self.poll_open(ctx);
        }
        if self.confirmation.is_none()
            && self.recovery_dialog.is_none()
            && !self.editors[self.active].has_modal()
        {
            self.navigate_tabs(ctx);
        }

        let tabs: Vec<_> = self
            .editors
            .iter()
            .enumerate()
            .map(|(index, editor)| {
                (
                    editor.document.name.clone(),
                    editor.document.path.clone(),
                    self.is_dirty(index),
                )
            })
            .collect();
        let active = self.active;
        let session_modal = self.confirmation.is_some() || self.recovery_dialog.is_some();
        let can_navigate = !session_modal && !self.editors[active].has_modal();
        let mut action = None;
        self.editors[active].update(ctx, &self.prefs.recent, session_modal, |ctx| {
            action = draw_tabs(
                ctx,
                &tabs,
                active,
                can_navigate,
                self.load.is_some(),
                self.recovery_error.as_deref(),
            );
        });
        self.capture_panels();
        if self.confirmation.is_some() {
            self.show_confirmation(ctx);
        } else if self.recovery_dialog.is_some() {
            self.show_recovery(ctx);
        } else if let Some(command) = self.editors[active].command.take() {
            self.run_command(command, ctx);
        } else if let Some(action) = action {
            match action {
                TabAction::Select(index) => self.switch(index, ctx),
                TabAction::Close(index) => self.request_tab_close(index, ctx),
                TabAction::Add => self.run_command(Open::Blank, ctx),
            }
        }
        self.sync_recovery(ctx);
    }
}

impl eframe::App for Session {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        tool_ribbon::SHELL_BG.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_frame(ctx);
    }
}

fn draw_tabs(
    ctx: &egui::Context,
    tabs: &[(String, Option<PathBuf>, bool)],
    active: usize,
    enabled: bool,
    opening: bool,
    recovery_error: Option<&str>,
) -> Option<TabAction> {
    let mut action = None;
    egui::TopBottomPanel::top("worksheet_tabs")
        .frame(
            Frame::new()
                .fill(MENU_BG)
                .inner_margin(egui::Margin::symmetric(8, 2)),
        )
        .show(ctx, |ui| {
            ui.add_enabled_ui(enabled, |ui| {
                egui::ScrollArea::horizontal()
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (index, (name, path, dirty)) in tabs.iter().enumerate() {
                                ui.push_id(index, |ui| {
                                    let name =
                                        if name == "Новый лист" && path.is_none() && tabs.len() > 1
                                        {
                                            format!("{name} {}", index + 1)
                                        } else {
                                            name.clone()
                                        };
                                    let label = if *dirty { format!("{name} *") } else { name };
                                    let response = ui.selectable_label(index == active, label);
                                    if response
                                        .on_hover_text(path.as_deref().map_or_else(
                                            || "Лист в памяти".into(),
                                            |path| path.display().to_string(),
                                        ))
                                        .clicked()
                                    {
                                        action = Some(TabAction::Select(index));
                                    }
                                    if ui.small_button("×").on_hover_text("Закрыть лист").clicked()
                                    {
                                        action = Some(TabAction::Close(index));
                                    }
                                    ui.separator();
                                });
                            }
                            if ui
                                .small_button("+")
                                .on_hover_text("Новый лист (Ctrl+N)")
                                .clicked()
                            {
                                action = Some(TabAction::Add);
                            }
                            if opening {
                                ui.spinner();
                                ui.label("Открывается лист…");
                            }
                            if let Some(error) = recovery_error {
                                ui.label("Ошибка автосохранения").on_hover_text(error);
                            }
                        });
                    });
            });
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{editing, formula_draft, Pos2};
    use std::time::Duration;

    fn scratch() -> PathBuf {
        std::env::temp_dir().join(format!("list-tabs-{}-{}", std::process::id(), next_id()))
    }

    #[test]
    fn restores_latest_tabs_after_ungraceful_process_exit() {
        const CHILD: &str = "LIST_RS_TEST_RECOVERY_CHILD";
        const TEST: &str =
            "desktop_session::tests::restores_latest_tabs_after_ungraceful_process_exit";
        let ctx = egui::Context::default();
        if let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) {
            let original = dir.join("Расчёт.xmcd");
            let mut session = Session::with_preferences(
                Workbench::new(&ctx, Some(original)).unwrap(),
                Some(dir.join("session.json")),
            );
            let document = &mut session.editors[0].document;
            let input = document
                .sheet
                .regions
                .iter()
                .position(|region| !region.imported && region.label == "x")
                .unwrap();
            document.update_input(input, Some(3.)).unwrap();
            let now = Instant::now();
            assert!(session
                .recovery
                .as_mut()
                .unwrap()
                .save_changed(&session.editors, now)
                .unwrap());
            assert!(session
                .recovery
                .as_ref()
                .unwrap()
                .discover()
                .unwrap()
                .files
                .is_empty());
            session.editors[0]
                .document
                .set_automatic_recalculation(false);
            session.editors[0]
                .document
                .update_input(input, Some(7.))
                .unwrap();
            session.run_command(Open::Blank, &ctx);
            session.editors[1]
                .document
                .insert(
                    Pos2::new(12., 25.),
                    editing::NewRegion::Text("Несохранённая заметка"),
                )
                .unwrap();
            assert!(session
                .recovery
                .as_mut()
                .unwrap()
                .save_changed(&session.editors, now + recovery::INTERVAL)
                .unwrap());
            std::process::exit(73);
        }

        let dir = scratch();
        std::fs::create_dir(&dir).unwrap();
        let original = dir.join("Расчёт.xmcd");
        let leaf = dir.join("const.xmcd");
        let (xml, _) = editing::insert_region(
            list_rs::BLANK,
            12.,
            15.,
            editing::NewRegion::Formula("a := 5"),
        )
        .unwrap();
        editing::write_copy(&leaf, &xml).unwrap();
        let (xml, _) = editing::insert_region(
            list_rs::BLANK,
            12.,
            15.,
            editing::NewRegion::Reference("const.xmcd"),
        )
        .unwrap();
        let (xml, _) =
            editing::insert_region(&xml, 12., 55., editing::NewRegion::Formula("x := 2")).unwrap();
        let (xml, _) =
            editing::insert_region(&xml, 12., 85., editing::NewRegion::Formula("x + a =")).unwrap();
        editing::write_copy(&original, &xml).unwrap();

        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, &dir)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        let settings = dir.join("session.json");
        let mut session =
            Session::with_preferences(Workbench::new(&ctx, None).unwrap(), Some(settings.clone()));
        assert_eq!(
            session.recovery_dialog.as_ref().unwrap().found.files.len(),
            2
        );
        let frame = |session: &mut Session, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(880., 600.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| session.update_frame(ctx),
            )
        };
        frame(&mut session, vec![]);
        let rendered = frame(&mut session, vec![]);
        let button = rendered
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Восстановить" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            frame(
                &mut session,
                vec![
                    egui::Event::PointerMoved(button),
                    egui::Event::PointerButton {
                        pos: button,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(session.recovery_dialog.is_none());
        let recovered = session
            .editors
            .iter_mut()
            .find(|editor| editor.document.path.as_deref() == Some(original.as_path()))
            .unwrap();
        assert!(recovered.document.unsaved);
        assert!(!recovered.document.automatic_recalculation);
        assert!(recovered.document.calculation_pending());
        assert!(recovered
            .document
            .input_overrides()
            .iter()
            .any(|(_, value)| *value == 7.));
        recovered.recalculate(crate::Recalculation::Full);
        assert!(recovered
            .document
            .sheet
            .regions
            .iter()
            .enumerate()
            .any(|(index, _)| { recovered.document.sheet.display(index).as_deref() == Ok("12") }));
        assert!(session
            .editors
            .iter()
            .any(|editor| editor.document.sheet.regions.iter().any(|region| {
                region.text.as_deref() == Some("Несохранённая заметка")
            })));
        assert_eq!(std::fs::read_to_string(&original).unwrap(), xml);
        assert!(session
            .recovery
            .as_ref()
            .unwrap()
            .discover()
            .unwrap()
            .files
            .is_empty());

        drop(session);
        let mut session =
            Session::with_preferences(Workbench::new(&ctx, None).unwrap(), Some(settings.clone()));
        let mut dialog = session.recovery_dialog.take().unwrap();
        assert_eq!(dialog.found.files.len(), 2);
        session.process_recovery(&mut dialog, false, &ctx);
        drop(dialog);
        session.remove_tab(session.active, &ctx);
        session.finish_recovery();
        drop(session);
        assert!(Recovery::new(dir.join("recovery"))
            .discover()
            .unwrap()
            .files
            .is_empty());
        std::fs::remove_dir(dir.join("recovery")).unwrap();
        std::fs::remove_file(settings).unwrap();
        std::fs::remove_file(original).unwrap();
        std::fs::remove_file(leaf).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn tab_controls_and_shortcuts_route_to_the_active_sheet() {
        let ctx = egui::Context::default();
        let mut session = Session::with_preferences(Workbench::new(&ctx, None).unwrap(), None);
        let mut time = 0.;
        let mut frame = |session: &mut Session, events, modifiers| {
            time += 0.25;
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(780., 560.),
                    )),
                    time: Some(time),
                    modifiers,
                    events,
                    ..Default::default()
                },
                |ctx| session.update_frame(ctx),
            )
        };
        frame(&mut session, vec![], Modifiers::NONE);
        let rendered = frame(&mut session, vec![], Modifiers::NONE);
        let add = rendered
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "+" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .last()
            .unwrap();
        for pressed in [true, false] {
            frame(
                &mut session,
                vec![
                    egui::Event::PointerMoved(add),
                    egui::Event::PointerButton {
                        pos: add,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                Modifiers::NONE,
            );
        }
        assert_eq!((session.editors.len(), session.active), (2, 1));
        for (key, expected) in [(Key::Tab, (2, 0)), (Key::W, (1, 0))] {
            for pressed in [true, false] {
                frame(
                    &mut session,
                    vec![egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::CTRL,
                    }],
                    Modifiers::CTRL,
                );
            }
            assert_eq!((session.editors.len(), session.active), expected);
        }
    }

    #[test]
    fn opening_second_sheet_keeps_draft_selection_and_both_histories() {
        let ctx = egui::Context::default();
        let mut session = Session::with_preferences(Workbench::new(&ctx, None).unwrap(), None);
        let first = &mut session.editors[0];
        let before = first.document.snapshot();
        let region = first
            .document
            .insert(Pos2::new(12., 20.), editing::NewRegion::Formula("x := 2"))
            .unwrap();
        first.record_undo(before);
        first.select(region);
        first.start_insert(formula_draft("x^2 =".into()));
        let focus_id = first.generation;
        session.run_command(Open::Blank, &ctx);
        assert!(session.confirmation.is_none());
        assert_eq!(session.active, 1);
        assert_ne!(session.editors[1].generation, focus_id);
        let second = &mut session.editors[1];
        let before = second.document.snapshot();
        second
            .document
            .insert(Pos2::new(12., 20.), editing::NewRegion::Text("Второй"))
            .unwrap();
        second.record_undo(before);
        second.undo();
        session.switch(0, &ctx);
        let first = &mut session.editors[0];
        assert_eq!(first.selected, Some(region));
        assert!(first.insertion.as_ref().unwrap().focus);
        assert_eq!(first.undo_stack.len(), 1);
        assert!(first.redo_stack.is_empty());
        assert_eq!(first.document.sheet.input_value(region), Some(2.));
        first.insertion = None;
        first.undo();
        assert!(first.document.sheet.regions.is_empty());
        session.switch(1, &ctx);
        assert!(session.editors[1].document.sheet.regions.is_empty());
        session.editors[1].redo();
        assert_eq!(
            session.editors[1].document.sheet.regions[0].text.as_deref(),
            Some("Второй")
        );
    }

    #[test]
    fn opens_file_once_and_persists_recent_paths_and_panels() {
        let ctx = egui::Context::default();
        let dir = scratch();
        std::fs::create_dir(&dir).unwrap();
        let sheet = dir.join("Пример.xmcd");
        editing::write_copy(&sheet, list_rs::BLANK).unwrap();
        let settings = dir.join("session.json");
        let mut session =
            Session::with_preferences(Workbench::new(&ctx, None).unwrap(), Some(settings.clone()));
        session.open_file(sheet.clone(), &ctx);
        for _ in 0..200 {
            session.poll_open(&ctx);
            if session.load.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(session.editors.len(), 2);
        assert_eq!(session.active, 1);
        session.editors[1].show_grid = true;
        session.editors[1].show_toolbar = false;
        session.editors[1].show_format_bar = false;
        session.editors[1].palette_tab = PaletteTab::Matrix;
        let layout = desktop_panels::Layout::from_json(
            &parse_json(r#"{"debug":"bottom","symbols":"floating","modifiers":"hidden_bottom","controls":"top","resources":"hidden"}"#).unwrap(),
            desktop_panels::Layout::default(),
        );
        session.editors[1].additional_panels = layout;
        session.switch(0, &ctx);
        assert!(session.editors[0].additional_panels == layout);
        assert!(session.editors[0].show_grid);
        assert!(!session.editors[0].show_toolbar);
        assert!(!session.editors[0].show_format_bar);
        session.open_file(dir.join(".").join("Пример.xmcd"), &ctx);
        assert_eq!(session.active, 1);
        assert_eq!(session.editors.len(), 2);
        assert_eq!(session.prefs.recent.len(), 1);

        let fresh =
            Session::with_preferences(Workbench::new(&ctx, None).unwrap(), Some(settings.clone()));
        assert!(fresh.editors[0].show_grid);
        assert!(!fresh.editors[0].show_toolbar);
        assert!(!fresh.editors[0].show_format_bar);
        assert_eq!(fresh.editors[0].palette_tab, PaletteTab::Matrix);
        assert!(fresh.editors[0].additional_panels == layout);
        assert!(same_path(&fresh.prefs.recent[0], &sheet));
        std::fs::remove_file(settings).unwrap();
        std::fs::remove_file(sheet).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn closing_a_dirty_background_sheet_or_exiting_prompts_without_removing_tabs() {
        let ctx = egui::Context::default();
        let mut session = Session::with_preferences(Workbench::new(&ctx, None).unwrap(), None);
        session.editors[0].start_insert(formula_draft("x := 2".into()));
        session.run_command(Open::Blank, &ctx);
        session.request_tab_close(0, &ctx);
        assert_eq!(session.editors.len(), 2);
        assert_eq!(session.active, 0);
        assert!(matches!(session.confirmation, Some(Confirmation::Tab)));
        let frame = |session: &mut Session, events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| session.show_confirmation(ctx),
            )
        };
        frame(&mut session, vec![]);
        frame(
            &mut session,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(session.confirmation.is_none());
        assert!(session.editors[0].insertion.is_some());
        session.switch(1, &ctx);
        session.request_exit(0, &ctx);
        assert_eq!(session.active, 0);
        assert!(matches!(session.confirmation, Some(Confirmation::Exit)));
        assert!(!session.allow_exit);
    }
}
