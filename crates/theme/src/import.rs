//! Copying the Vendor App's and JLD's Themes into our own library (ADR 0007).
//!
//! The source folders are only read. An import is planned first
//! ([`Library::plan_import`]), so the space it needs is known before anything
//! is written, then carried out ([`Library::import`]). Every file is written
//! under a temporary name and renamed, and a Theme file is written after its
//! media, so an interrupted run leaves whole Themes only and can be run again.
//! `imported.json` notes what was taken, so a later run adds only what is new
//! and brings back nothing the user deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use crate::parse::theme_from_value;
use crate::{file_number, Library, PICTURE_EXTENSIONS, VIDEO_EXTENSIONS};

/// What was taken from the vendor folders, in the library's root.
const NOTES: &str = "imported.json";

/// The ending of a file still being copied.
const TEMPORARY: &str = ".importing";

#[derive(Debug)]
pub enum ImportError {
    /// The library is inside one of the folders to import from.
    Inside(PathBuf),
    /// The library cannot be read or written. Themes already copied stay.
    Library(PathBuf, io::Error),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inside(path) => write!(
                f,
                "the library {} is inside a vendor folder, which is only read",
                path.display()
            ),
            Self::Library(path, err) => write!(
                f,
                "the import stopped at {}: {err}. What was copied so far is kept; \
                 run it again to copy the rest",
                path.display()
            ),
        }
    }
}

impl std::error::Error for ImportError {}

/// One file to copy, to a path relative to the library.
#[derive(Clone, Debug)]
struct Copy {
    from: PathBuf,
    to: String,
    bytes: u64,
}

/// One source Theme: what to write, and what to note about it.
#[derive(Debug)]
struct Planned {
    /// The id it has where it comes from, and a hash of its content there.
    source: (String, String),
    /// The id it has in the library.
    id: String,
    copies: Vec<Copy>,
    /// The Theme file to write, unless the library has it already.
    write: Option<(String, String)>,
    /// Noted as taken. Not set while a card picture is missing, so a later
    /// run looks for it again.
    note: bool,
}

/// What an import would do.
#[derive(Debug)]
pub struct ImportPlan {
    themes: Vec<Planned>,
    ids: BTreeMap<(usize, String), String>,
    /// Vendor files that are missing or unreadable.
    pub problems: Vec<String>,
}

impl ImportPlan {
    /// The bytes of the media files to copy, each counted once.
    fn media_bytes(&self) -> u64 {
        let files: BTreeMap<&str, u64> = self
            .themes
            .iter()
            .flat_map(|theme| &theme.copies)
            .map(|copy| (copy.to.as_str(), copy.bytes))
            .collect();
        files.values().sum()
    }

    /// The bytes of the Theme files to write.
    pub fn theme_bytes(&self) -> u64 {
        self.themes
            .iter()
            .filter_map(|theme| theme.write.as_ref())
            .map(|(_, text)| text.len() as u64)
            .sum()
    }

    /// The disk space the import needs.
    pub fn bytes_needed(&self) -> u64 {
        self.media_bytes() + self.theme_bytes()
    }

    /// How many Themes it would add.
    pub fn themes(&self) -> usize {
        self.themes.iter().filter(|t| t.write.is_some()).count()
    }

    /// The id the Theme `id` of the source folder at `source` has in the
    /// library, unless it could not be taken.
    pub fn id_of(&self, source: usize, id: &str) -> Option<&str> {
        self.ids.get(&(source, id.to_owned())).map(String::as_str)
    }
}

/// What an import did.
#[derive(Debug, Default)]
pub struct Imported {
    /// Themes added.
    pub themes: usize,
    /// Media files copied.
    pub files: usize,
    pub bytes: u64,
    pub problems: Vec<String>,
}

#[derive(Default)]
struct Notes {
    /// (id, hash) where it came from → id in the library.
    taken: BTreeMap<(String, String), String>,
    /// A run has reached its end.
    finished: bool,
}

impl Library {
    /// Plans the import of the Themes and media of `sources`, folders laid out
    /// as the Vendor App's. A source without a `themes` folder has nothing.
    /// Nothing is written.
    pub fn plan_import(&self, sources: &[PathBuf]) -> Result<ImportPlan, ImportError> {
        let root = absolute(self.root());
        if sources.iter().any(|s| root.starts_with(absolute(s))) {
            return Err(ImportError::Inside(self.root().to_owned()));
        }
        let mut planner = Planner::new(self)?;
        for (index, source) in sources.iter().enumerate() {
            for file in theme_files(source) {
                planner.plan(index, source, &file)?;
            }
        }
        Ok(planner.done)
    }

