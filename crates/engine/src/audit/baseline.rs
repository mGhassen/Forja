use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Fingerprint {
    pub js_hosts: BTreeSet<String>,
    pub stream_hosts: BTreeSet<String>,
    pub last_ok_fixture: Option<String>,
    pub last_bucket: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BaselineStore {
    pub plugins: BTreeMap<String, Fingerprint>,
}

pub fn load_baseline(path: &Path) -> BaselineStore {
    let Ok(raw) = fs::read_to_string(path) else {
        return BaselineStore::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_baseline(path: &Path, store: &BaselineStore) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let pretty = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    fs::write(path, pretty).map_err(|e| e.to_string())
}

pub fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    if union == 0.0 {
        1.0
    } else {
        inter / union
    }
}

/// Compare current fingerprint to previous; return drift flag names.
pub fn drift_flags(prev: Option<&Fingerprint>, cur: &Fingerprint) -> Vec<String> {
    let Some(prev) = prev else {
        return Vec::new();
    };
    let mut flags = Vec::new();
    if !prev.js_hosts.is_empty()
        && !cur.js_hosts.is_empty()
        && jaccard(&prev.js_hosts, &cur.js_hosts) < 0.5
    {
        flags.push("host_changed".into());
    }
    if !prev.stream_hosts.is_empty()
        && !cur.stream_hosts.is_empty()
        && jaccard(&prev.stream_hosts, &cur.stream_hosts) < 0.5
    {
        flags.push("cdn_drift".into());
    }
    if prev.last_bucket.as_deref() == Some("ok")
        && cur.last_bucket.as_deref() != Some("ok")
        && cur.stream_hosts.is_empty()
    {
        flags.push("site_drift".into());
    }
    flags
}

pub fn fingerprint_from_row(row: &Value) -> Fingerprint {
    let mut js_hosts = BTreeSet::new();
    if let Some(arr) = row.get("js_hosts").and_then(|v| v.as_array()) {
        for h in arr {
            if let Some(s) = h.as_str() {
                js_hosts.insert(s.to_string());
            }
        }
    }
    let mut stream_hosts = BTreeSet::new();
    if let Some(arr) = row
        .get("extract")
        .and_then(|v| v.get("stream_hosts"))
        .and_then(|v| v.as_array())
    {
        for h in arr {
            if let Some(s) = h.as_str() {
                stream_hosts.insert(s.to_string());
            }
        }
    }
    Fingerprint {
        js_hosts,
        stream_hosts,
        last_ok_fixture: row
            .get("extract")
            .and_then(|v| v.get("hit_fixture"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        last_bucket: row
            .get("extract")
            .and_then(|v| v.get("bucket"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    }
}
