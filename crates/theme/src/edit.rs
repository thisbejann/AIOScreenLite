//! Editing a Theme file without losing what this crate does not model.
//!
//! A [`ThemeDocument`] keeps the file as JSON and changes only the fields an
//! edit touches, so Item types and options the parser ignores survive a save.
//! The [`Theme`] model is re-derived from that JSON after every edit.
//!
//! Vendor originals are never written: the first save of a Theme without our
//! marker makes an Edited Copy beside it (see [`ThemeDocument::save`]). A
//! Theme with the marker (a copy, or a blank one from
//! [`Library::create_theme`]) saves in place, and its file name follows its
//! name.

use std::collections::hash_map::RandomState;
use std::fmt;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

mod arrange;
mod items;

pub use items::{NewItem, Property, SourceGroup, Toward, SOURCES};

use crate::parse::theme_from_value;
use crate::{file_number, parse_theme, Library, Theme, ThemeError, Widget};

/// The name of a blank Theme; "New Theme 2", ... once it is taken.
const NEW_THEME: &str = "New Theme";

/// Longer names would not fit a Windows file name.
const MAX_LABEL: usize = 100;

#[derive(Debug)]
pub enum EditError {
    /// A file or folder cannot be read or written.
    Io(PathBuf, io::Error),
    /// The file is not a Theme.
    Theme(ThemeError),
    /// No Item has that id, or an id ending in it.
    NoSuchItem(String),
    /// Several Items have an id ending in the query.
    Ambiguous { query: String, matches: Vec<String> },
    /// The Item keeps no position of its own, such as a group of Items.
    NotMovable(String),
    /// A position that is not a finite number.
    BadPosition,
    /// A data source the player does not read (docs/sensors.md).
    UnknownSource(String),
    /// A property value or a Theme name out of bounds.
    BadValue(String),
    /// The property does not belong to this type of Item.
    NotApplicable {
        id: String,
        item_type: String,
        property: &'static str,
    },
    /// A group cannot be copied.
    IsGroup(String),
    /// A group still holding Items cannot be removed.
    GroupNotEmpty(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, err) => write!(f, "{}: {err}", path.display()),
            Self::Theme(err) => err.fmt(f),
            Self::NoSuchItem(query) => write!(f, "no such Item \"{query}\""),
            Self::Ambiguous { query, matches } => {
                write!(f, "Item \"{query}\" is ambiguous: {}", matches.join(", "))
            }
            Self::NotMovable(id) => write!(f, "Item {id} has no position to move"),
            Self::BadPosition => write!(f, "a position must be a finite number"),
            Self::UnknownSource(source) => write!(
                f,
                "data source \"{source}\" is not one the player reads: {}",
                SOURCES
                    .iter()
                    .map(|(_, name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::BadValue(why) => f.write_str(why),
            Self::NotApplicable {
                id,
                item_type,
                property,
            } => write!(f, "Item {id} is a {item_type} Item and has no {property}"),
            Self::IsGroup(id) => write!(f, "Item {id} is a group and cannot be copied"),
            Self::GroupNotEmpty(id) => {
                write!(
                    f,
                    "Item {id} is a group with Items in it; remove them first"
                )
            }
        }
    }
}

impl std::error::Error for EditError {}

impl From<ThemeError> for EditError {
    fn from(err: ThemeError) -> Self {
        Self::Theme(err)
    }
}

/// What a [`ThemeDocument::save`] wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub path: PathBuf,
    pub label: String,
    /// The save made a new Edited Copy, rather than replacing the file.
    pub copied: bool,
}

/// A Theme file open for editing, with undo and redo.
#[derive(Debug)]
pub struct ThemeDocument {
    path: PathBuf,
    json: Value,
    theme: Theme,
    undo: Vec<Value>,
    redo: Vec<Value>,
    /// The label as the file has it: a different one is a rename.
    disk_label: String,
}

