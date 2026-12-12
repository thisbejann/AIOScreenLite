use std::collections::HashMap;
use std::path::PathBuf;

use ab_glyph::FontArc;

/// Finds the fonts Themes name. A Theme gives a CSS font-family list; the
/// first family with a font file in one of the folders wins, else a plain
/// system font stands in.
pub struct FontBook {
    dirs: Vec<PathBuf>,
    loaded: HashMap<String, Option<FontArc>>,
}

/// Used when none of a widget's own fonts is installed.
const FALLBACKS: [&str; 5] = ["segoeui", "consola", "arial", "tahoma", "cascadiamono"];

impl FontBook {
    pub fn new(dirs: Vec<PathBuf>) -> Self {
        Self {
            dirs,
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

    /// The font for a family list, or `None` when not even a fallback exists.
    pub fn resolve(&mut self, families: &[String]) -> Option<FontArc> {
        let wanted = families.iter().map(String::as_str).chain(FALLBACKS);
        for family in wanted {
            if let Some(font) = self.load(family) {
                return Some(font);
            }
        }
        None
    }

    fn load(&mut self, family: &str) -> Option<FontArc> {
        let key: String = family
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if let Some(cached) = self.loaded.get(&key) {
            return cached.clone();
        }
        let font = self.dirs.iter().find_map(|dir| {
            ["ttf", "otf"].iter().find_map(|ext| {
                let bytes = std::fs::read(dir.join(format!("{key}.{ext}"))).ok()?;
                FontArc::try_from_vec(bytes).ok()
            })
        });
        self.loaded.insert(key, font.clone());
        font
    }
}
