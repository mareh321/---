use super::next_id;
use crate::{Calc, SheetSnapshot, Workbench, Worksheet};
use list_rs::mcp_json::{parse_json, Json};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) const INTERVAL: Duration = Duration::from_secs(5);
const HEADER_LIMIT: u64 = 16 * 1024 * 1024;
const LOCK: &str = "session.lock";

struct Run {
    dir: PathBuf,
    _lock: File,
}

impl Run {
    fn create(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let dir = root.join(format!(
            "run-{}-{}-{}",
            std::process::id(),
            time.as_nanos(),
            next_id()
        ));
        fs::create_dir(&dir)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join(LOCK))?;
        file.try_lock().map_err(io::Error::from)?;
        Ok(Self { dir, _lock: file })
    }

    fn remove_if_empty(self) {
        let empty = fs::read_dir(&self.dir).ok().is_some_and(|entries| {
            entries
                .into_iter()
                .all(|entry| entry.is_ok_and(|entry| entry.file_name() == LOCK))
        });
        if empty {
            let dir = self.dir;
            drop(self._lock);
            let _ = fs::remove_file(dir.join(LOCK));
            let _ = fs::remove_dir(dir);
        }
    }

    fn backup(&self, id: u64) -> PathBuf {
        self.dir.join(format!("tab-{id}.recovery"))
    }
}

fn backup_path(entry: fs::DirEntry) -> Option<PathBuf> {
    let path = entry.path();
    (entry.file_type().is_ok_and(|kind| kind.is_file())
        && path.extension().is_some_and(|ext| ext == "recovery"))
    .then_some(path)
}

pub(super) struct Recovery {
    root: PathBuf,
    run: Option<Run>,
    written: HashMap<u64, u64>,
    next: Instant,
}