impl ThemeDocument {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, EditError> {
        let path = path.into();
        let text = fs::read_to_string(&path).map_err(|err| EditError::Io(path.clone(), err))?;
        let json: Value =
            serde_json::from_str(&text).map_err(|err| ThemeError::Invalid(err.to_string()))?;
        let theme = theme_from_value(&json)?;
        Ok(Self {
            disk_label: theme.label.clone(),
            path,
            json,
            theme,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    /// The file the next [`save`](Self::save) replaces, or copies from.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// The name the file has, which a rename not yet saved does not change.
    pub fn saved_label(&self) -> &str {
        &self.disk_label
    }

    pub fn json(&self) -> &Value {
        &self.json
    }

    /// The document as the Vendor App's files are laid out: indented by 2.
    pub fn to_json_string(&self) -> String {
        serde_json::to_string_pretty(&self.json).expect("a Value always serializes")
    }

    /// Whether this Theme is one of ours (it has the `aioscreenlite`
    /// marker), which saves in place. A Vendor original is not.
    pub fn is_ours(&self) -> bool {
        self.json["aioscreenlite"].is_object()
    }

    /// Renames the Theme, an edit like any other: the next
    /// [`save`](Self::save) writes it, and moves the file to match. Spaces
    /// around the name are dropped. A name another Theme in the folder has,
    /// ignoring case, is refused; for a Vendor original that includes its own
    /// file, which keeps its name beside the Edited Copy.
    pub fn rename(&mut self, label: &str) -> Result<(), EditError> {
        let label = label.trim();
        if label == self.theme.label {
            return Ok(());
        }
        if label.is_empty() {
            return Err(EditError::BadValue("a Theme needs a name".into()));
        }
        // UTF-16 units, as Windows counts a path.
        if label.encode_utf16().count() > MAX_LABEL {
            return Err(EditError::BadValue(format!(
                "a Theme's name is at most {MAX_LABEL} characters"
            )));
        }
        // Going back to the saved name is always allowed.
        if label != self.disk_label {
            let own = self.is_ours().then_some(self.path.as_path());
            if Folder::scan(self.folder(), own)?.has(label) {
                return Err(EditError::BadValue(format!(
                    "there is already a Theme called \"{label}\""
                )));
            }
        }
        let mut json = self.json.clone();
        set_text(&mut json, "label", label);
        self.replace_json(json)
    }

    fn folder(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// The Item with this id, or the one id ending in `query` (`st02` for
    /// `1796861900002_st02`). An exact id always wins.
    pub fn item(&self, query: &str) -> Result<&Widget, EditError> {
        if query.is_empty() {
            return Err(EditError::NoSuchItem(query.to_owned()));
        }
        let items = || self.theme.widgets.iter().filter(|w| !w.id.is_empty());
        if let Some(exact) = items().find(|w| w.id == query) {
            return Ok(exact);
        }
        let mut hits: Vec<&Widget> = items().filter(|w| w.id.ends_with(query)).collect();
        match hits.len() {
            0 => Err(EditError::NoSuchItem(query.to_owned())),
            1 => Ok(hits.remove(0)),
            _ => Err(EditError::Ambiguous {
                query: query.to_owned(),
                matches: hits.iter().map(|w| w.id.clone()).collect(),
            }),
        }
    }

    /// Moves an Item to a canvas position, as `Widget::x` and `y` report it.
    /// Only the style's `x` and `y` change; the Item's `tx` and `ty` stay.
    /// Returns the moved Item's full id.
    pub fn move_item(&mut self, query: &str, x: f64, y: f64) -> Result<String, EditError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(EditError::BadPosition);
        }
        let id = self.item(query)?.id.clone();
        let mut json = self.json.clone();
        let entry = json
            .get_mut("children")
            .and_then(Value::as_array_mut)
            .and_then(|items| {
                items
                    .iter_mut()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some(&id))
            })
            .ok_or_else(|| EditError::NoSuchItem(id.clone()))?;
        // A group's position is its members'; its own `children` is `{}`.
        if entry.get("type").and_then(Value::as_str) == Some("group") {
            return Err(EditError::NotMovable(id));
        }
        let offset = |key: &str| entry.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let (tx, ty) = (offset("tx"), offset("ty"));
        let style = entry
            .get_mut("children")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| EditError::NotMovable(id.clone()))?;
        style.insert("x".into(), json_number(x - tx));
        style.insert("y".into(), json_number(y - ty));
        self.replace_json(json)?;
        Ok(id)
    }

