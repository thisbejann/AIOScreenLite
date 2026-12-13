//! Reads what the font database needs from a font file's header: its family
//! names, weight, slant and weight axis. Only the table directory and three
//! small tables are read, never the glyphs, so scanning a font folder of
//! hundreds of megabytes stays quick.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// One face of a font file (a collection holds several).
pub struct FaceInfo {
    /// The face's index in its file.
    pub index: u32,
    /// Every family name the face gives, in every language: the plain family
    /// (name 1) and the typographic family (name 16).
    pub families: Vec<String>,
    /// The family name to show: typographic over plain, English first.
    pub display: Option<String>,
    pub weight: u16,
    pub italic: bool,
    /// The range of the weight axis, for a variable font that has one.
    pub weight_axis: Option<(f32, f32)>,
}

/// The faces of a TrueType or OpenType file or collection.
pub fn faces(path: &Path) -> io::Result<Vec<FaceInfo>> {
    let mut file = File::open(path)?;
    let head = read_at(&mut file, 0, 12)?;
    if &head[..4] != b"ttcf" {
        return Ok(vec![face(&mut file, 0, 0)?]);
    }
    let count = be32(&head, 8).min(256);
    let offsets = read_at(&mut file, 12, count as usize * 4)?;
    Ok((0..count)
        .filter_map(|i| face(&mut file, be32(&offsets, i as usize * 4).into(), i).ok())
        .collect())
}

fn face(file: &mut File, offset: u64, index: u32) -> io::Result<FaceInfo> {
    let head = read_at(file, offset, 12)?;
    let records = read_at(file, offset + 12, usize::from(be16(&head, 4)) * 16)?;
    let mut table = |tag: &[u8; 4], most: usize| -> io::Result<Option<Vec<u8>>> {
        let Some(record) = records.as_chunks::<16>().0.iter().find(|r| &r[..4] == tag) else {
            return Ok(None);
        };
        let len = (be32(record, 12) as usize).min(most);
        read_at(file, be32(record, 8).into(), len).map(Some)
    };
    let name = table(b"name", 1 << 20)?.ok_or_else(|| invalid("no name table"))?;
    let os2 = table(b"OS/2", 64)?;
    let fvar = table(b"fvar", 4096)?;

    let names = names(&name);
    let pick = |id: u16| names.iter().filter(|n| n.id == id).min_by_key(|n| n.rank);
    let display = pick(16).or_else(|| pick(1)).map(|n| n.text.clone());
    let mut families: Vec<String> = Vec::new();
    for n in names {
        if !families.contains(&n.text) {
            families.push(n.text);
        }
    }
    let (weight, italic) = match os2.as_deref() {
        Some(t) if t.len() >= 64 => (be16(t, 4), be16(t, 62) & 0x201 != 0),
        Some(t) if t.len() >= 6 => (be16(t, 4), false),
        _ => (400, false),
    };
    Ok(FaceInfo {
        index,
        families,
        display,
        weight,
        italic,
        weight_axis: fvar.as_deref().and_then(weight_axis),
    })
}

struct Name {
    id: u16,
    /// Lower is preferred for display: Windows English, then Mac English,
    /// then anything else.
    rank: u8,
    text: String,
}

/// The family names (name IDs 1 and 16) a name table holds.
fn names(table: &[u8]) -> Vec<Name> {
    if table.len() < 6 {
        return Vec::new();
    }
    let count = usize::from(be16(table, 2));
    let strings = usize::from(be16(table, 4));
    (0..count)
        .filter_map(|i| {
            let r = table.get(6 + i * 12..6 + i * 12 + 12)?;
            let (platform, encoding, language, id) =
                (be16(r, 0), be16(r, 2), be16(r, 4), be16(r, 6));
            if id != 1 && id != 16 {
                return None;
            }
            let start = strings + usize::from(be16(r, 10));
            let bytes = table.get(start..start + usize::from(be16(r, 8)))?;
            let (text, rank) = match (platform, encoding) {
                (0, _) | (3, 0 | 1 | 10) => (utf16(bytes), if language == 0x409 { 0 } else { 2 }),
                // Mac Roman, read only where it agrees with ASCII.
                (1, 0) if bytes.is_ascii() => (
                    bytes.iter().map(|&b| char::from(b)).collect(),
                    if language == 0 { 1 } else { 2 },
                ),
                _ => return None,
            };
            let text = text.trim().to_owned();
            (!text.is_empty()).then_some(Name { id, rank, text })
        })
        .collect()
}

fn weight_axis(fvar: &[u8]) -> Option<(f32, f32)> {
    let axes = usize::from(be16(fvar.get(..12)?, 4));
    let (count, size) = (usize::from(be16(fvar, 8)), usize::from(be16(fvar, 10)));
    (0..count).find_map(|i| {
        let axis = fvar.get(axes + i * size..axes + i * size + 16)?;
        let fixed = |at| be32(axis, at) as i32 as f32 / 65536.0;
        let (min, max) = (fixed(4), fixed(12));
        // A malformed range counts as no axis: the face draws at its default.
        (&axis[..4] == b"wght" && min <= max).then_some((min, max))
    })
}

fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_be_bytes(c))
        .collect();
    String::from_utf16_lossy(&units)
}

fn read_at(file: &mut File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; len];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

fn be16(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}