    /// Copies what `plan` lists. A vendor file that can no longer be read is
    /// reported; a write that fails stops the import.
    pub fn import(&self, plan: ImportPlan) -> Result<Imported, ImportError> {
        let failed = |path: &Path| {
            let path = path.to_owned();
            move |err| ImportError::Library(path, err)
        };
        let mut done = Imported {
            problems: plan.problems,
            ..Imported::default()
        };
        let themes = self.root().join("themes");
        fs::create_dir_all(&themes).map_err(failed(&themes))?;
        let mut notes = self.notes();
        'themes: for planned in plan.themes {
            for copy in &planned.copies {
                let to = self.media_path(&copy.to);
                if to.is_file() {
                    continue;
                }
                if let Err(why) = fs::File::open(&copy.from) {
                    done.problems
                        .push(format!("cannot read {}: {why}", copy.from.display()));
                    continue 'themes;
                }
                copy_whole(&copy.from, &to).map_err(failed(&to))?;
                done.files += 1;
                done.bytes += copy.bytes;
            }
            if let Some((name, text)) = &planned.write {
                let to = themes.join(name);
                write_whole(&to, text.as_bytes()).map_err(failed(&to))?;
                done.themes += 1;
                done.bytes += text.len() as u64;
            }
            if planned.note {
                notes.taken.insert(planned.source, planned.id);
                self.save_notes(&notes)?;
            }
        }
        notes.finished = true;
        self.save_notes(&notes)?;
        Ok(done)
    }

    /// Whether an import has run to its end.
    pub fn import_finished(&self) -> bool {
        self.notes().finished
    }

    fn notes(&self) -> Notes {
        let read = fs::read_to_string(self.root().join(NOTES))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let Some(value) = read else {
            return Notes::default();
        };
        let text = |v: &Value| v.as_str().map(str::to_owned);
        Notes {
            finished: value["finished"].as_bool().unwrap_or(false),
            taken: value["themes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| Some(((text(&t["from"])?, text(&t["hash"])?), text(&t["id"])?)))
                .collect(),
        }
    }

    fn save_notes(&self, notes: &Notes) -> Result<(), ImportError> {
        let themes: Vec<Value> = notes
            .taken
            .iter()
            .map(|((from, hash), id)| json!({ "from": from, "hash": hash, "id": id }))
            .collect();
        let value = json!({ "finished": notes.finished, "themes": themes });
        let path = self.root().join(NOTES);
        write_whole(&path, format!("{value:#}").as_bytes())
            .map_err(|err| ImportError::Library(path, err))
    }
}

/// The plan being built, and what the library has or will have.
struct Planner<'a> {
    library: &'a Library,
    taken: BTreeMap<(String, String), String>,
    /// Themes by id, and the file names in use (lower case).
    themes: BTreeMap<String, Value>,
    names: BTreeSet<String>,
    /// Media by lower-case relative path: where its bytes are now.
    media: BTreeMap<String, (String, PathBuf, u64)>,
    done: ImportPlan,
}

