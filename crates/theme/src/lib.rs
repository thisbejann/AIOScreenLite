//! The Vendor App's Theme library: `themes\*.json` plus the `media\` folder
//! beside it, parsed into a [`Theme`] model.
//!
//! Parsing is tolerant. The Vendor App's editor writes many widget kinds and
//! options; anything this player does not draw still parses, as
//! [`WidgetKind::Other`], so one odd Theme never hides the rest of the library.

mod edit;
mod import;
mod parse;

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use edit::{
    content_hash, EditError, NewItem, Property, Saved, SourceGroup, ThemeDocument, Toward,
    PICTURE_EXTENSIONS, SOURCES, VIDEO_EXTENSIONS,
};
pub use import::{ImportError, ImportPlan, Imported};
pub use parse::{parse_theme, MAX_PLACEMENT_PERCENT};

#[derive(Debug)]
pub enum ThemeError {
    /// The library folder or a Theme file cannot be read.
    Io(PathBuf, io::Error),
    /// The file is not a Theme.
    Invalid(String),
    /// No Theme in the library has that id, label or file number.
    NotFound(String),
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, err) => write!(f, "cannot read {}: {err}", path.display()),
            Self::Invalid(why) => write!(f, "not a Theme: {why}"),
            Self::NotFound(name) => write!(f, "no Theme matches \"{name}\""),
        }
    }
}

impl std::error::Error for ThemeError {}

/// What fills a Theme's background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// A still picture.
    Image,
    /// A GIF. It plays like a video; its first frame is its still picture.
    Animation,
    Video,
}

impl MediaKind {
    /// Whether the Background plays through a Frame Cache.
    pub fn moves(self) -> bool {
        matches!(self, Self::Animation | Self::Video)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    /// Path as the Theme stores it, relative to the library root.
    pub path: String,
    pub kind: MediaKind,
}

/// The Background's crop window on its picture, as the Vendor App keeps it:
/// `width` and `height` are the window's size in percent of the picture, `x`
/// and `y` its offset. The player scales the window to fill the LCD.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Placement {
    pub const FILL: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };

    /// The smallest window the player draws, as `width × height`: a
    /// sixteenth of the picture. A smaller one would scale the picture up
    /// past what memory bears.
    const SMALLEST_AREA: f64 = 625.0;

    /// The values the renderer uses: sides up to 100, an area of at least a
    /// sixteenth of the picture, and the window inside the picture. A window
    /// too small keeps its shape where it can, so what is drawn matches `x`
    /// and `y`.
    pub fn held(self) -> Self {
        // No narrower side can make the area with the other at 100.
        let narrowest = Self::SMALLEST_AREA / 100.0;
        let mut width = self.width.clamp(narrowest, 100.0);
        let mut height = self.height.clamp(narrowest, 100.0);
        if width * height < Self::SMALLEST_AREA {
            let by = (Self::SMALLEST_AREA / (width * height)).sqrt();
            (width, height) = (width * by, height * by);
            if width > 100.0 {
                (width, height) = (100.0, narrowest);
            } else if height > 100.0 {
                (width, height) = (narrowest, 100.0);
            }
        }
        Self {
            x: self.x.clamp(0.0, 100.0 - width),
            y: self.y.clamp(0.0, 100.0 - height),
            width,
            height,
        }
    }

    /// The centred window of the canvas's shape on a picture of `media`
    /// pixels: all of the picture's shorter side.
    pub fn covering(media: (u32, u32), canvas: (u32, u32)) -> Self {
        // In whole numbers first, so a round answer comes out round.
        let product = |a: u32, b: u32| f64::from(a.max(1)) * f64::from(b.max(1));
        let (ours, theirs) = (product(canvas.0, media.1), product(media.0, canvas.1));
        let (width, height) = if theirs > ours {
            (100.0 * ours / theirs, 100.0)
        } else {
            (100.0, 100.0 * theirs / ours)
        };
        let window = Self {
            width,
            height,
            ..Self::FILL
        }
        .held();
        Self {
            x: (100.0 - window.width) / 2.0,
            y: (100.0 - window.height) / 2.0,
            ..window
        }
    }

    /// How far the window is zoomed in: 1 when a side spans the picture, up
    /// to 4, less for a picture far from the canvas's shape.
    pub fn zoom(self) -> f64 {
        let held = self.held();
        100.0 / held.width.max(held.height)
    }

    /// The window at `zoom` (1 to 4) about the same centre, inside the
    /// picture. It keeps its shape, so zooming back gives it back.
    pub fn zoomed(self, zoom: f64) -> Self {
        let held = self.held();
        let by = 100.0 / zoom.clamp(1.0, 4.0) / held.width.max(held.height);
        let by = by.max((Self::SMALLEST_AREA / (held.width * held.height)).sqrt());
        let (width, height) = (held.width * by, held.height * by);
        Self {
            x: held.x + (held.width - width) / 2.0,
            y: held.y + (held.height - height) / 2.0,
            width,
            height,
        }
        .held()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Background {
    pub media: Option<Media>,
    pub placement: Placement,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidgetKind {
    /// Live value text (a `data` widget).
    Data,
    /// Fixed text.
    Text,
    /// A bar filled by the share of a reading (a `progress` widget).
    Progress(Bar),
    /// A ring, whole or open at the bottom, filled by the share of a reading.
    Arc(Arc),
    /// A plain box.
    Block(Block),
    /// Pictures, groups, line charts, rotated bars: parsed, not drawn yet.
    Other,
}

/// A `progress` widget's box and colours. Its top-left corner is the
/// widget's `x`, `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    /// The readings an empty and a full bar stand for.
    pub range: (f64, f64),
    /// The unfilled part: under a gradient fill, or the unlit steps.
    pub trail: Rgba,
    pub fill: BarFill,
    /// Drawn inside the box, over the trail.
    pub border: Option<Border>,
}

/// How a bar's filled part is painted (`borderBgType`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BarFill {
    /// Stops at the bar's left and right ends. The fill reveals the part of
    /// the gradient it covers; the gradient is not squeezed into it.
    Gradient(Rgba, Rgba),
    /// `cut`: [`STEPS`] cells, lit left to right, each in its own colour.
    Steps([Rgba; STEPS]),
}

