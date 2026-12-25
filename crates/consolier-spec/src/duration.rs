use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

const NANOS_PER_SEC: u128 = 1_000_000_000;

/// Unit spellings accepted in decks, in nanoseconds. A month is 30.44 days
/// and a year 365.25 days.
fn unit_nanos(unit: &str) -> Option<u128> {
    Some(match unit {
        "nanos" | "nsec" | "ns" => 1,
        "usec" | "us" | "µs" => 1_000,
        "millis" | "msec" | "ms" => 1_000_000,
        "seconds" | "second" | "secs" | "sec" | "s" => NANOS_PER_SEC,
        "minutes" | "minute" | "mins" | "min" | "m" => 60 * NANOS_PER_SEC,
        "hours" | "hour" | "hrs" | "hr" | "h" => 3_600 * NANOS_PER_SEC,
        "days" | "day" | "d" => 86_400 * NANOS_PER_SEC,
        "weeks" | "week" | "wks" | "wk" | "w" => 604_800 * NANOS_PER_SEC,
        "months" | "month" | "M" => 2_630_016 * NANOS_PER_SEC,
        "years" | "year" | "yrs" | "yr" | "y" => 31_557_600 * NANOS_PER_SEC,
        _ => return None,
    })
}

/// Split off the leading characters matching `pred`.
fn take_while(s: &str, pred: impl Fn(char) -> bool) -> (&str, &str) {
    s.split_at(s.find(|c| !pred(c)).unwrap_or(s.len()))
}

/// Parse `5s`, `2m30s`, `1h 30min`, `1.5h`: one or more numbers, each with a
/// unit, added together. A bare `0` is the only number that needs no unit.
fn parse_duration(s: &str) -> Result<Duration, String> {
    let mut rest = s.trim();
    if rest.is_empty() {
        return Err("value was empty".into());
    }
    if rest == "0" {
        return Ok(Duration::ZERO);
    }
    let too_large = || "number is too large".to_string();
    let mut total: u128 = 0;
    while !rest.is_empty() {
        let (whole, after) = take_while(rest, |c| c.is_ascii_digit());
        if whole.is_empty() {
            return Err(format!("expected a number at {rest:?}"));
        }
        let (fraction, after) = match after.strip_prefix('.') {
            Some(after) => take_while(after, |c| c.is_ascii_digit()),
            None => ("0", after),
        };
        if fraction.is_empty() {
            return Err(format!("expected digits after the point at {rest:?}"));
        }
        let (unit, after) = take_while(after.trim_start(), char::is_alphabetic);
        if unit.is_empty() {
            return Err(format!(
                "time unit needed, for example {whole}s or {whole}ms"
            ));
        }
        let nanos = unit_nanos(unit).ok_or_else(|| {
            format!(
                "unknown time unit {unit:?}, supported units: ns, us, ms, s, m, h, d, w, M (months), y"
            )
        })?;

        let whole: u128 = whole.parse().map_err(|_| too_large())?;
        let scale = 10u128
            .checked_pow(fraction.len() as u32)
            .ok_or_else(too_large)?;
        let fraction: u128 = fraction.parse().map_err(|_| too_large())?;
        let fraction = fraction.checked_mul(nanos).ok_or_else(too_large)?;
        if fraction % scale != 0 {
            return Err("values below 1ns are not supported".into());
        }
        total = whole
            .checked_mul(nanos)
            .and_then(|n| n.checked_add(fraction / scale))
            .and_then(|n| n.checked_add(total))
            .ok_or_else(too_large)?;
        rest = after.trim_start();
    }
    let secs = u64::try_from(total / NANOS_PER_SEC).map_err(|_| too_large())?;
    Ok(Duration::new(secs, (total % NANOS_PER_SEC) as u32))
}

