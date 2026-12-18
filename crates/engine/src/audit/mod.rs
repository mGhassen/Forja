//! Shared helpers for VOD provider audit bins (extract / streams / play).

pub mod baseline;
pub mod fixtures;
pub mod pack;
pub mod report;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use url::Url;

pub fn new_run_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("run-{secs}")
}

pub fn default_out_dir(repo_or_cwd: &Path, run_id: &str) -> PathBuf {
    repo_or_cwd.join("target").join("audit").join(run_id)
}

pub fn ensure_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| format!("mkdir {}: {e}", path.display()))
}

pub fn host_from_url(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    u.host_str().map(|h| h.to_ascii_lowercase())
}

pub fn hosts_from_stream_values(streams: &[Value]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for s in streams {
        if let Some(url) = s.get("url").and_then(|v| v.as_str()) {
            if let Some(h) = host_from_url(url) {
                out.insert(h);
            }
        }
    }
    out
}

/// Domains embedded as https://… in plugin source (rough fingerprint).
pub fn hosts_from_js(code: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    // Walk by char boundaries only — plugin JS often contains UTF-8 (—, ·, …).
    let mut rest = code;
    while !rest.is_empty() {
        let after = if let Some(r) = rest.strip_prefix("https://") {
            r
        } else if let Some(r) = rest.strip_prefix("http://") {
            r
        } else {
            let mut chars = rest.chars();
            chars.next();
            rest = chars.as_str();
            continue;
        };
        let host: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
            .collect();
        if host.contains('.') && host.len() > 3 {
            out.insert(host.to_ascii_lowercase());
        }
        rest = after;
    }
    out
}

pub fn is_excluded_type(types: &[String]) -> bool {
    types.iter().any(|t| {
        let l = t.to_ascii_lowercase();
        l == "arabic" || l == "shahid"
    })
}

pub fn classify_extract(
    n: usize,
    needs_host: Option<&str>,
    error: Option<&str>,
    unsupported: bool,
) -> &'static str {
    if n > 0 {
        return "ok";
    }
    if unsupported {
        return "engine_gap";
    }
    if let Some(err) = error {
        let lower = err.to_ascii_lowercase();
        if lower.contains("unsupported:crypto") {
            return "engine_gap";
        }
        if lower.contains("timeout") || lower.contains("timed out") {
            return "timeout";
        }
        return "runtime";
    }
    if needs_host.is_some() {
        return "host_only";
    }
    "provider_empty"
}
