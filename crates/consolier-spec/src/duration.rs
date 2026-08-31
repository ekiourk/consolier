use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A duration written the human way: `5s`, `2m30s`, `1h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HumanDuration(pub std::time::Duration);

impl<'de> Deserialize<'de> for HumanDuration {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        humantime::parse_duration(&s)
            .map(HumanDuration)
            .map_err(|e| serde::de::Error::custom(format!("invalid duration {s:?}: {e}")))
    }
}

impl Serialize for HumanDuration {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&humantime::format_duration(self.0).to_string())
    }
}

impl schemars::JsonSchema for HumanDuration {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Duration".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "humantime duration, e.g. \"5s\", \"2m30s\", \"1h\"",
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
        humantime::parse_duration(&s)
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
            "description": "\"manual\" or a humantime duration, e.g. \"5s\"",
        })
    }
}
