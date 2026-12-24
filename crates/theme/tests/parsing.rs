//! Theme parsing regression tests over Themes copied from the Vendor App's
//! library (`tests/fixtures/library/themes`). A summary of every fixture is
//! compared with `tests/golden/library.txt`; run with `UPDATE_GOLDEN=1` to
//! rewrite it after an intended change, then review the diff.

use std::fmt::Write as _;
use std::path::PathBuf;

use aioscreen_theme::{find, Library, MediaKind, Theme, WidgetKind};

fn library() -> Library {
    Library::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/library"))
}

fn summary(themes: &[Theme]) -> String {
    let mut out = String::new();
    for t in themes {
        let bg = match &t.background.media {
            Some(m) => format!("{:?} {}", m.kind, m.path),
            None => "none".to_owned(),
        };
        let p = t.background.placement;
        writeln!(
            out,
            "{} \"{}\" {}x{} bg={bg} at {:.2},{:.2} size {:.2}x{:.2}%",
            t.id, t.label, t.width, t.height, p.x, p.y, p.width, p.height
        )
        .unwrap();
        for w in &t.widgets {
            if w.kind == WidgetKind::Other {
                continue;
            }
            writeln!(
                out,
                "  {:?} src={:?} text={:?} at {:.1},{:.1} x{:.3} {:?} {:?} {}px bold={} color={},{},{},{} shadow={} fmt={:?} dec={} hide_unit={}",
                w.kind, w.source, w.text, w.x, w.y, w.scale, w.align, w.font_families, w.font_size,
                w.bold, w.color.r, w.color.g, w.color.b, w.color.a,
                w.shadow.map_or("none".to_owned(), |s| format!("{},{}/{},{},{},{}", s.offset_x, s.offset_y, s.color.r, s.color.g, s.color.b, s.color.a)),
                w.format, w.decimals, w.hide_unit
            )
            .unwrap();
        }
    }
    out
}

#[test]
fn library_fixtures_match_golden_summary() {
    let themes = library().themes().expect("library");
    let actual = summary(&themes);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/library.txt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).expect("golden file; run with UPDATE_GOLDEN=1");
    assert_eq!(actual.replace("\r\n", "\n"), expected.replace("\r\n", "\n"));
}

#[test]
fn broken_files_are_skipped_not_fatal() {
    let themes = library().themes().unwrap();
    assert_eq!(themes.len(), 7, "the 7 valid fixtures, not 99_broken.json");
}

#[test]
fn only_themes_matching_the_lcd_resolution_are_listed() {
    let themes = library().themes_for(2400, 1080).unwrap();
    // In file-number order: 17, 22, 30, 39, 41, 46.
    let labels: Vec<_> = themes.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Ichigo",
            "Yamamoto",
            "太空",
            "Sukuna",
            "Space",
            "WatchingUniverse"
        ]
    );
    assert!(themes.iter().all(|t| (t.width, t.height) == (2400, 1080)));
}

#[test]
fn a_static_image_theme_and_a_video_theme_are_told_apart() {
    let themes = library().themes().unwrap();
    let space = find(&themes, "space").unwrap();
    let media = space.background.media.as_ref().unwrap();
    assert_eq!(media.kind, MediaKind::Image);
    assert_eq!(
        media.path,
        "media/image/ht_853f8598cc171e48a3b658696a67815d.jpg"
    );
    assert!(space.widgets.is_empty());

    let yamamoto = find(&themes, "Yamamoto").unwrap();
    assert_eq!(
        yamamoto.background.media.as_ref().unwrap().kind,
        MediaKind::Video
    );
    assert_eq!(yamamoto.widgets.len(), 3);

    let watching = find(&themes, "WatchingUniverse").unwrap();
    let gif = watching.background.media.as_ref().unwrap().kind;
    assert_eq!(gif, MediaKind::Animation);
    assert!(gif.moves() && MediaKind::Video.moves() && !MediaKind::Image.moves());
}

#[test]
fn clock_widgets_keep_their_styling() {
    let themes = library().themes().unwrap();
    let theme = find(&themes, "WatchingUniverse").unwrap();
    let clocks: Vec<_> = theme
        .widgets
        .iter()
        .filter(|w| w.source.as_deref() == Some("time_current"))
        .collect();
    assert_eq!(clocks.len(), 2);
    assert_eq!(clocks[0].format.as_deref(), Some("h:mm"));
    assert_eq!(clocks[0].font_size, 104.0);
    assert_eq!(clocks[0].font_families, ["Cascadia Mono"]);
    assert!(clocks[0].shadow.is_some());
}

#[test]
fn unknown_theme_names_are_reported() {
    let themes = library().themes().unwrap();
    assert!(find(&themes, "nope").is_err());
}

#[test]
fn a_huge_background_zoom_is_bounded_not_an_out_of_memory_abort() {
    use aioscreen_theme::{parse_theme, MAX_PLACEMENT_PERCENT};
    let json = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/library/themes/41_2400_1080_Space.json"),
    )
    .unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let config = &mut value["bgConfig"];
    config["width"] = 5000.0.into();
    config["height"] = 5000.0.into();
    config["x"] = (-90000.0).into();
    let theme = parse_theme(&value.to_string()).unwrap();
    let p = theme.background.placement;
    assert_eq!(
        (p.width, p.height),
        (MAX_PLACEMENT_PERCENT, MAX_PLACEMENT_PERCENT)
    );
    assert_eq!(p.x, -MAX_PLACEMENT_PERCENT);
}