impl<'a> Planner<'a> {
    fn new(library: &'a Library) -> Result<Self, ImportError> {
        let mut planner = Self {
            library,
            taken: library.notes().taken,
            themes: BTreeMap::new(),
            names: BTreeSet::new(),
            media: BTreeMap::new(),
            done: ImportPlan {
                themes: Vec::new(),
                ids: BTreeMap::new(),
                problems: Vec::new(),
            },
        };
        for file in theme_files(library.root()) {
            planner.names.insert(lower_name(&file));
            if let Ok(value) = read_value(&file) {
                if let Some(id) = value["id"].as_str() {
                    planner.themes.insert(id.to_owned(), value);
                }
            }
        }
        let mut dirs = vec![library.root().join("media")];
        while let Some(dir) = dirs.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                Err(err) => return Err(ImportError::Library(dir, err)),
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else if !lower_name(&path).ends_with(TEMPORARY) {
                    let relative = path.strip_prefix(library.root()).unwrap_or(&path);
                    let relative = relative.to_string_lossy().replace('\\', "/");
                    let bytes = entry.metadata().map_or(0, |m| m.len());
                    planner
                        .media
                        .insert(relative.to_lowercase(), (relative, path, bytes));
                }
            }
        }
        Ok(planner)
    }

    fn plan(&mut self, index: usize, source: &Path, file: &Path) -> Result<(), ImportError> {
        let value = read_value(file).and_then(|value| {
            theme_from_value(&value).map_err(|e| e.to_string())?;
            Ok(value)
        });
        let mut value = match value {
            Ok(value) => value,
            Err(why) => {
                self.done
                    .problems
                    .push(format!("skipped {}: {why}", file.display()));
                return Ok(());
            }
        };
        let id = value["id"].as_str().unwrap_or_default().to_owned();
        let key = (id.clone(), hash(value.to_string().as_bytes()));
        if let Some(known) = self.taken.get(&key) {
            self.done.ids.insert((index, id), known.clone());
            return Ok(());
        }

        let preview = value["preView"].as_str().map(str::to_owned);
        let mut referred = BTreeSet::new();
        media_references(&value, &mut referred);
        let (mut copies, mut moved, mut note) = (Vec::new(), BTreeMap::new(), true);
        // Kept apart until the whole Theme can be taken.
        let mut added = Vec::new();
        for reference in &referred {
            let is_preview = preview.as_deref() == Some(reference.as_str());
            let relative = reference.replace('\\', "/");
            let relative = relative.trim_start_matches('/');
            let from = source.join(relative);
            let found = (safe(relative) && shown(relative) && inside(source, &from))
                .then(|| fs::metadata(&from).ok())
                .flatten()
                .filter(|m| m.is_file());
            let Some(found) = found else {
                let why = format!(
                    "{}: {} is not a picture or video in {}",
                    file.display(),
                    reference,
                    source.display()
                );
                self.done.problems.push(why);
                if is_preview {
                    note = false;
                    continue;
                }
                for name in added {
                    self.media.remove(&name);
                }
                return Ok(());
            };
            // A card picture is rewritten in place when its Theme is saved,
            // so it is never shared under another name.
            let shared = (!is_preview)
                .then(|| self.same_bytes(&from, found.len()))
                .flatten();
            let to = match shared {
                Some(to) => to,
                None => self.free_path(relative, &from, found.len()),
            };
            let lower = to.to_lowercase();
            match self.media.get(&lower) {
                // Planned by an earlier Theme: this one needs the copy too.
                Some((_, at, bytes)) if !self.library.media_path(&to).is_file() => {
                    copies.push(Copy {
                        from: at.clone(),
                        to: to.clone(),
                        bytes: *bytes,
                    });
                }
                Some(_) => {}
                None => {
                    copies.push(Copy {
                        from: from.clone(),
                        to: to.clone(),
                        bytes: found.len(),
                    });
                    self.media
                        .insert(lower.clone(), (to.clone(), from, found.len()));
                    added.push(lower);
                }
            }
            if to != relative {
                moved.insert(reference.clone(), to);
            }
        }
        rewrite(&mut value, &moved);

        // Its own id, unless the library has another Theme of that id.
        let mut id_here = id.clone();
        let mut present = false;
        for n in 2.. {
            value["id"] = Value::from(id_here.clone());
            match self.themes.get(&id_here) {
                None => break,
                Some(there) if *there == value => {
                    present = true;
                    break;
                }
                Some(_) => id_here = format!("{id}_{n}"),
            }
        }
        let write = (!present).then(|| {
            let name = self.free_name(file);
            self.names.insert(name.to_lowercase());
            self.themes.insert(id_here.clone(), value.clone());
            let text = serde_json::to_string_pretty(&value).expect("a Value serializes");
            (name, text)
        });
        self.done.ids.insert((index, id), id_here.clone());
        self.taken.insert(key.clone(), id_here.clone());
        self.done.themes.push(Planned {
            source: key,
            id: id_here,
            copies,
            write,
            note,
        });
        Ok(())
    }

    /// The library path of a media file with the bytes of `from`.
    fn same_bytes(&self, from: &Path, bytes: u64) -> Option<String> {
        self.media
            .values()
            .filter(|(_, _, size)| *size == bytes)
            .find(|(_, at, _)| same_content(at, from))
            .map(|(relative, _, _)| relative.clone())
    }

    /// `relative`, or `name-2`, `name-3`, ... when another file has it.
    fn free_path(&self, relative: &str, from: &Path, bytes: u64) -> String {
        let (stem, ending) = match relative.rsplit_once('.') {
            Some((stem, ending)) => (stem, format!(".{ending}")),
            None => (relative, String::new()),
        };
        std::iter::once(relative.to_owned())
            .chain((2..).map(|n| format!("{stem}-{n}{ending}")))
            .find(|name| match self.media.get(&name.to_lowercase()) {
                Some((_, at, size)) => *size == bytes && same_content(at, from),
                None => true,
            })
            .expect("an unbounded range has a free name")
    }

    fn free_name(&self, file: &Path) -> String {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let stem = name.strip_suffix(".json").unwrap_or(&name);
        std::iter::once(name.to_string())
            .chain((2..).map(|n| format!("{stem}-{n}.json")))
            .find(|name| !self.names.contains(&name.to_lowercase()))
            .expect("an unbounded range has a free name")
    }
}

