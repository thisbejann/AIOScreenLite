//! Editing a Theme file without losing what this crate does not model.
//!
//! A [`ThemeDocument`] keeps the file as JSON and changes only the fields an
//! edit touches, so Item types and options the parser ignores survive a save.
//! The [`Theme`] model is re-derived from that JSON after every edit.
//!
//! Vendor originals are never written: the first save of a Theme without our
//! marker makes an Edited Copy beside it (see [`ThemeDocument::save`]).

use std::collections::hash_map::RandomState;
use std::fmt;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

mod items;

pub use items::{NewItem, Property, SourceGroup, Toward, SOURCES};

use crate::parse::theme_from_value;
use crate::{file_number, parse_theme, Theme, ThemeError, Widget};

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
    /// A property value out of its range.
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
}

impl ThemeDocument {
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, EditError> {
        let path = path.into();
        let text = fs::read_to_string(&path).map_err(|err| EditError::Io(path.clone(), err))?;
        let json: Value =
            serde_json::from_str(&text).map_err(|err| ThemeError::Invalid(err.to_string()))?;
        let theme = theme_from_value(&json)?;
        Ok(Self {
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

    pub fn json(&self) -> &Value {
        &self.json
    }

    /// The document as the Vendor App's files are laid out: indented by 2.
    pub fn to_json_string(&self) -> String {
        serde_json::to_string_pretty(&self.json).expect("a Value always serializes")
    }

    /// Whether this Theme is one of ours (`aioscreenlite.editedFrom`), which
    /// saves in place. A Vendor original is not.
    pub fn is_edited_copy(&self) -> bool {
        self.json["aioscreenlite"]["editedFrom"].is_string()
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

    /// Writes the document. A Theme that is one of ours is replaced in place.
    /// Any other becomes an Edited Copy in the same folder, "<label>
    /// (edited)", with a new id; the original file is not opened for writing.
    /// After a copy, the document is the copy and later saves go in place, but
    /// undo history ends there: it would bring back the original's identity.
    pub fn save(&mut self) -> Result<Saved, EditError> {
        self.save_inner(None)
    }

    /// [`save`](Self::save), and a picture of the Theme as its card shows it:
    /// `preview_jpeg` is written to `media/image/<id>.jpg` under the library
    /// `root` first, and the Theme's `preView` points at it.
    pub fn save_with_preview(
        &mut self,
        root: &Path,
        preview_jpeg: &[u8],
    ) -> Result<Saved, EditError> {
        self.save_inner(Some((root, preview_jpeg)))
    }

    fn save_inner(&mut self, preview: Option<(&Path, &[u8])>) -> Result<Saved, EditError> {
        if self.is_edited_copy() {
            if let Some((root, jpeg)) = preview {
                let relative = write_preview(root, &self.theme.id, jpeg)?;
                if self.json.get("preView").and_then(Value::as_str) != Some(&relative) {
                    set_text(&mut self.json, "preView", &relative);
                    self.theme = theme_from_value(&self.json)?;
                }
            }
            write_atomically(&self.path, self.to_json_string().as_bytes())?;
            return Ok(Saved {
                path: self.path.clone(),
                label: self.theme.label.clone(),
                copied: false,
            });
        }
        let folder = self.path.parent().unwrap_or(Path::new(".")).to_owned();
        let taken = Folder::scan(&folder)?;
        let (millis, id) = new_id();
        let label = taken.free_label(&self.theme.label);
        let mut json = self.json.clone();
        let original = self.theme.id.clone();
        set_text(&mut json, "id", &id);
        set_text(&mut json, "label", &label);
        if json.get("title").is_some() {
            set_text(&mut json, "title", &millis);
        }
        if let Some((root, jpeg)) = preview {
            let relative = write_preview(root, &id, jpeg)?;
            set_text(&mut json, "preView", &relative);
        }
        let root = json.as_object_mut().expect("a parsed Theme is an object");
        let marker = root
            .entry("aioscreenlite")
            .or_insert_with(|| Value::Object(Map::new()));
        match marker.as_object_mut() {
            Some(marker) => {
                marker.insert("editedFrom".into(), original.into());
            }
            None => *marker = json!({ "editedFrom": original }),
        }
        let theme = theme_from_value(&json)?;
        let name = format!(
            "{}_{}_{}_{}_{}.json",
            taken.highest_number + 1,
            theme.width,
            theme.height,
            file_safe(&label),
            id
        );
        let path = folder.join(name);
        let text = serde_json::to_string_pretty(&json).expect("a Value always serializes");
        write_atomically(&path, text.as_bytes())?;
        self.path = path.clone();
        self.json = json;
        self.theme = theme;
        self.undo.clear();
        self.redo.clear();
        Ok(Saved {
            path,
            label,
            copied: true,
        })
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

fn file_safe(label: &str) -> String {
    label
        .chars()
        .map(|c| {
            if c.is_control() || "\\/:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// What the Theme folder already uses: file numbers and labels.
struct Folder {
    highest_number: u32,
    labels: Vec<String>,
}

impl Folder {
    fn scan(dir: &Path) -> Result<Self, EditError> {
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
            let theme = fs::read_to_string(&path)
                .ok()
                .and_then(|text| parse_theme(&text).ok());
            folder.labels.extend(theme.map(|t| t.label));
        }
        Ok(folder)
    }

    /// "<base> (edited)", then "(edited 2)", "(edited 3)"... the first no
    /// Theme in the folder has.
    fn free_label(&self, base: &str) -> String {
        let used = |label: &str| self.labels.iter().any(|l| l.eq_ignore_ascii_case(label));
        let first = format!("{base} (edited)");
        if !used(&first) {
            return first;
        }
        (2..)
            .map(|n| format!("{base} (edited {n})"))
            .find(|label| !used(label))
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
