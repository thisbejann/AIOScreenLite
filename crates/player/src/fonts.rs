use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use ab_glyph::{FontArc, FontVec, VariableFont};
use image::GrayImage;

use crate::render::text_image;

mod sfnt;

/// Finds the fonts Themes name, by family name. A Theme gives a CSS
/// font-family list; the first family installed in one of the folders wins,
/// else a plain system font stands in. The folders are scanned once, on a
/// thread started with the book, so the scan overlaps loading the Background.
pub struct FontBook {
    /// The scan, until its result moves into `index`.
    scan: Option<JoinHandle<Index>>,
    index: Index,
    loaded: HashMap<Choice, Option<FontArc>>,
}

/// Used when none of a widget's own fonts is installed.
const FALLBACKS: [&str; 5] = ["Segoe UI", "Consolas", "Arial", "Tahoma", "Cascadia Mono"];

/// The installed faces, by family key.
#[derive(Default)]
struct Index {
    faces: HashMap<String, Vec<Face>>,
    /// Family names to show, sorted, one per family.
    names: Vec<String>,
}

#[derive(Clone)]
struct Face {
    path: Arc<Path>,
    index: u32,
    weight: u16,
    italic: bool,
    weight_axis: Option<(f32, f32)>,
}

/// A face, at a weight when it is variable.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Choice {
    path: Arc<Path>,
    index: u32,
    weight: Option<u16>,
}

impl FontBook {
    pub fn new(dirs: Vec<PathBuf>) -> Self {
        Self {
            scan: Some(std::thread::spawn(move || Index::scan(&dirs))),
            index: Index::default(),
            loaded: HashMap::new(),
        }
    }

    /// The folders Windows keeps fonts in.
    pub fn system() -> Self {
        let mut dirs = Vec::new();
        if let Some(windir) = std::env::var_os("WINDIR") {
            dirs.push(PathBuf::from(windir).join("Fonts"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft/Windows/Fonts"));
        }
        Self::new(dirs)
    }

    /// The font for a family list, its bold face when `bold` and the family
    /// has one, or `None` when not even a fallback exists.
    pub fn resolve(&mut self, families: &[String], bold: bool) -> Option<FontArc> {
        let weight = if bold { 700 } else { 400 };
        let wanted = families.iter().map(String::as_str).chain(FALLBACKS);
        for family in wanted {
            let Some(choice) = self.index().choose(family, weight) else {
                continue;
            };
            if let Some(font) = self.load(choice) {
                return Some(font);
            }
        }
        None
    }

    /// `text` in an installed family's regular face, `size` pixels high, as
    /// coverage (0 none, 255 full) for the caller to tint; `None` when the
    /// family is not installed, as no fallback stands in. The font is not
    /// kept, so a picker can show every family without holding every file.
    pub fn sample(&mut self, family: &str, text: &str, size: f32) -> Option<GrayImage> {
        let choice = self.index().choose(family, 400)?;
        let font = match self.loaded.get(&choice) {
            Some(loaded) => loaded.clone()?,
            None => choice.read()?,
        };
        text_image(&font, size, text)
    }

    /// The installed family names, sorted, without duplicates.
    pub fn families(&mut self) -> &[String] {
        &self.index().names
    }

    fn index(&mut self) -> &Index {
        if let Some(scan) = self.scan.take() {
            self.index = scan.join().unwrap_or_default();
        }
        &self.index
    }

    fn load(&mut self, choice: Choice) -> Option<FontArc> {
        if let Some(cached) = self.loaded.get(&choice) {
            return cached.clone();
        }
        let font = choice.read();
        self.loaded.insert(choice, font.clone());
        font
    }
}

impl Choice {
    /// Reads the whole font file.
    fn read(&self) -> Option<FontArc> {
        let bytes = std::fs::read(&self.path).ok()?;
        let mut font = FontVec::try_from_vec_and_index(bytes, self.index).ok()?;
        if let Some(weight) = self.weight {
            font.set_variation(b"wght", f32::from(weight));
        }
        Some(FontArc::new(font))
    }
}

impl Index {
    fn scan(dirs: &[PathBuf]) -> Self {
        let mut faces: HashMap<String, Vec<Face>> = HashMap::new();
        let mut names = Vec::new();
        let files = dirs
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| {
                path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    ["ttf", "otf", "ttc", "otc"].contains(&e.to_ascii_lowercase().as_str())
                })
            })
            .collect::<Vec<_>>();
        for (path, infos) in read_headers(files) {
            let path: Arc<Path> = path.into();
            for info in infos {
                let face = Face {
                    path: path.clone(),
                    index: info.index,
                    weight: info.weight,
                    italic: info.italic,
                    weight_axis: info.weight_axis,
                };
                let mut keys: Vec<String> = info.families.iter().map(|f| key(f)).collect();
                keys.sort();
                keys.dedup();
                for k in keys {
                    faces.entry(k).or_default().push(face.clone());
                }
                names.extend(info.display);
            }
        }
        names.sort_by_cached_key(|name| (key(name), name.clone()));
        names.dedup_by(|a, b| key(a) == key(b));
        Self { faces, names }
    }

    /// The upright face nearest the weight; a variable face set to it.
    fn choose(&self, family: &str, weight: u16) -> Option<Choice> {
        let face = self.faces.get(&key(family))?.iter().min_by_key(|face| {
            let nearest = face.nearest(weight);
            (face.italic, nearest.abs_diff(weight), nearest < weight)
        })?;
        Some(Choice {
            path: face.path.clone(),
            index: face.index,
            weight: face.weight_axis.map(|_| face.nearest(weight)),
        })
    }
}

impl Face {
    fn nearest(&self, weight: u16) -> u16 {
        match self.weight_axis {
            Some((min, max)) => f32::from(weight).clamp(min, max) as u16,
            None => self.weight,
        }
    }
}

/// The faces of each file, in file order. Opening a thousand files is most of
/// the scan's time, so the files are shared out over a few threads.
fn read_headers(files: Vec<PathBuf>) -> Vec<(PathBuf, Vec<sfnt::FaceInfo>)> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    let chunk = files.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|paths| {
                scope.spawn(move || {
                    paths
                        .iter()
                        .map(|path| (path.clone(), sfnt::faces(path).unwrap_or_default()))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_default())
            .collect()
    })
}

/// Family names match ignoring case, spaces and punctuation.
fn key(family: &str) -> String {
    family
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