/// The `themes\*.json` of a folder, in the order the player lists them.
fn theme_files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<(u32, PathBuf)> = fs::read_dir(root.join("themes"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| (file_number(&path), path))
        .collect();
    files.sort();
    files.into_iter().map(|(_, path)| path).collect()
}

/// A Theme file's JSON as written, its Items in their own order.
fn read_value(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

/// Whether a string names a file under `media`, as `media/video/a.mp4` or
/// JLD's `media\image\a.jpg`.
fn is_media(text: &str) -> bool {
    let text = text.trim_start_matches(['/', '\\']).as_bytes();
    let named = text.len() > 6
        && text[..5].eq_ignore_ascii_case(b"media")
        && matches!(text[5], b'/' | b'\\');
    named
        && Path::new(&String::from_utf8_lossy(text).into_owned())
            .extension()
            .is_some()
}

/// Whether a Theme can show the file. The tray app imports as administrator,
/// so it copies nothing else a vendor file may name.
fn shown(relative: &str) -> bool {
    let ending = Path::new(relative).extension().and_then(|e| e.to_str());
    ending.is_some_and(|ending| {
        PICTURE_EXTENSIONS
            .iter()
            .chain(VIDEO_EXTENSIONS)
            .any(|known| ending.eq_ignore_ascii_case(known))
    })
}

/// Only plain names, so no reference reaches outside its folder.
fn safe(relative: &str) -> bool {
    Path::new(relative)
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
        && !relative.contains(':')
}

/// Whether `file` is in `folder` once links are followed. A link in a vendor
/// folder must not make the import, run as administrator, read elsewhere.
fn inside(folder: &Path, file: &Path) -> bool {
    match (fs::canonicalize(folder), fs::canonicalize(file)) {
        (Ok(folder), Ok(file)) => file.starts_with(folder),
        _ => false,
    }
}

fn media_references(value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::String(text) if is_media(text) => {
            found.insert(text.clone());
        }
        Value::Array(list) => list.iter().for_each(|v| media_references(v, found)),
        Value::Object(map) => map.values().for_each(|v| media_references(v, found)),
        _ => {}
    }
}

fn rewrite(value: &mut Value, moved: &BTreeMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(to) = moved.get(text) {
                *text = to.clone();
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| rewrite(v, moved)),
        Value::Object(map) => map.values_mut().for_each(|v| rewrite(v, moved)),
        _ => {}
    }
}

/// FNV-1a: it is kept in a file, so it must not change between builds.
fn hash(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn same_content(a: &Path, b: &Path) -> bool {
    fn open(path: &Path) -> Option<io::BufReader<fs::File>> {
        Some(io::BufReader::with_capacity(
            1 << 16,
            fs::File::open(path).ok()?,
        ))
    }
    let (Some(mut a), Some(mut b)) = (open(a), open(b)) else {
        return false;
    };
    let (mut left, mut right) = ([0u8; 1 << 14], [0u8; 1 << 14]);
    loop {
        let Ok(n) = a.read(&mut left) else {
            return false;
        };
        if n == 0 {
            return matches!(b.read(&mut right), Ok(0));
        }
        if b.read_exact(&mut right[..n]).is_err() || left[..n] != right[..n] {
            return false;
        }
    }
}

fn absolute(path: &Path) -> PathBuf {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    PathBuf::from(full.to_string_lossy().to_lowercase())
}

fn temporary(to: &Path) -> PathBuf {
    let mut name = to.as_os_str().to_owned();
    name.push(TEMPORARY);
    PathBuf::from(name)
}

/// Writes through a temporary file renamed into place, which is removed when
/// either step fails.
fn put_whole(to: &Path, write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = temporary(to);
    let written = write(&temp).and_then(|()| fs::rename(&temp, to));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

fn copy_whole(from: &Path, to: &Path) -> io::Result<()> {
    put_whole(to, |temp| fs::copy(from, temp).map(drop))
}

fn write_whole(to: &Path, bytes: &[u8]) -> io::Result<()> {
    put_whole(to, |temp| fs::write(temp, bytes))
}
