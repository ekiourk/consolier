use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::model::{DeckFile, Section};

/// A deck loaded from disk: `deck.yaml` plus its included section files.
#[derive(Debug, Clone)]
pub struct Deck {
    pub root: PathBuf,
    pub meta: DeckFile,
    pub sections: Vec<LoadedSection>,
}

#[derive(Debug, Clone)]
pub struct LoadedSection {
    pub file: PathBuf,
    pub section: Section,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("{0} is not a deck directory (no deck.yaml)")]
    NotADeck(PathBuf),
    #[error("cannot read {file}: {source}")]
    Io {
        file: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid include pattern {pattern:?}: {message}")]
    BadInclude { pattern: String, message: String },
    /// Parse failure; the message carries file:line:column and the field path.
    #[error("{message}")]
    Parse { file: PathBuf, message: String },
}

fn parse_yaml<T: DeserializeOwned>(text: &str, file: &Path) -> Result<T, LoadError> {
    let de = serde_yaml_ng::Deserializer::from_str(text);
    serde_path_to_error::deserialize(de).map_err(|err| {
        let path = err.path().to_string();
        let inner = err.into_inner();
        let loc = inner
            .location()
            .map(|l| format!("{}:{}", l.line(), l.column()))
            .unwrap_or_else(|| "?".into());
        let at = if path == "." {
            String::new()
        } else {
            format!(" (at {path})")
        };
        LoadError::Parse {
            file: file.to_path_buf(),
            message: format!("{}:{loc}: {inner}{at}", file.display()),
        }
    })
}

fn read(file: &Path) -> Result<String, LoadError> {
    std::fs::read_to_string(file).map_err(|source| LoadError::Io {
        file: file.to_path_buf(),
        source,
    })
}

/// Load `dir/deck.yaml` and every section file matched by its `includes` globs.
pub fn load_deck(dir: &Path) -> Result<Deck, LoadError> {
    let deck_file = dir.join("deck.yaml");
    if !deck_file.is_file() {
        return Err(LoadError::NotADeck(dir.to_path_buf()));
    }
    let meta: DeckFile = parse_yaml(&read(&deck_file)?, &deck_file)?;

    let mut files: Vec<PathBuf> = Vec::new();
    for pattern in &meta.includes {
        let full = dir.join(pattern);
        let full = full.to_string_lossy();
        let paths = glob::glob(&full).map_err(|e| LoadError::BadInclude {
            pattern: pattern.clone(),
            message: e.to_string(),
        })?;
        for p in paths.flatten() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            if name == "deck.yaml" || name == "deck.yml" {
                continue;
            }
            if !files.contains(&p) {
                files.push(p);
            }
        }
    }
    files.sort();

    let mut sections = Vec::new();
    for file in files {
        let section: Section = parse_yaml(&read(&file)?, &file)?;
        sections.push(LoadedSection { file, section });
    }

    Ok(Deck {
        root: dir.to_path_buf(),
        meta,
        sections,
    })
}

/// A deck from files that are part of the program: `(name, content)`. All but
/// `deck.yaml` are sections.
pub fn deck_from_files(name: &str, files: &[(&str, &str)]) -> Result<Deck, LoadError> {
    let root = PathBuf::from(name);
    let (deck_file, mut sections): (Vec<_>, Vec<_>) =
        files.iter().partition(|(file, _)| *file == "deck.yaml");
    let Some((file, text)) = deck_file.first() else {
        return Err(LoadError::NotADeck(root));
    };
    let meta: DeckFile = parse_yaml(text, &root.join(file))?;
    sections.sort();
    let sections = sections.into_iter().map(|(file, text)| {
        let file = root.join(file);
        let section: Section = parse_yaml(text, &file)?;
        Ok(LoadedSection { file, section })
    });
    Ok(Deck {
        sections: sections.collect::<Result<_, _>>()?,
        root,
        meta,
    })
}

/// Resolve a profile: `defaults` deep-merged with the selected one.
pub fn resolve_profile(deck: &Deck, name: Option<&str>) -> Result<Value, String> {
    let mut out = deck
        .meta
        .profiles
        .get("defaults")
        .cloned()
        .unwrap_or_else(|| Value::Object(Default::default()));
    if let Some(name) = name {
        let overlay = deck.meta.profiles.get(name).ok_or_else(|| {
            format!(
                "profile {name:?} not defined in deck.yaml (profiles: {:?})",
                deck.meta.profiles.keys().collect::<Vec<_>>()
            )
        })?;
        deep_merge(&mut out, overlay);
    }
    Ok(out)
}

fn deep_merge(base: &mut Value, overlay: &Value) {
    match (base, overlay) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                match a.get_mut(k) {
                    Some(slot) => deep_merge(slot, v),
                    None => {
                        a.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_merge_overrides_scalars_and_merges_objects() {
        let mut base = serde_json::json!({"a": 1, "nest": {"x": 1, "y": 2}});
        let overlay = serde_json::json!({"nest": {"y": 3, "z": 4}, "b": true});
        deep_merge(&mut base, &overlay);
        assert_eq!(
            base,
            serde_json::json!({"a": 1, "nest": {"x": 1, "y": 3, "z": 4}, "b": true})
        );
    }
}
