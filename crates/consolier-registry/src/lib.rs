//! The plugin registry is a STATIC TREE served over http(s) or sitting on a
//! filesystem path — mirroring for an air gap is copying a directory:
//!
//! ```text
//! <repo>/index.json                                  {"registry_version":1,"plugins":["echo"]}
//! <repo>/plugins/<name>/manifest.json                versions × targets × {url, sha256}
//! <repo>/plugins/<name>/manifest.json.minisig        its detached minisign signature
//! <repo>/plugins/<name>/<ver>/<target>/<binary>      the artifact
//! <repo>/.../<binary>.minisig                        detached minisign signature
//! ```
//!
//! Verification: sha256 always; minisign signatures of the manifest and the
//! artifact against a configured public key unless `allow_unsigned` is set
//! (the DuckDB model). The manifest's signature is what ties an artifact to
//! its plugin name and version.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("fetch {0}: {1}")]
    Fetch(String, String),
    #[error("{0}")]
    Invalid(String),
    #[error("sha256 mismatch for {0} (expected {1}, got {2})")]
    Sha256(String, String, String),
    #[error(
        "no signature key configured and {0} is unsigned-disallowed; pass --pubkey or --allow-unsigned"
    )]
    NoKey(String),
    #[error("no signature for {0} ({1}); whoever runs the registry must sign this file")]
    NoSignature(String, String),
    #[error("signature verification failed for {0}: {1}")]
    BadSignature(String, String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

type Result<T> = std::result::Result<T, RegistryError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryIndex {
    pub registry_version: u32,
    pub plugins: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default)]
    pub tier: String,
    pub latest: String,
    pub versions: BTreeMap<String, VersionEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionEntry {
    pub targets: BTreeMap<String, Artifact>,
    /// Reserved for the WASM host: a single portable artifact.
    #[serde(default)]
    pub wasm: Option<Artifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    /// Relative to the repo root, or absolute http(s).
    pub url: String,
    pub sha256: String,
}

/// `<arch>-<os>`, e.g. `x86_64-linux` — deliberately simpler than a triple.
pub fn current_target() -> String {
    format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
}

/// A repo location: http(s) URL or filesystem path.
#[derive(Debug, Clone)]
pub struct Repo(pub String);

impl Repo {
    pub async fn fetch(&self, rel: &str) -> Result<Vec<u8>> {
        let is_http = self.0.starts_with("http://") || self.0.starts_with("https://");
        let full = if rel.starts_with("http://") || rel.starts_with("https://") {
            rel.to_string()
        } else if is_http {
            format!("{}/{}", self.0.trim_end_matches('/'), rel)
        } else {
            return std::fs::read(Path::new(&self.0).join(rel))
                .map_err(|e| RegistryError::Fetch(rel.into(), e.to_string()));
        };
        let resp = reqwest::get(&full)
            .await
            .map_err(|e| RegistryError::Fetch(full.clone(), e.to_string()))?;
        if !resp.status().is_success() {
            return Err(RegistryError::Fetch(
                full,
                format!("HTTP {}", resp.status()),
            ));
        }
        resp.bytes()
            .await
            .map(|b| b.to_vec())
            .map_err(|e| RegistryError::Fetch(full, e.to_string()))
    }

    pub async fn index(&self) -> Result<RegistryIndex> {
        let raw = self.fetch("index.json").await?;
        serde_json::from_slice(&raw).map_err(|e| RegistryError::Invalid(format!("index.json: {e}")))
    }
}

/// sha256 always; minisign against any configured key unless allow_unsigned.
pub struct Verifier {
    pubkeys: Vec<minisign_verify::PublicKey>,
    pub allow_unsigned: bool,
}

