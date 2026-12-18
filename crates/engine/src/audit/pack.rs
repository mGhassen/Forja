use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::HopScript;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize, Clone)]
pub struct Manifest {
    pub plugins: Vec<ManifestPlugin>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ManifestPlugin {
    pub id: String,
    #[serde(default)]
    pub entry: String,
    /// Pack-relative path(s), comma-separated — same as host `plugin.prelude`.
    #[serde(default)]
    pub prelude: String,
    #[serde(default)]
    pub types: Vec<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub config: Value,
}

pub enum PackSource {
    Remote { manifest_url: String, base: String },
    Local(PathBuf),
}

impl PackSource {
    pub fn label(&self) -> String {
        match self {
            Self::Remote { manifest_url, .. } => manifest_url.clone(),
            Self::Local(dir) => dir.display().to_string(),
        }
    }

    pub async fn load_manifest(&self, client: &reqwest::Client) -> Result<String, String> {
        match self {
            Self::Remote { manifest_url, .. } => fetch_text(client, manifest_url).await,
            Self::Local(dir) => {
                let path = dir.join("manifest.json");
                fs::read_to_string(&path)
                    .map_err(|e| format!("failed to read {}: {e}", path.display()))
            }
        }
    }

    pub async fn load_entry(&self, client: &reqwest::Client, entry: &str) -> Option<String> {
        if entry.is_empty() {
            return None;
        }
        match self {
            Self::Remote { base, .. } => fetch_text(client, &format!("{base}{entry}")).await.ok(),
            Self::Local(dir) => read_entry_local(dir, entry),
        }
    }

    /// Host concat: prelude path(s) then entry (comma-separated prelude like Dart).
    pub async fn load_plugin_code(
        &self,
        client: &reqwest::Client,
        plugin: &ManifestPlugin,
    ) -> Option<String> {
        let entry = self.load_entry(client, &plugin.entry).await?;
        let prelude_spec = plugin.prelude.trim();
        if prelude_spec.is_empty() {
            return Some(entry);
        }
        let mut buf = String::new();
        for part in prelude_spec.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some(body) = self.load_entry(client, part).await {
                if body.is_empty() {
                    continue;
                }
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(&body);
            }
        }
        if buf.is_empty() {
            Some(entry)
        } else {
            buf.push('\n');
            buf.push_str(&entry);
            Some(buf)
        }
    }
}

fn read_entry_local(assets: &Path, entry: &str) -> Option<String> {
    fs::read_to_string(assets.join(entry)).ok()
}

fn pack_base(manifest_url: &str) -> String {
    match manifest_url.rsplit_once('/') {
        Some((base, _)) => format!("{base}/"),
        None => format!("{manifest_url}/"),
    }
}

async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, String> {
    if url.starts_with('/') || Path::new(url).exists() {
        return fs::read_to_string(url).map_err(|e| format!("read {url}: {e}"));
    }
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("GET {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {} for {url}", resp.status()));
    }
    resp.text().await.map_err(|e| format!("body {url}: {e}"))
}

pub fn resolve_pack(
    assets: Option<PathBuf>,
    manifest_url_arg: Option<String>,
) -> Result<PackSource, String> {
    if let Some(dir) = assets {
        let abs = if dir.is_absolute() {
            dir
        } else {
            env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(dir)
        };
        return Ok(PackSource::Local(abs));
    }
    if let Some(manifest_url) = manifest_url_arg {
        let base = pack_base(&manifest_url);
        return Ok(PackSource::Remote { manifest_url, base });
    }
    if let Ok(url) = env::var("FORJA_HQ_PROVIDERS_MANIFEST_URL") {
        let url = url.trim().to_string();
        if !url.is_empty() {
            let base = pack_base(&url);
            return Ok(PackSource::Remote {
                manifest_url: url,
                base,
            });
        }
    }
    // Sibling forja-packs when run from Forja/crates
    let candidates = [
        PathBuf::from("../forja-packs/providers"),
        PathBuf::from("../../forja-packs/providers"),
        PathBuf::from("../../../forja-packs/providers"),
    ];
    for c in candidates {
        if c.join("manifest.json").is_file() {
            let abs = env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(c);
            return Ok(PackSource::Local(abs.canonicalize().unwrap_or(abs)));
        }
    }
    Err("providers pack missing — pass --assets=/abs/path/to/forja-packs/providers".into())
}

pub async fn load_hops(
    pack: &PackSource,
    client: &reqwest::Client,
    manifest: &Manifest,
) -> Vec<HopScript> {
    let mut hops = Vec::new();
    for p in manifest.plugins.iter().filter(|p| p.kind == "hop") {
        if let Some(code) = pack.load_entry(client, &p.entry).await {
            hops.push(HopScript {
                id: p.id.clone(),
                hosts: p.hosts.clone(),
                code,
            });
        }
    }
    hops
}