/// Cells in a `cut` bar or arc.
pub const STEPS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f64,
    pub color: Rgba,
}

impl Bar {
    /// The share of the bar a reading fills, 0 to 1.
    pub fn fill_of(&self, value: f64) -> f64 {
        share_of(self.range, value)
    }
}

fn share_of((min, max): (f64, f64), value: f64) -> f64 {
    let share = (value - min) / (max - min);
    if share.is_finite() {
        share.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// An `arc` widget's ring. It touches the sides of a `width` × `height` box
/// whose top-left corner, before it is turned, is the widget's `x`, `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    pub width: f64,
    pub height: f64,
    pub thickness: f64,
    /// Degrees left open, centred on the bottom. The arc runs clockwise from
    /// one side of the gap to the other; with none it starts at the top.
    pub gap: f64,
    /// Degrees the whole Item is turned clockwise about its centre.
    pub rotate: f64,
    /// The readings an empty and a full arc stand for.
    pub range: (f64, f64),
    /// The unfilled part: under the fill, or the unlit steps.
    pub track: Rgba,
    pub fill: ArcFill,
}

/// How an arc's filled part is painted (`borderBgType` and `strokeLinecap`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ArcFill {
    /// One colour. `round` rounds the ends of the fill and the track.
    Single { color: Rgba, round: bool },
    /// Flat ends, the colours at the arc's start and end. The fill reveals
    /// the part of the gradient it covers.
    Along(Rgba, Rgba),
    /// Round ends, the colours at the ring's left and right.
    Across(Rgba, Rgba),
    /// [`STEPS`] steps with gaps between them, lit in one colour.
    Steps(Rgba),
}

impl Arc {
    /// The share of the arc a reading fills, 0 to 1.
    pub fn fill_of(&self, value: f64) -> f64 {
        share_of(self.range, value)
    }
}

/// A `block` widget's box. Its top-left corner, before it is turned, is the
/// widget's `x`, `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    /// Degrees it is turned clockwise about its centre.
    pub rotate: f64,
    pub fill: BlockFill,
    /// Drawn inside the box, over the fill.
    pub border: Option<Border>,
}

/// How a block is filled (`linearGradient`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockFill {
    Solid(Rgba),
    /// Left to right.
    Right(Rgba, Rgba),
    /// Top to bottom.
    Down(Rgba, Rgba),
    /// From the centre out to the corners.
    Circle(Rgba, Rgba),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// 0 to 255.
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextShadow {
    pub offset_x: f64,
    pub offset_y: f64,
    pub color: Rgba,
}