#[test]
fn progress_bars_parse_with_their_geometry_colours_source_and_range() {
    use aioscreen_theme::{Bar, BarFill, Rgba};
    let themes = library().themes().unwrap();
    let theme = find(&themes, "WatchingUniverse").unwrap();
    let ram = theme
        .widgets
        .iter()
        .find(|w| matches!(w.kind, WidgetKind::Progress(_)))
        .expect("the RAM bar");
    assert_eq!(ram.source.as_deref(), Some("memLayout_utilization"));
    assert_eq!((ram.x, ram.y, ram.scale), (1599.0, 962.0, 1.0));
    let rgba = |r, g, b, a| Rgba { r, g, b, a };
    assert_eq!(
        ram.kind,
        WidgetKind::Progress(Bar {
            width: 300.0,
            height: 12.0,
            radius: 6.0,
            range: (0.0, 100.0),
            trail: rgba(255, 255, 255, 46),
            fill: BarFill::Gradient(rgba(191, 233, 255, 255), rgba(63, 182, 255, 255)),
            border: None,
        })
    );
}

fn one_bar(style: &str) -> WidgetKind {
    let json = format!(
        r#"{{"id":"t","deviceWidth":400,"deviceHeight":100,"children":[
            {{"type":"progress","children":{{"dataSource":"memLayout_utilization",{style}}}}}]}}"#
    );
    aioscreen_theme::parse_theme(&json).unwrap().widgets[0].kind
}

#[test]
fn a_single_colour_bar_fills_with_its_first_colour_and_a_border_is_kept() {
    let WidgetKind::Progress(bar) = one_bar(
        r#""borderBgType":"single","borderBgColor":["255,0,0,1","0,0,255,1"],
           "borderWidth":2,"borderColor":"0,255,0,1","dataRange":[20,60]"#,
    ) else {
        panic!("not a bar")
    };
    let red = aioscreen_theme::Rgba {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    assert_eq!(bar.fill, aioscreen_theme::BarFill::Gradient(red, red));
    let border = bar.border.expect("border");
    assert_eq!((border.width, border.color.g), (2.0, 255));
    assert_eq!(bar.range, (20.0, 60.0));
    assert_eq!(bar.fill_of(40.0), 0.5);
    assert_eq!(bar.fill_of(0.0), 0.0);
    assert_eq!(bar.fill_of(99.0), 1.0);
}

#[test]
fn a_rotated_bar_is_not_drawn_yet() {
    assert_eq!(one_bar(r#""rotate":90,"width":300"#), WidgetKind::Other);
}

#[test]
fn a_bar_with_no_fill_type_is_single_coloured_as_in_the_vendor_app() {
    let WidgetKind::Progress(bar) = one_bar(r#""borderBgColor":["255,0,0,1","0,0,255,1"]"#) else {
        panic!("not a bar")
    };
    let red = aioscreen_theme::Rgba {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    assert_eq!(bar.fill, aioscreen_theme::BarFill::Gradient(red, red));
}

#[test]
fn a_cut_bar_is_ten_steps_fading_from_the_first_colour_into_the_second() {
    let WidgetKind::Progress(bar) =
        one_bar(r#""borderBgType":"cut","borderBgColor":["255,0,0,0.3","0,0,255,1"]"#)
    else {
        panic!("not a bar")
    };
    let aioscreen_theme::BarFill::Steps(steps) = bar.fill else {
        panic!("not steps")
    };
    // The colours' own alpha is dropped; the step sets it.
    let alphas: Vec<u8> = steps.iter().map(|c| c.a).collect();
    assert_eq!(alphas, [255, 230, 204, 179, 153, 128, 153, 179, 204, 230]);
    assert!(steps[..5].iter().all(|c| (c.r, c.b) == (255, 0)));
    assert!(steps[5..].iter().all(|c| (c.r, c.b) == (0, 255)));
}

#[test]
fn a_square_theme_fits_a_square_panel_of_another_size() {
    let root = std::env::temp_dir().join(format!("aioscreen-square-{}", std::process::id()));
    std::fs::create_dir_all(root.join("themes")).unwrap();
    for (n, w, h) in [(1, 480, 480), (2, 320, 320), (3, 320, 480), (4, 360, 360)] {
        std::fs::write(
            root.join("themes").join(format!("{n}_{w}_{h}.json")),
            format!(r#"{{"deviceWidth":{w},"deviceHeight":{h},"id":"{w}x{h}","label":"{w}x{h}"}}"#),
        )
        .unwrap();
    }
    let fitting = |w, h| -> Vec<String> {
        let themes = Library::new(&root).themes_for(w, h).unwrap();
        themes.into_iter().map(|t| t.id).collect()
    };
    let (fan, portrait, landscape) = (fitting(360, 360), fitting(320, 480), fitting(640, 960));
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(fan, ["480x480", "320x320", "360x360"]);
    assert_eq!(portrait, ["320x480"]);
    assert!(
        landscape.is_empty(),
        "only square Themes scale: {landscape:?}"
    );
}