    /// Takes back the last edit. False when there is none.
    pub fn undo(&mut self) -> bool {
        self.swap_with(true)
    }

    /// Reapplies the last undone edit. False when there is none.
    pub fn redo(&mut self) -> bool {
        self.swap_with(false)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// How many edits can be undone: a mark for [`merge_undo_since`], so a
    /// drag of many small moves undoes as one.
    ///
    /// [`merge_undo_since`]: Self::merge_undo_since
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Folds the edits made since [`undo_depth`](Self::undo_depth) was `mark`
    /// into one undo step back to the document as it was then, or into none
    /// when they end where they began.
    pub fn merge_undo_since(&mut self, mark: usize) {
        self.undo.truncate((mark + 1).min(self.undo.len()));
        if self.undo.len() > mark && self.undo[mark] == self.json {
            self.undo.truncate(mark);
        }
    }

    /// Writes the document. A Theme that is one of ours is replaced in place,
    /// its file renamed first if the Theme was. Any other becomes an Edited
    /// Copy in the same folder, "<label> (edited)" (or the new name, if it
    /// was renamed), with a new id; the original file is not opened for
    /// writing.
    /// After a copy, the document is the copy and later saves go in place, but
    /// undo history ends there: it would bring back the original's identity.
    pub fn save(&mut self) -> Result<Saved, EditError> {
        self.save_inner(None)
    }

    /// The still frame of a moving Background the card picture was last
    /// drawn with, counted from 0.
    pub fn still_frame(&self) -> usize {
        self.json["aioscreenlite"]["stillFrame"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0)
    }

    /// [`save`](Self::save), and a picture of the Theme as its card shows it:
    /// `preview_jpeg` is written to `media/image/<id>.jpg` under the library
    /// `root` first, and the Theme's `preView` points at it. `still_frame`,
    /// the frame of a moving Background it shows, is kept in our marker.
    pub fn save_with_preview(
        &mut self,
        root: &Path,
        preview_jpeg: &[u8],
        still_frame: usize,
    ) -> Result<Saved, EditError> {
        self.save_inner(Some((root, preview_jpeg, still_frame)))
    }

    fn save_inner(&mut self, preview: Option<(&Path, &[u8], usize)>) -> Result<Saved, EditError> {
        if self.is_ours() {
            return self.save_in_place(preview);
        }
        let folder = self.folder().to_owned();
        let taken = Folder::scan(&folder, None)?;
        let (millis, id) = new_id();
        let label = if self.theme.label == self.disk_label {
            taken.free_label(&self.theme.label)
        } else {
            self.theme.label.clone()
        };
        let mut json = self.json.clone();
        let original = self.theme.id.clone();
        set_text(&mut json, "id", &id);
        set_text(&mut json, "label", &label);
        if json.get("title").is_some() {
            set_text(&mut json, "title", &millis);
        }
        if let Some((root, jpeg, _)) = preview {
            let relative = write_preview(root, &id, jpeg)?;
            set_text(&mut json, "preView", &relative);
        }
        let root = json.as_object_mut().expect("a parsed Theme is an object");
        // Anything but an object there is not our marker: it is replaced.
        root.insert("aioscreenlite".into(), json!({ "editedFrom": original }));
        if let Some((_, _, still_frame)) = preview {
            keep_still_frame(&mut json, still_frame);
        }
        let theme = theme_from_value(&json)?;
        let path = folder.join(file_name(taken.highest_number + 1, &theme));
        let text = serde_json::to_string_pretty(&json).expect("a Value always serializes");
        write_atomically(&path, text.as_bytes())?;
        self.path = path.clone();
        self.json = json;
        self.theme = theme;
        self.disk_label = label.clone();
        self.undo.clear();
        self.redo.clear();
        Ok(Saved {
            path,
            label,
            copied: true,
        })
    }

    /// Saves a Theme of ours. A rename moves the file first; if that or the
    /// write fails, the old file is left as it was.
    fn save_in_place(
        &mut self,
        preview: Option<(&Path, &[u8], usize)>,
    ) -> Result<Saved, EditError> {
        let old = self.path.clone();
        let mut new = old.clone();
        let mut moved = false;
        if self.theme.label != self.disk_label {
            let number = match file_number(&old) {
                u32::MAX => Folder::scan(self.folder(), None)?.highest_number + 1,
                n => n,
            };
            new.set_file_name(file_name(number, &self.theme));
            // A move replaces a file in its way: one of the same id, say a
            // copy made in Explorer, once undo brings its name back.
            if new.is_file() && !same_file_name(&new, &old) {
                let free = Folder::scan(self.folder(), None)?.highest_number + 1;
                new.set_file_name(file_name(free, &self.theme));
            }
            // A file gone meanwhile is written again, as without a rename.
            if old.exists() {
                fs::rename(&old, &new).map_err(|err| EditError::Io(old.clone(), err))?;
                moved = true;
            }
        }
        let written = self.write_to(&new, preview);
        if let Err(why) = written {
            if moved {
                let _ = fs::rename(&new, &old);
            }
            return Err(why);
        }
        self.path = new.clone();
        self.disk_label = self.theme.label.clone();
        Ok(Saved {
            path: new,
            label: self.theme.label.clone(),
            copied: false,
        })
    }

    fn write_to(
        &mut self,
        path: &Path,
        preview: Option<(&Path, &[u8], usize)>,
    ) -> Result<(), EditError> {
        if let Some((root, jpeg, still_frame)) = preview {
            keep_still_frame(&mut self.json, still_frame);
            let relative = write_preview(root, &self.theme.id, jpeg)?;
            if self.json.get("preView").and_then(Value::as_str) != Some(&relative) {
                set_text(&mut self.json, "preView", &relative);
                self.theme = theme_from_value(&self.json)?;
            }
        }
        write_atomically(path, self.to_json_string().as_bytes())
    }

    /// Makes `json` the document, as one undo step. An edit that changes
    /// nothing is not a step, and leaves redo as it was.
    fn replace_json(&mut self, json: Value) -> Result<(), EditError> {
        if json == self.json {
            return Ok(());
        }
        let theme = theme_from_value(&json)?;
        let before = std::mem::replace(&mut self.json, json);
        self.undo.push(before);
        self.redo.clear();
        self.theme = theme;
        Ok(())
    }

    fn swap_with(&mut self, undoing: bool) -> bool {
        let (from, to) = if undoing {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        let Some(snapshot) = from.pop() else {
            return false;
        };
        let Ok(theme) = theme_from_value(&snapshot) else {
            from.push(snapshot);
            return false;
        };
        to.push(std::mem::replace(&mut self.json, snapshot));
        self.theme = theme;
        true
    }
}

impl Library {
    /// Writes a blank Theme of `width × height` into the library, named
    /// "New Theme" (then "New Theme 2", ...), laid out as the Vendor App
    /// lays a Theme out, with our marker; returns its file.
    pub fn create_theme(&self, width: u32, height: u32) -> Result<PathBuf, EditError> {
        let folder = self.root().join("themes");
        let taken = Folder::scan(&folder, None)?;
        let label = std::iter::once(NEW_THEME.to_owned())
            .chain((2..).map(|n| format!("{NEW_THEME} {n}")))
            .find(|label| !taken.has(label))
            .expect("an unbounded range has a free name");
        let (millis, id) = new_id();
        let json = json!({
            "deviceWidth": width,
            "deviceHeight": height,
            "title": millis,
            "bgConfig": {},
            "bgMedia": [],
            "id": id,
            "label": label,
            "children": [],
            "aioscreenlite": {},
        });
        let theme = theme_from_value(&json)?;
        let path = folder.join(file_name(taken.highest_number + 1, &theme));
        let text = serde_json::to_string_pretty(&json).expect("a Value always serializes");
        write_atomically(&path, text.as_bytes())?;
        Ok(path)
    }
}

/// The picture and video extensions a Background can be, and the library
/// folder each kind is kept in.
pub const PICTURE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "bmp", "webp", "gif"];
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm", "mov", "mkv"];

/// Long stems are cut: the name also carries an id, and Windows limits paths.
const MAX_STEM: usize = 40;

impl Library {
    /// Copies a picture or video into the library as a Theme's media, under a
    /// new name, and returns its path as a Theme stores it. The source is
    /// only read.
    pub fn import_media(&self, source: &Path) -> Result<String, EditError> {
        let extension = source
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let kind = if PICTURE_EXTENSIONS.contains(&extension.as_str()) {
            "image"
        } else if VIDEO_EXTENSIONS.contains(&extension.as_str()) {
            "video"
        } else {
            return Err(EditError::BadValue(format!(
                "a Background is a picture ({}) or a video ({})",
                PICTURE_EXTENSIONS.join(", "),
                VIDEO_EXTENSIONS.join(", ")
            )));
        };
        let stem: String = source
            .file_stem()
            .map(|s| s.to_string_lossy().chars().take(MAX_STEM).collect())
            .unwrap_or_default();
        let (_, id) = new_id();
        let name = format!("{}_{id}.{extension}", file_safe(&stem));
        let folder = self.root().join("media").join(kind);
        fs::create_dir_all(&folder).map_err(|err| EditError::Io(folder.clone(), err))?;
        let target = folder.join(&name);
        let temp = folder.join(format!(".{name}.tmp"));
        // Read and written, not `fs::copy`: a read-only source must not give
        // a read-only copy, which a failed check could not delete.
        let copy = || -> io::Result<()> {
            let mut from = fs::File::open(source)?;
            let mut to = fs::File::create(&temp)?;
            io::copy(&mut from, &mut to)?;
            to.sync_all()?;
            drop(to);
            fs::rename(&temp, &target)
        };
        copy().map_err(|err| {
            let _ = fs::remove_file(&temp);
            EditError::Io(source.to_owned(), err)
        })?;
        Ok(format!("media/{kind}/{name}"))
    }
}

/// Notes in our marker which frame the card picture shows; the first, which
/// is the default, is not written.
fn keep_still_frame(json: &mut Value, frame: usize) {
    if let Some(marker) = json["aioscreenlite"].as_object_mut() {
        if frame == 0 {
            marker.remove("stillFrame");
        } else {
            marker.insert("stillFrame".into(), frame.into());
        }
    }
}

/// Writes a Theme's picture where the Vendor App keeps them, and returns its
/// path as `preView` stores it.
fn write_preview(root: &Path, id: &str, jpeg: &[u8]) -> Result<String, EditError> {
    let folder = root.join("media").join("image");
    // The id is read from the file: one with a path in it must not place the
    // picture elsewhere.
    let plain = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    if id.is_empty() || !id.chars().all(plain) {
        let why = format!("the Theme's id \"{id}\" is not a file name");
        return Err(EditError::Io(
            folder,
            io::Error::new(io::ErrorKind::InvalidInput, why),
        ));
    }
    fs::create_dir_all(&folder).map_err(|err| EditError::Io(folder.clone(), err))?;
    write_atomically(&folder.join(format!("{id}.jpg")), jpeg)?;
    Ok(format!("media/image/{id}.jpg"))
}

/// A fingerprint of a file's bytes, to tell our own save from an outside
/// change.
pub fn content_hash(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hash};
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Whole numbers are written as integers, as the Vendor App writes them.
fn json_number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

fn set_text(json: &mut Value, key: &str, text: &str) {
    json[key] = Value::String(text.to_owned());
}

/// `<unix ms>_<4 letters>`, the form of the Vendor App's ids.
fn new_id() -> (String, String) {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
        .to_string();
    // `RandomState` is seeded by the OS, so this needs no extra crate.
    let mut bits = RandomState::new().build_hasher().finish();
    let letters: String = (0..4)
        .map(|_| {
            let n = (bits % 52) as u8;
            bits /= 52;
            char::from(if n < 26 { b'a' + n } else { b'A' + n - 26 })
        })
        .collect();
    let id = format!("{millis}_{letters}");
    (millis, id)
}

/// `<n>_<w>_<h>_<label>_<id>.json`, the form of the Vendor App's file names.
fn file_name(number: u32, theme: &Theme) -> String {
    format!(
        "{number}_{}_{}_{}_{}.json",
        theme.width,
        theme.height,
        file_safe(&theme.label),
        file_safe(&theme.id)
    )
}

/// Whether two paths of one folder name the same file, as Windows compares
/// names: ignoring case.
fn same_file_name(a: &Path, b: &Path) -> bool {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    lower(a) == lower(b)
}

/// The Vendor App splits a file name at "_" and reads a part that begins
/// with `@lcd`, `@led`, `@light` or `@widget` as the Theme's type, so an "@"
/// that begins a part is replaced as characters Windows refuses are.
fn file_safe(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        let starts_part = safe.is_empty() || safe.ends_with('_');
        let bad = c.is_control() || "\\/:*?\"<>|".contains(c) || (c == '@' && starts_part);
        safe.push(if bad { '_' } else { c });
    }
    safe
}