/// An Item of the Theme: a Sensor Widget, fixed label or block with the styling
/// the Theme gives it, or an Item this player does not draw
/// ([`WidgetKind::Other`]), kept so it can be listed and moved.
#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    /// The Item id the Theme stores, such as `1796861900002_st02`; empty when
    /// the entry has none.
    pub id: String,
    /// The Vendor App's `type` for the Item: `data`, `arc`, `group`, ...
    pub item_type: String,
    /// Style `width` × `height`, when the Item has both.
    pub size: Option<(f64, f64)>,
    pub kind: WidgetKind,
    /// The Vendor App's name for the reading, such as `time_current` or
    /// `cpuLayout_temperature`.
    pub source: Option<String>,
    /// Fixed text of a [`WidgetKind::Text`] widget.
    pub text: String,
    /// Position on the Theme's canvas, editor offset already added.
    pub x: f64,
    pub y: f64,
    /// Editor scale. The Vendor App applies it to the whole element, so it
    /// scales the font.
    pub scale: f64,
    /// The editor's vertical scale. Text is drawn at [`Widget::scale`];
    /// bars use both, as `keepRatio: false` lets them differ.
    pub scale_y: f64,
    pub align: Align,
    /// CSS font-family list, quotes removed.
    pub font_families: Vec<String>,
    pub font_size: f64,
    pub bold: bool,
    pub color: Rgba,
    pub shadow: Option<TextShadow>,
    /// Time format in the Vendor App's day.js syntax.
    pub format: Option<String>,
    /// Decimals shown for a reading.
    pub decimals: usize,
    pub hide_unit: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// The id the Vendor App stores, such as `1796304118000_77aM`.
    pub id: String,
    pub label: String,
    /// Canvas size the Theme was designed for, as `deviceWidth × deviceHeight`.
    pub width: u32,
    pub height: u32,
    pub background: Background,
    /// In drawing order: the last one is on top.
    pub widgets: Vec<Widget>,
    /// The picture the Vendor App saved of the Theme (`preView`), relative
    /// to the library like media paths.
    pub preview: Option<String>,
}

/// The Vendor App's data folder, `%APPDATA%\LOVINGCOOL_MONITOR_INTERNAL`.
#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The Vendor App's folder under `%APPDATA%`.
    pub fn default_location() -> Option<Self> {
        let appdata = std::env::var_os("APPDATA")?;
        Some(Self::new(
            Path::new(&appdata).join("LOVINGCOOL_MONITOR_INTERNAL"),
        ))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Absolute path of a media file a Theme refers to.
    pub fn media_path(&self, relative: &str) -> PathBuf {
        self.root
            .join(relative.replace('/', std::path::MAIN_SEPARATOR_STR))
    }

    /// Every Theme that parses, ordered by the number in its file name.
    /// Files that do not parse are skipped.
    pub fn themes(&self) -> Result<Vec<Theme>, ThemeError> {
        Ok(self.theme_files()?.into_iter().map(|(_, t)| t).collect())
    }

    /// The file of the Theme with this id or label (ignoring case), found as
    /// [`find`] does.
    pub fn theme_file(&self, name: &str) -> Result<PathBuf, ThemeError> {
        self.theme_files()?
            .into_iter()
            .find(|(_, theme)| matches_name(theme, name))
            .map(|(path, _)| path)
            .ok_or_else(|| ThemeError::NotFound(name.to_owned()))
    }

    fn theme_files(&self) -> Result<Vec<(PathBuf, Theme)>, ThemeError> {
        let dir = self.root.join("themes");
        let entries = fs::read_dir(&dir).map_err(|err| ThemeError::Io(dir.clone(), err))?;
        let mut files: Vec<(u32, PathBuf)> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .map(|path| (file_number(&path), path))
            .collect();
        files.sort();
        Ok(files
            .into_iter()
            .filter_map(|(_, path)| {
                let text = fs::read_to_string(&path).ok()?;
                Some((path, parse_theme(&text).ok()?))
            })
            .collect())
    }

    /// The Themes that fit a canvas of `width × height`, the LCD's content
    /// size: those drawn for it, and on a square LCD every square Theme, which
    /// the player scales.
    pub fn themes_for(&self, width: u32, height: u32) -> Result<Vec<Theme>, ThemeError> {
        Ok(self
            .themes()?
            .into_iter()
            .filter(|theme| {
                (theme.width, theme.height) == (width, height)
                    || (theme.width == theme.height && width == height)
            })
            .collect())
    }
}

/// Finds a Theme by id, or by label ignoring case. The first match in the
/// list wins.
pub fn find<'a>(themes: &'a [Theme], name: &str) -> Result<&'a Theme, ThemeError> {
    themes
        .iter()
        .find(|t| matches_name(t, name))
        .ok_or_else(|| ThemeError::NotFound(name.to_owned()))
}

fn matches_name(theme: &Theme, name: &str) -> bool {
    theme.id == name || theme.label.eq_ignore_ascii_case(name)
}

pub(crate) fn file_number(path: &Path) -> u32 {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.split('_').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(u32::MAX)
}
