//! Integration: finding the Vendor App in a process list and deciding about
//! its autostart, against made-up process lists and `schtasks` output.

use std::path::PathBuf;

use aioscreenlite::vendor::{
    offer_autostart_off, parse_task_status, vendor_processes, Autostart, Process, JLD, VENDOR_APP,
};

fn process(pid: u32, name: &str, path: Option<&str>) -> Process {
    Process {
        pid,
        name: name.to_owned(),
        path: path.map(PathBuf::from),
    }
}

#[test]
fn the_vendor_app_and_its_helpers_are_found_by_name_or_folder() {
    let list = [
        process(4, "System", None),
        process(1200, "explorer.exe", Some(r"C:\Windows\explorer.exe")),
        // The main process and an Electron helper, both named after the app.
        process(
            5100,
            "LOVINGCOOL MONITOR.exe",
            Some(r"C:\Program Files\LOVINGCOOL MONITOR\LOVINGCOOL MONITOR.exe"),
        ),
        process(5104, "LOVINGCOOL MONITOR.exe", None),
        // Something else living in its folder, path in another case.
        process(
            5200,
            "updater.exe",
            Some(r"c:\program files\lovingcool monitor\resources\updater.exe"),
        ),
        // A folder that only starts with the same name is not it.
        process(
            6000,
            "tool.exe",
            Some(r"C:\Program Files\LOVINGCOOL MONITOR Tools\tool.exe"),
        ),
        process(
            7000,
            "aioscreenlite.exe",
            Some(r"C:\Users\me\AppData\Local\AIOScreenLite\aioscreenlite.exe"),
        ),
    ];
    assert_eq!(vendor_processes(&VENDOR_APP, &list), vec![5100, 5104, 5200]);
}

#[test]
fn a_pc_without_the_vendor_app_finds_nothing() {
    let list = [
        process(4, "System", None),
        process(1200, "explorer.exe", Some(r"C:\Windows\explorer.exe")),
        process(
            8000,
            "Monitor.exe",
            Some(r"C:\Program Files\Other\Monitor.exe"),
        ),
    ];
    assert!(vendor_processes(&VENDOR_APP, &list).is_empty());
    assert!(vendor_processes(&VENDOR_APP, &[]).is_empty());
}

#[test]
fn the_logon_task_state_reads_from_schtasks_output() {
    assert_eq!(
        parse_task_status("\"\\LOVINGCOOL_MONITOR_INTERNAL\",\"N/A\",\"Ready\"\r\n"),
        Autostart::Enabled
    );
    assert_eq!(
        parse_task_status("\r\n\"\\LOVINGCOOL_MONITOR_INTERNAL\",\"N/A\",\"Disabled\"\r\n"),
        Autostart::Disabled
    );
    assert_eq!(
        parse_task_status(
            "\"\\LOVINGCOOL_MONITOR_INTERNAL\",\"12/13/2026 9:00:00 AM\",\"Running\""
        ),
        Autostart::Enabled
    );
    assert_eq!(parse_task_status(""), Autostart::Missing);
}

#[test]
fn turning_the_autostart_off_is_offered_once_and_only_while_it_is_on() {
    assert!(offer_autostart_off(Autostart::Enabled, false));
    assert!(
        !offer_autostart_off(Autostart::Enabled, true),
        "asked before"
    );
    assert!(!offer_autostart_off(Autostart::Disabled, false));
    assert!(!offer_autostart_off(Autostart::Missing, false));
}

#[test]
fn a_path_with_a_multibyte_character_at_the_folder_length_is_not_a_crash() {
    // "C:\Program Files\LOVINGCOOL MONITOR" is 35 bytes; put "é" across byte 35.
    let list = [process(
        7000,
        "app.exe",
        Some(r"C:\Users\someone\AppData\Local\Proé\app.exe"),
    )];
    assert!(vendor_processes(&VENDOR_APP, &list).is_empty());
}

#[test]
fn each_vendor_app_is_told_from_the_other() {
    let list = [
        process(1, "LOVINGCOOL MONITOR.exe", None),
        process(2, "Jungle Leopard Display.exe", None),
        process(
            3,
            "helper.exe",
            Some(r"C:\Program Files\Jungle Leopard Display\resources\helper.exe"),
        ),
        process(4, "aioscreenlite.exe", None),
    ];
    assert_eq!(vendor_processes(&JLD, &list), [2, 3]);
    assert_eq!(vendor_processes(&VENDOR_APP, &list), [1]);
}
