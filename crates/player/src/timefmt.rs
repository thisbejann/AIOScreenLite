//! The subset of day.js format tokens the Vendor App's clock widgets use.

use crate::LocalTime;

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Formats `time` with day.js tokens: `YYYY YY MMMM MMM MM M DD D dddd ddd HH H
/// hh h mm m ss s A a`. Text in `[brackets]` is literal, as in day.js.
pub fn format_time(time: &LocalTime, format: &str) -> String {
    const TOKENS: [&str; 21] = [
        "YYYY", "MMMM", "dddd", "YY", "MMM", "MM", "DD", "ddd", "HH", "hh", "mm", "ss", "M", "D",
        "H", "h", "m", "s", "A", "a", "d",
    ];
    let hour12 = match time.hour % 12 {
        0 => 12,
        h => h,
    };
    let mut out = String::new();
    let mut rest = format;
    'next: while !rest.is_empty() {
        if let Some(inner) = rest.strip_prefix('[') {
            if let Some(end) = inner.find(']') {
                out.push_str(&inner[..end]);
                rest = &inner[end + 1..];
                continue;
            }
        }
        for token in TOKENS {
            if let Some(after) = rest.strip_prefix(token) {
                match token {
                    "YYYY" => out.push_str(&format!("{:04}", time.year)),
                    "YY" => out.push_str(&format!("{:02}", time.year.rem_euclid(100))),
                    "MMMM" => out.push_str(MONTHS[(time.month as usize).clamp(1, 12) - 1]),
                    "MMM" => out.push_str(&MONTHS[(time.month as usize).clamp(1, 12) - 1][..3]),
                    "MM" => out.push_str(&format!("{:02}", time.month)),
                    "M" => out.push_str(&time.month.to_string()),
                    "DD" => out.push_str(&format!("{:02}", time.day)),
                    "D" => out.push_str(&time.day.to_string()),
                    "dddd" => out.push_str(DAYS[time.weekday as usize]),
                    "ddd" => out.push_str(&DAYS[time.weekday as usize][..3]),
                    "d" => out.push_str(&time.weekday.to_string()),
                    "HH" => out.push_str(&format!("{:02}", time.hour)),
                    "H" => out.push_str(&time.hour.to_string()),
                    "hh" => out.push_str(&format!("{hour12:02}")),
                    "h" => out.push_str(&hour12.to_string()),
                    "mm" => out.push_str(&format!("{:02}", time.minute)),
                    "m" => out.push_str(&time.minute.to_string()),
                    "ss" => out.push_str(&format!("{:02}", time.second)),
                    "s" => out.push_str(&time.second.to_string()),
                    "A" => out.push_str(if time.hour < 12 { "AM" } else { "PM" }),
                    "a" => out.push_str(if time.hour < 12 { "am" } else { "pm" }),
                    _ => {}
                }
                rest = after;
                continue 'next;
            }
        }
        let mut chars = rest.chars();
        out.extend(chars.next());
        rest = chars.as_str();
    }
    out
}
