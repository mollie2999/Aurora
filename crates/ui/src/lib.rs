//! The design system. Pages and extensions should take colors and sizes from
//! [`Theme`] and build with [`widgets`], so a theme change restyles everything.

pub mod brand;
pub mod emoji;
pub mod icons;
pub mod native;
pub mod native_style;
pub mod steam_style;
pub mod steam_text;
pub mod theme;
pub mod widgets;

pub use theme::{CustomFonts, Theme, WeightPreset, WidgetStyle, install_fonts, install_fonts_for_theme, install_fonts_with};

use i18n::t;

/// The active theme asks for the look of the Steam desktop client.
pub fn steam(t: &Theme) -> bool {
    t.widget_style == WidgetStyle::Steam
}

/// [`steam`] for code that has the context but no theme.
pub fn steam_in(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<WidgetStyle>(egui::Id::NULL)) == Some(WidgetStyle::Steam)
}

/// Format minutes as "12.5 hrs" / "45 min".
pub fn playtime(minutes: u64) -> String {
    if minutes < 60 {
        t!("{n} min", n = minutes)
    } else {
        t!("{n} hrs", n = i18n::decimal(minutes as f64 / 60.0, 1))
    }
}

/// Format bytes as "12.3 GB".
pub fn bytes(n: u64) -> String {
    in_units(n, |v| i18n::decimal(v, 1))
}

/// [`bytes`] with `most` decimals and no zeros after them, as Steam has it: "1.36 GB", "50 GB".
pub fn bytes_short(n: u64, most: usize) -> String {
    in_units(n, |v| {
        let text = i18n::decimal(v, most);
        text.trim_end_matches('0').trim_end_matches(['.', ',']).to_owned()
    })
}

fn in_units(n: u64, number: impl Fn(f64) -> String) -> String {
    let units = [t!("B"), t!("KB"), t!("MB"), t!("GB"), t!("TB")];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} {}", units[0]) } else { format!("{} {}", number(v), units[i]) }
}

/// "3 days ago" style relative time from a unix timestamp.
pub fn ago(unix: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let s = now.saturating_sub(unix);
    match s {
        0..60 => t!("just now").to_string(),
        60..3600 => t!("{n} min ago", n = s / 60),
        3600..86400 => t!("{n} hr ago", n = s / 3600),
        86400..2_592_000 => t!("{n} days ago", n = s / 86400),
        2_592_000..31_536_000 => t!("{n} months ago", n = s / 2_592_000),
        _ => t!("{n} years ago", n = s / 31_536_000),
    }
}

/// A wall-clock time (seconds since 1970 read as UTC) as a date and time,
/// e.g. "13 Jan 2025, 7:17 AM" in English or "13 янв. 2025, 07:17" in Russian.
pub fn date_time(unix: u64) -> String {
    let s = unix % 86_400;
    let (h, m) = (s / 3600, (s / 60) % 60);
    let time = if i18n::language().code() == "en" {
        format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
    } else {
        format!("{h:02}:{m:02}")
    };
    format!("{}, {time}", date(unix))
}

/// A Unix timestamp as a Gregorian (year, month, day) in UTC.
pub fn calendar_date(unix: u64) -> (i64, u32, u32) {
    let days = (unix / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

/// A unix time as a short date, e.g. "7 Oct 2026" (UTC, month names translated).
pub fn date(unix: u64) -> String {
    let (y, m, d) = calendar_date(unix);
    let months = [t!("Jan"), t!("Feb"), t!("Mar"), t!("Apr"), t!("May"), t!("Jun"), t!("Jul"), t!("Aug"), t!("Sep"), t!("Oct"), t!("Nov"), t!("Dec")];
    let month = months[(m - 1) as usize];
    // Chinese goes from the largest unit to the smallest: 2026年10月7日.
    if i18n::language() == i18n::Lang::Chinese { format!("{y}年{month}{d}日") } else { format!("{d} {month} {y}") }
}

#[cfg(test)]
mod calendar_tests {
    #[test]
    fn calendar_handles_epoch_leap_day_and_year_boundary() {
        assert_eq!(super::calendar_date(0), (1970, 1, 1));
        assert_eq!(super::calendar_date(1_582_934_400), (2020, 2, 29));
        assert_eq!(super::calendar_date(1_767_225_599), (2025, 12, 31));
        assert_eq!(super::calendar_date(1_767_225_600), (2026, 1, 1));
    }

    #[test]
    fn chinese_dates_start_with_the_year() {
        i18n::set_language(i18n::Lang::Chinese);
        let date = super::date(1_582_934_400);
        i18n::set_language(i18n::Lang::English);
        assert_eq!(date, "2020年2月29日");
        assert_eq!(super::date(1_582_934_400), "29 Feb 2020");
        // In this test, because another one would meet the language of this one.
        let gb = |n: f64| (n * 1_073_741_824.0) as u64;
        assert_eq!([gb(50.0), gb(1.364), gb(82.4), 700].map(|n| super::bytes_short(n, 2)), ["50 GB", "1.36 GB", "82.4 GB", "700 B"]);
        assert_eq!([gb(50.0), gb(1.364), gb(82.4), 700].map(super::bytes), ["50.0 GB", "1.4 GB", "82.4 GB", "700 B"]);
    }
}