/// What the Theme folder already uses: file numbers and labels.
struct Folder {
    highest_number: u32,
    labels: Vec<String>,
}

impl Folder {
    /// Every Theme file of `dir`; the label of `except` does not count.
    fn scan(dir: &Path, except: Option<&Path>) -> Result<Self, EditError> {
        let entries = fs::read_dir(dir).map_err(|err| EditError::Io(dir.to_owned(), err))?;
        let mut folder = Self {
            highest_number: 0,
            labels: Vec::new(),
        };
        for path in entries.filter_map(Result::ok).map(|e| e.path()) {
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let number = Some(file_number(&path)).filter(|&n| n != u32::MAX);
            folder.highest_number = folder.highest_number.max(number.unwrap_or(0));
            if except.is_some_and(|own| own.file_name() == path.file_name()) {
                continue;
            }
            let theme = fs::read_to_string(&path)
                .ok()
                .and_then(|text| parse_theme(&text).ok());
            folder.labels.extend(theme.map(|t| t.label));
        }
        Ok(folder)
    }

    /// Whether a Theme has this name, ignoring case.
    fn has(&self, label: &str) -> bool {
        let label = label.to_lowercase();
        self.labels.iter().any(|l| l.to_lowercase() == label)
    }

    /// "<base> (edited)", then "(edited 2)", "(edited 3)"... the first no
    /// Theme in the folder has.
    fn free_label(&self, base: &str) -> String {
        let first = format!("{base} (edited)");
        if !self.has(&first) {
            return first;
        }
        (2..)
            .map(|n| format!("{base} (edited {n})"))
            .find(|label| !self.has(label))
            .expect("an unbounded range has a free label")
    }
}

/// Writes beside the target, then replaces it in one step, so a failure
/// leaves the old file whole. The temporary file is named so the library
/// scan ignores it.
fn write_atomically(target: &Path, bytes: &[u8]) -> Result<(), EditError> {
    let name = target
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    static WRITES: AtomicU64 = AtomicU64::new(0);
    let temp = target.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        WRITES.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, target)
    })();
    result.map_err(|err| {
        let _ = fs::remove_file(&temp);
        EditError::Io(target.to_owned(), err)
    })
}