/// The inverse of [`parse_duration`]: `1h 30m`, `250ms`, `0s`.
fn format_duration(d: Duration) -> String {
    let (secs, nanos) = (d.as_secs(), u64::from(d.subsec_nanos()));
    let parts: Vec<String> = [
        (secs / 3_600, "h"),
        (secs / 60 % 60, "m"),
        (secs % 60, "s"),
        (nanos / 1_000_000, "ms"),
        (nanos / 1_000 % 1_000, "us"),
        (nanos % 1_000, "ns"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, unit)| format!("{n}{unit}"))
    .collect();
    if parts.is_empty() {
        "0s".into()
    } else {
        parts.join(" ")
    }
}

/// A duration written the human way: `5s`, `2m30s`, `1h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HumanDuration(pub Duration);

impl<'de> Deserialize<'de> for HumanDuration {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        parse_duration(&s)
            .map(HumanDuration)
            .map_err(|e| serde::de::Error::custom(format!("invalid duration {s:?}: {e}")))
    }
}

impl Serialize for HumanDuration {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format_duration(self.0))
    }
}

impl schemars::JsonSchema for HumanDuration {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Duration".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "duration, e.g. \"5s\", \"2m30s\", \"1h\"",
        })
    }
}

/// How often a view refreshes: `manual` or a duration such as `5s`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Refresh {
    #[default]
    Manual,
    Every(HumanDuration),
}

impl<'de> Deserialize<'de> for Refresh {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s == "manual" {
            return Ok(Refresh::Manual);
        }
        parse_duration(&s)
            .map(|d| Refresh::Every(HumanDuration(d)))
            .map_err(|e| {
                serde::de::Error::custom(format!("refresh must be \"manual\" or a duration: {e}"))
            })
    }
}

impl Serialize for Refresh {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Refresh::Manual => s.serialize_str("manual"),
            Refresh::Every(d) => d.serialize(s),
        }
    }
}

impl schemars::JsonSchema for Refresh {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Refresh".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "\"manual\" or a duration, e.g. \"5s\"",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unit_spelling_parses() {
        let nanos = Duration::from_nanos;
        let secs = Duration::from_secs;
        for (spellings, expected) in [
            ("nanos nsec ns", nanos(2)),
            ("usec us µs", nanos(2_000)),
            ("millis msec ms", nanos(2_000_000)),
            ("seconds second secs sec s", secs(2)),
            ("minutes minute mins min m", secs(120)),
            ("hours hour hrs hr h", secs(7_200)),
            ("days day d", secs(172_800)),
            ("weeks week wks wk w", secs(1_209_600)),
            ("months month M", secs(5_260_032)),
            ("years year yrs yr y", secs(63_115_200)),
        ] {
            for unit in spellings.split(' ') {
                assert_eq!(parse_duration(&format!("2{unit}")), Ok(expected), "{unit}");
            }
        }
    }

    #[test]
    fn combined_spaced_and_fractional_values_parse() {
        for (text, millis) in [
            ("0", 0),
            ("2m30s", 150_000),
            ("1h 30min", 5_400_000),
            (" 5 s ", 5_000),
            ("4.2s", 4_200),
            ("1.5h", 5_400_000),
        ] {
            assert_eq!(
                parse_duration(text),
                Ok(Duration::from_millis(millis)),
                "{text:?}"
            );
        }
    }

    #[test]
    fn malformed_values_are_errors() {
        for text in [
            "",
            "  ",
            "5",
            "s",
            "-5s",
            "+5s",
            "5x",
            "5S",
            "1.s",
            ".5s",
            "5s 3",
            "1:30",
            "0.5ns",
            "99999999999999999999y",
        ] {
            assert!(parse_duration(text).is_err(), "{text:?} was accepted");
        }
    }

    #[test]
    fn formatted_durations_parse_back_to_the_same_value() {
        for (d, text) in [
            (Duration::ZERO, "0s"),
            (Duration::from_secs(5_400), "1h 30m"),
            (Duration::from_secs(172_800), "48h"),
            (Duration::new(1, 2_003_004), "1s 2ms 3us 4ns"),
        ] {
            assert_eq!(format_duration(d), text);
            assert_eq!(parse_duration(text), Ok(d));
        }
        assert_eq!(
            parse_duration(&format_duration(Duration::MAX)),
            Ok(Duration::MAX)
        );
    }
}
