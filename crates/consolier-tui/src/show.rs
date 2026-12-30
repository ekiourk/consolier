//! Values of a table column as an age, a size or a status.

use consolier_spec::Show;
use ratatui::style::Style;
use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::theme;

/// Clocks differ a little; a time this many seconds ahead is still "now".
const CLOCK_SKEW: f64 = 60.0;

/// The value as it is shown, or `None` to show it unchanged. `now` is in
/// seconds since 1970.
pub fn text(show: Show, value: &Value, now: f64) -> Option<String> {
    match show {
        Show::Age => Some(age(now - seconds(value)?)),
        Show::Size => size(value.as_f64()?),
        Show::Status => None,
    }
}

/// What rows are sorted by, if not by the value itself.
pub fn sort_key(show: Show, value: &Value, now: f64) -> Option<f64> {
    match show {
        Show::Age => Some(now - seconds(value)?),
        Show::Size | Show::Status => None,
    }
}

/// The color of a cell, for those that have one.
pub fn style(show: Show, text: &str) -> Option<Style> {
    let token = match show {
        Show::Status => meaning(&text.trim().to_lowercase())?,
        Show::Age | Show::Size => return None,
    };
    Some(theme::token_style(token))
}

/// The time in seconds since 1970. Without a time zone it is taken as UTC.
fn seconds(value: &Value) -> Option<f64> {
    let Value::String(text) = value else {
        return value.as_f64();
    };
    // The sql connector writes "2026-12-30 10:00:00 UTC", or no zone at all.
    let text = text.trim();
    let text = text.strip_suffix(" UTC").unwrap_or(text);
    let text = text.replacen(' ', "T", 1);
    let time = OffsetDateTime::parse(&text, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{text}Z"), &Rfc3339));
    Some(time.ok()?.unix_timestamp_nanos() as f64 / 1e9)
}

fn age(seconds: f64) -> String {
    if seconds < -CLOCK_SKEW {
        return format!("in {}", age(-seconds));
    }
    let seconds = seconds.max(0.0) as u64;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

fn size(bytes: f64) -> Option<String> {
    if bytes < 0.0 {
        return None;
    }
    if bytes < 1000.0 {
        return Some(format!("{bytes:.0} B"));
    }
    let mut size = bytes;
    let mut units = ["kB", "MB", "GB", "TB", "PB"].into_iter();
    let mut unit = "B";
    // 999.95 would be rounded to 1000.0.
    while size >= 999.95
        && let Some(next) = units.next()
    {
        size /= 1000.0;
        unit = next;
    }
    Some(format!("{size:.1} {unit}"))
}

/// The theme token for a status in lower case.
fn meaning(status: &str) -> Option<&'static str> {
    Some(match status {
        "active" | "available" | "bound" | "completed" | "connected" | "healthy" | "ok"
        | "online" | "passed" | "ready" | "running" | "succeeded" | "success" | "synced" | "up" => {
            "ok"
        }
        "activating" | "containercreating" | "deactivating" | "degraded" | "paused" | "pending"
        | "podinitializing" | "progressing" | "queued" | "reloading" | "restarting"
        | "starting" | "stopping" | "terminating" | "unknown" | "waiting" | "warn" | "warning" => {
            "warn"
        }
        "critical" | "crashed" | "dead" | "disconnected" | "down" | "evicted" | "fail"
        | "failed" | "failure" | "lost" | "offline" | "oomkilled" | "outofsync" | "unhealthy"
        | "unreachable" => "fail",
        // Such as Kubernetes' ErrImagePull, ImagePullBackOff and
        // CreateContainerConfigError.
        _ if status.starts_with("err")
            || status.ends_with("error")
            || status.ends_with("backoff") =>
        {
            "fail"
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// 2026-12-30T12:00:00Z
    const NOW: f64 = 1_798_632_000.0;

    fn age(value: Value) -> Option<String> {
        text(Show::Age, &value, NOW)
    }

    fn size(value: Value) -> Option<String> {
        text(Show::Size, &value, NOW)
    }

    #[test]
    fn age_uses_the_largest_unit() {
        assert_eq!(age(json!("2026-12-30T11:59:18Z")).unwrap(), "42s");
        assert_eq!(age(json!("2026-12-30T11:47:10Z")).unwrap(), "12m");
        assert_eq!(age(json!("2026-12-30T06:30:00Z")).unwrap(), "5h");
        assert_eq!(age(json!("2026-12-27T11:00:00Z")).unwrap(), "3d");
        assert_eq!(age(json!("2025-12-30T12:00:00Z")).unwrap(), "365d");
    }

    #[test]
    fn age_reads_the_usual_ways_to_write_a_time() {
        assert_eq!(age(json!("2026-12-30T12:00:00.5+02:00")).unwrap(), "1h");
        assert_eq!(age(json!("2026-12-30T12:00:00+02:00")).unwrap(), "2h");
        assert_eq!(age(json!(1_798_624_800)).unwrap(), "2h");
        // As the sql connector writes them.
        assert_eq!(age(json!("2026-12-30 10:00:00 UTC")).unwrap(), "2h");
        assert_eq!(age(json!("2026-12-30 10:00:00")).unwrap(), "2h");
    }

    #[test]
    fn time_in_the_future_says_so() {
        assert_eq!(age(json!("2027-01-09T13:00:00Z")).unwrap(), "in 10d");
    }

    #[test]
    fn clock_that_is_slightly_ahead_is_not_the_future() {
        assert_eq!(age(json!("2026-12-30T12:00:03Z")).unwrap(), "0s");
    }

    #[test]
    fn what_is_not_a_time_has_no_age() {
        for value in [
            json!("yesterday"),
            json!(""),
            json!(null),
            json!(true),
            json!("•••"),
        ] {
            assert_eq!(age(value), None);
        }
    }

    #[test]
    fn size_uses_the_largest_unit() {
        assert_eq!(size(json!(0)).unwrap(), "0 B");
        assert_eq!(size(json!(999)).unwrap(), "999 B");
        assert_eq!(size(json!(1_400_000_000_u64)).unwrap(), "1.4 GB");
        assert_eq!(size(json!(40_000)).unwrap(), "40.0 kB");
    }

    #[test]
    fn size_just_below_a_unit_is_not_a_thousand_of_the_smaller_one() {
        assert_eq!(size(json!(999_960)).unwrap(), "1.0 MB");
    }

    #[test]
    fn what_is_not_a_number_of_bytes_has_no_size() {
        for value in [json!("512Mi"), json!(null), json!(-1), json!([1])] {
            assert_eq!(size(value), None);
        }
    }

    #[test]
    fn older_sorts_after_newer() {
        let key = |time: &str| sort_key(Show::Age, &json!(time), NOW).unwrap();
        assert!(key("2026-12-30T10:00:00Z") < key("2026-12-29T10:00:00Z"));
    }

    #[test]
    fn status_words_have_the_color_of_what_they_mean() {
        let of = |word| style(Show::Status, word);
        assert_eq!(of("Running"), Some(theme::token_style("ok")));
        assert_eq!(of("Pending"), Some(theme::token_style("warn")));
        assert_eq!(of("failed"), Some(theme::token_style("fail")));
        assert_eq!(of("CrashLoopBackOff"), Some(theme::token_style("fail")));
        assert_eq!(of("ErrImagePull"), Some(theme::token_style("fail")));
    }

    #[test]
    fn other_words_have_no_color() {
        assert_eq!(style(Show::Status, "blue-green"), None);
        assert_eq!(style(Show::Age, "Running"), None);
    }
}