impl Verifier {
    pub fn new(pubkeys_b64: &[String], allow_unsigned: bool) -> Result<Self> {
        let pubkeys = pubkeys_b64
            .iter()
            .map(|k| {
                minisign_verify::PublicKey::from_base64(k)
                    .map_err(|e| RegistryError::Invalid(format!("bad pubkey: {e}")))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Verifier {
            pubkeys,
            allow_unsigned,
        })
    }

    pub async fn check(&self, repo: &Repo, artifact: &Artifact, data: &[u8]) -> Result<()> {
        use sha2::Digest;
        let got = hex(&sha2::Sha256::digest(data));
        if got != artifact.sha256.to_lowercase() {
            return Err(RegistryError::Sha256(
                artifact.url.clone(),
                artifact.sha256.clone(),
                got,
            ));
        }
        self.check_signature(repo, &artifact.url, data).await
    }

    /// The manifest of this plugin, with its signature checked before
    /// anything in it is used.
    pub async fn manifest(&self, repo: &Repo, name: &str) -> Result<PluginManifest> {
        let rel = format!("plugins/{name}/manifest.json");
        let raw = repo.fetch(&rel).await?;
        self.check_signature(repo, &rel, &raw).await?;
        let manifest: PluginManifest = serde_json::from_slice(&raw)
            .map_err(|e| RegistryError::Invalid(format!("{rel}: {e}")))?;
        // Another plugin's manifest is validly signed too.
        if manifest.name != name {
            return Err(RegistryError::Invalid(format!(
                "{rel} is for the plugin {:?}, not {name:?}",
                manifest.name
            )));
        }
        Ok(manifest)
    }

    /// Check `data`, fetched from `url`, against its `.minisig` file.
    async fn check_signature(&self, repo: &Repo, url: &str, data: &[u8]) -> Result<()> {
        if self.pubkeys.is_empty() {
            return if self.allow_unsigned {
                Ok(())
            } else {
                Err(RegistryError::NoKey(url.into()))
            };
        }
        let sig_raw = repo
            .fetch(&format!("{url}.minisig"))
            .await
            .map_err(|e| RegistryError::NoSignature(url.into(), e.to_string()))?;
        let sig_text = String::from_utf8_lossy(&sig_raw);
        let sig = minisign_verify::Signature::decode(&sig_text)
            .map_err(|e| RegistryError::BadSignature(url.into(), e.to_string()))?;
        let mut last = String::new();
        for key in &self.pubkeys {
            match key.verify(data, &sig, false) {
                Ok(()) => return Ok(()),
                Err(e) => last = e.to_string(),
            }
        }
        Err(RegistryError::BadSignature(url.into(), last))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Install into `<dest_root>/<name>/<version>/consolier-plugin-<name>` and
/// point `<dest_root>/<name>/current` at it.
pub async fn install(
    repo: &Repo,
    verifier: &Verifier,
    name: &str,
    version: Option<&str>,
    dest_root: &Path,
) -> Result<(PathBuf, String)> {
    let manifest = verifier.manifest(repo, name).await?;
    let version = version.unwrap_or(&manifest.latest).to_string();
    let entry = manifest.versions.get(&version).ok_or_else(|| {
        RegistryError::Invalid(format!(
            "{name} has no version {version} (available: {:?})",
            manifest.versions.keys().collect::<Vec<_>>()
        ))
    })?;
    let target = current_target();
    let artifact = entry.targets.get(&target).ok_or_else(|| {
        RegistryError::Invalid(format!(
            "{name} {version} has no build for {target} (available: {:?})",
            entry.targets.keys().collect::<Vec<_>>()
        ))
    })?;

    let data = repo.fetch(&artifact.url).await?;
    verifier.check(repo, artifact, &data).await?;

    let dir = dest_root.join(name).join(&version);
    std::fs::create_dir_all(&dir)?;
    let binary = dir.join(format!("consolier-plugin-{name}"));
    std::fs::write(&binary, &data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))?;
    }
    let current = dest_root.join(name).join("current");
    if current.exists() || current.is_symlink() {
        std::fs::remove_file(&current).or_else(|_| std::fs::remove_dir_all(&current))?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&dir, &current)?;
    Ok((binary, version))
}

pub fn remove(dest_root: &Path, name: &str) -> Result<()> {
    let dir = dest_root.join(name);
    if dir.is_dir() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}

/// Installed plugins as (name, current version).
pub fn installed(dest_root: &Path) -> Vec<(String, String)> {
    let Ok(entries) = std::fs::read_dir(dest_root) else {
        return vec![];
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let current = std::fs::read_link(e.path().join("current")).ok()?;
            let version = current.file_name()?.to_string_lossy().to_string();
            Some((name, version))
        })
        .collect()
}

/// Reinstall anything with a newer `latest`; returns (name, from, to).
pub async fn update(
    repo: &Repo,
    verifier: &Verifier,
    dest_root: &Path,
) -> Result<Vec<(String, String, String)>> {
    let mut updated = Vec::new();
    for (name, have) in installed(dest_root) {
        let manifest = verifier.manifest(repo, &name).await?;
        let newer = match (
            semver::Version::parse(&have),
            semver::Version::parse(&manifest.latest),
        ) {
            (Ok(a), Ok(b)) => b > a,
            _ => manifest.latest != have,
        };
        if newer {
            install(repo, verifier, &name, Some(&manifest.latest), dest_root).await?;
            updated.push((name, have, manifest.latest));
        }
    }
    Ok(updated)
}

/// Copy the whole repo (index, manifests, artifacts, signatures) into a
/// directory — the air-gap transfer unit.
pub async fn mirror(repo: &Repo, dest: &Path) -> Result<usize> {
    let mut files = 0usize;
    let index_raw = repo.fetch("index.json").await?;
    write_rel(dest, "index.json", &index_raw)?;
    files += 1;
    let index: RegistryIndex = serde_json::from_slice(&index_raw)
        .map_err(|e| RegistryError::Invalid(format!("index.json: {e}")))?;
    for name in &index.plugins {
        let rel = format!("plugins/{name}/manifest.json");
        let raw = repo.fetch(&rel).await?;
        write_rel(dest, &rel, &raw)?;
        files += 1 + mirror_signature(repo, dest, &rel).await?;
        let manifest: PluginManifest = serde_json::from_slice(&raw)
            .map_err(|e| RegistryError::Invalid(format!("{rel}: {e}")))?;
        for entry in manifest.versions.values() {
            for artifact in entry.targets.values().chain(entry.wasm.iter()) {
                let raw = repo.fetch(&artifact.url).await?;
                write_rel(dest, &artifact.url, &raw)?;
                files += 1 + mirror_signature(repo, dest, &artifact.url).await?;
            }
        }
    }
    Ok(files)
}

/// Copy the signature of a mirrored file, if there is one; returns how many
/// files were written. Installing from the mirror is what checks it.
async fn mirror_signature(repo: &Repo, dest: &Path, rel: &str) -> Result<usize> {
    let sig_rel = format!("{rel}.minisig");
    let Ok(sig) = repo.fetch(&sig_rel).await else {
        return Ok(0);
    };
    write_rel(dest, &sig_rel, &sig)?;
    Ok(1)
}

fn write_rel(root: &Path, rel: &str, data: &[u8]) -> Result<()> {
    let path = root.join(rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, data)?;
    Ok(())
}