impl Recovery {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            run: None,
            written: HashMap::new(),
            next: Instant::now(),
        }
    }

    fn run(&mut self) -> io::Result<&Run> {
        if self.run.is_none() {
            self.run = Some(Run::create(&self.root)?);
        }
        Ok(self.run.as_ref().unwrap())
    }

    pub(super) fn save_changed(&mut self, editors: &[Workbench], now: Instant) -> Calc<bool> {
        // Clean snapshots are removed at once, including after saving a copy or undoing.
        let mut failure = None;
        let mut wrote = false;
        for editor in editors.iter().filter(|editor| !editor.document.unsaved) {
            if let Err(error) = self.forget(editor.recovery_id) {
                failure.get_or_insert(error);
            }
        }
        if now >= self.next {
            self.next = now + INTERVAL;
            for editor in editors.iter().filter(|editor| editor.document.unsaved) {
                let id = editor.recovery_id;
                let revision = editor.document.recovery_revision;
                if self.written.get(&id) == Some(&revision) {
                    continue;
                }
                let saved = self
                    .run()
                    .map_err(|error| error.to_string())
                    .and_then(|run| write_backup(&run.backup(id), &editor.document));
                match saved {
                    Ok(()) => {
                        self.written.insert(id, revision);
                        wrote = true;
                    }
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
        }
        if self.written.is_empty() {
            if let Some(run) = self.run.take() {
                run.remove_if_empty();
            }
        }
        failure.map_or(Ok(wrote), Err)
    }

    pub(super) fn forget(&mut self, id: u64) -> Calc<()> {
        if self.written.contains_key(&id) {
            if let Some(run) = &self.run {
                match fs::remove_file(run.backup(id)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            self.written.remove(&id);
        }
        Ok(())
    }

    pub(super) fn finish(&mut self) {
        let ids: Vec<_> = self.written.keys().copied().collect();
        for id in ids {
            let _ = self.forget(id);
        }
        if let Some(run) = self.run.take() {
            run.remove_if_empty();
        }
    }

    pub(super) fn discover(&self) -> Calc<Found> {
        let mut found = Found::default();
        let dirs = match fs::read_dir(&self.root) {
            Ok(dirs) => dirs,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
            Err(error) => return Err(error.to_string()),
        };
        for dir in dirs.flatten() {
            if !dir.file_name().to_string_lossy().starts_with("run-")
                || !dir.file_type().is_ok_and(|kind| kind.is_dir())
            {
                continue;
            }
            let dir = dir.path();
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            if entries.flatten().find_map(backup_path).is_none() {
                continue;
            }
            let Ok(lock) = OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join(LOCK))
            else {
                continue;
            };
            if lock.try_lock().is_err() {
                continue;
            }
            // A process may have written a new tab between the first scan
            // and exiting. Enumerate again after acquiring the session lock.
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for path in entries.flatten().filter_map(backup_path) {
                let title = File::open(&path)
                    .ok()
                    .and_then(|file| {
                        let header = header(&mut BufReader::new(file)).ok()?;
                        let name = header.get("name")?.as_str()?;
                        let origin = header.get("source").and_then(Json::as_str);
                        Some(match origin {
                            Some(path) => format!("{name} · {path}"),
                            None => name.to_owned(),
                        })
                    })
                    .unwrap_or_else(|| "Копия с повреждёнными сведениями о листе".into());
                found.files.push(Backup {
                    path,
                    title,
                    checked: true,
                });
            }
            found.runs.push(Run { dir, _lock: lock });
        }
        found.files.sort_by(|first, second| {
            first
                .title
                .cmp(&second.title)
                .then(first.path.cmp(&second.path))
        });
        Ok(found)
    }

    pub(super) fn adopt(&mut self, backup: &Backup, editor: &Workbench) -> Calc<()> {
        let destination = self
            .run()
            .map_err(|error| error.to_string())?
            .backup(editor.recovery_id);
        // Both paths are under the same recovery directory. The old copy is
        // consumed only by atomically moving it into the active session.
        fs::rename(&backup.path, destination).map_err(|error| error.to_string())?;
        self.written
            .insert(editor.recovery_id, editor.document.recovery_revision);
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Found {
    pub files: Vec<Backup>,
    runs: Vec<Run>,
}

impl Drop for Found {
    fn drop(&mut self) {
        for run in self.runs.drain(..) {
            run.remove_if_empty();
        }
    }
}

pub(super) struct Backup {
    path: PathBuf,
    pub title: String,
    pub checked: bool,
}

impl Backup {
    pub(super) fn read(&self) -> Calc<Worksheet> {
        let open = || {
            let file = File::open(&self.path).map_err(|error| error.to_string())?;
            let mut reader = BufReader::new(file);
            let header = header(&mut reader)?;
            let name = header
                .get("name")
                .and_then(Json::as_str)
                .ok_or("отсутствует название листа")?;
            let source = match header.get("source") {
                Some(Json::Null) => None,
                Some(Json::Str(path)) if Path::new(path).is_absolute() => Some(PathBuf::from(path)),
                _ => return Err("некорректный путь к исходному листу".into()),
            };
            let overrides = header
                .get("inputs")
                .and_then(Json::as_array)
                .ok_or("отсутствуют входы")?;
            let overrides = overrides
                .iter()
                .map(|input| {
                    let [id, value] = input.as_array().ok_or("неверный вход")? else {
                        return Err("неверный вход");
                    };
                    Ok((
                        id.as_str().ok_or("неверный ID входа")?.to_owned(),
                        value
                            .as_f64()
                            .filter(|n| n.is_finite())
                            .ok_or("неверное значение входа")?,
                    ))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut xml = String::new();
            reader
                .read_to_string(&mut xml)
                .map_err(|error| error.to_string())?;
            Worksheet::from_snapshot(
                SheetSnapshot {
                    xml,
                    overrides,
                    automatic_recalculation: header
                        .get("automatic-recalculation")
                        .and_then(Json::as_bool),
                    unsaved: true,
                    formula_changed: header
                        .get("changed")
                        .and_then(Json::as_bool)
                        .unwrap_or(true),
                },
                name.to_owned(),
                source,
            )
        };
        open().map_err(|error| format!("{} · {error}", self.title))
    }

    pub(super) fn remove(&self) -> Calc<()> {
        fs::remove_file(&self.path).map_err(|error| format!("{} · {error}", self.title))
    }
}

fn header(reader: &mut impl BufRead) -> Calc<Json> {
    let mut line = String::new();
    reader
        .take(HEADER_LIMIT + 1)
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    if line.len() as u64 > HEADER_LIMIT || !line.ends_with('\n') {
        return Err("неверный заголовок копии".into());
    }
    let json = parse_json(&line)?;
    if json.get("version").and_then(Json::as_usize) != Some(1) {
        return Err("неизвестный формат копии восстановления".into());
    }
    Ok(json)
}

fn write_backup(path: &Path, sheet: &Worksheet) -> Calc<()> {
    let source = match &sheet.path {
        Some(path) => {
            let absolute = std::path::absolute(path).map_err(|error| error.to_string())?;
            Json::s(absolute.to_str().ok_or("путь источника нельзя сохранить")?)
        }
        None => Json::Null,
    };
    let inputs = sheet
        .input_overrides()
        .into_iter()
        .map(|(id, value)| Json::arr(vec![Json::s(id), Json::f(value)]))
        .collect();
    let header = Json::obj(vec![
        ("version", Json::i(1)),
        ("name", Json::s(&sheet.name)),
        ("source", source),
        ("inputs", Json::arr(inputs)),
        (
            "automatic-recalculation",
            Json::Bool(sheet.automatic_recalculation),
        ),
        ("changed", Json::Bool(sheet.formula_changed)),
    ])
    .to_json_string();
    if header.len() as u64 >= HEADER_LIMIT {
        return Err("слишком много входов для копии восстановления".into());
    }

    let temp = path.with_extension(format!("{}.tmp", next_id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|error| error.to_string())?;
    let result = file
        .write_all(header.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.write_all(sheet.xml.as_bytes()))
        .and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.map_err(|error| error.to_string())
}
