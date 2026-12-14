//! The font database: Themes name fonts by family, whatever the file is
//! called.

mod common;

use ab_glyph::{Font, FontArc};
use aioscreen_player::FontBook;
use common::*;

/// How much ink a run of text lays down: tells faces and weights apart.
fn ink(font: &FontArc) -> f32 {
    let mut total = 0.0;
    for c in "Hamburgefonstiv".chars() {
        let glyph = font.glyph_id(c).with_scale(64.0);
        if let Some(outline) = font.outline_glyph(glyph) {
            outline.draw(|_, _, coverage| total += coverage);
        }
    }
    total
}

fn resolve(book: &mut FontBook, family: &str, bold: bool) -> FontArc {
    book.resolve(&[family.to_owned()], bold).expect("a font")
}

#[test]
fn a_family_is_found_by_its_name_not_its_file_name() {
    // The fixture file is SourceCodePro-VariableFont_wght.ttf.
    let mut book = fonts();
    let found = ink(&resolve(&mut book, "Source Code Pro", false));
    let fallback = ink(&resolve(&mut book, "Cascadia Mono", false));
    assert_ne!(found, fallback);
}

#[test]
fn family_names_match_ignoring_case_and_spaces() {
    let mut book = fonts();
    let exact = ink(&resolve(&mut book, "Source Code Pro", false));
    assert_eq!(ink(&resolve(&mut book, "sourcecodepro", false)), exact);
}

#[test]
fn bold_sets_a_variable_family_to_its_bold_weight() {
    let mut book = fonts();
    let regular = ink(&resolve(&mut book, "Source Code Pro", false));
    let bold = ink(&resolve(&mut book, "Source Code Pro", true));
    assert!(bold > regular * 1.2, "bold {bold}, regular {regular}");
}

#[test]
fn unknown_families_fall_back_to_a_system_font() {
    let mut book = fonts();
    let unknown = ink(&resolve(&mut book, "No Such Font", false));
    assert_eq!(unknown, ink(&resolve(&mut book, "Cascadia Mono", false)));
}

#[test]
fn the_family_list_is_sorted_without_duplicates() {
    assert_eq!(fonts().families(), ["Cascadia Mono", "Source Code Pro"]);
}

#[test]
fn no_font_folders_means_no_font() {
    let mut book = FontBook::new(vec![]);
    assert!(book.resolve(&["Arial".into()], false).is_none());
    assert!(book.families().is_empty());
}

#[test]
fn a_sample_is_drawn_in_the_family_asked_for() {
    let mut book = fonts();
    let code = book.sample("Source Code Pro", "Ag 12", 24.0).unwrap();
    let mono = book.sample("Cascadia Mono", "Ag 12", 24.0).unwrap();
    assert!(code.width() > 0 && code.pixels().any(|p| p.0[0] == 255));
    assert_ne!(code, mono);
}

#[test]
fn a_family_that_is_not_installed_has_no_sample() {
    // No fallback: the picker must not show one face under another's name.
    assert!(fonts().sample("Arial", "Ag", 24.0).is_none());
}

/// Windows families whose file names are nothing like their names:
/// SegUIVar.ttf and bahnschrift.ttf set a weight axis for bold; Segoe UI and
/// Arial keep bold in a file of its own (segoeuib.ttf, arialbd.ttf). Skipped
/// where they are not installed.
#[test]
fn windows_families_resolve_by_name_bold_included() {
    let mut book = FontBook::system();
    let fallback = ink(&resolve(&mut book, "Segoe UI", false));
    for family in ["Segoe UI Variable", "Bahnschrift", "Segoe UI", "Arial"] {
        if !book.families().iter().any(|f| f == family) {
            eprintln!("{family} is not installed; skipped");
            continue;
        }
        let regular = ink(&resolve(&mut book, family, false));
        let bold = ink(&resolve(&mut book, family, true));
        if family != "Segoe UI" {
            assert_ne!(regular, fallback, "{family} fell back");
        }
        assert!(
            bold > regular * 1.1,
            "{family}: bold {bold}, regular {regular}"
        );
    }
}
