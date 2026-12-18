//! Tier-1 VOD provider extract audit (parallel, multi-title fixtures).
//!
//!   cargo run -p engine --bin audit-engine-plugins -- \
//!     --assets=/path/to/forja-packs/providers --out-dir=... --jobs=16

use std::collections::BTreeSet;
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use engine::audit::baseline::{drift_flags, fingerprint_from_row, load_baseline, save_baseline};
use engine::audit::fixtures::{
    builtin_fixtures, fixtures_for_types, load_fixtures, Fixture, FixtureFile,
};
use engine::audit::pack::{load_hops, resolve_pack, ManifestPlugin, PackSource};
use engine::audit::report::{recount_buckets, write_data_report, write_report_md};
use engine::audit::{
    classify_extract, ensure_dir, hosts_from_js, hosts_from_stream_values, is_excluded_type,
    new_run_id,
};
use engine::{extract, ExtractRequest, HopScript};
use serde_json::{json, Value};
use tokio::sync::Semaphore;

#[derive(Clone)]
struct Flags {
    crypto: bool,
    cheerio: bool,
    host: bool,
}

impl Flags {
    fn scan(code: &str) -> Self {
        let lower = code.to_ascii_lowercase();
        Self {
            crypto: code.contains("CryptoJS")
                || code.contains("AES.decrypt")
                || code.contains("AES.encrypt"),
            cheerio: lower.contains("cheerio") || code.contains("require('cheerio"),
            host: code.contains("ctx.host(") || code.contains("ctx.host ("),
        }
    }

    fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.crypto {
            parts.push("crypto");
        }
        if self.cheerio {
            parts.push("cheerio");
        }
        if self.host {
            parts.push("host");
        }
        if parts.is_empty() {
            "-".into()
        } else {
            parts.join(",")
        }
    }
}

fn usage() {
    eprintln!(
        "audit-engine-plugins — parallel extract matrix\n\
         \n\
         --assets=DIR --out-dir=DIR --jobs=N --max-titles=N --timeout-ms=N\n\
         --fixtures=FILE --plugin=ID (repeatable) --type=movie|tv|anime|drama\n"
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        usage();
        return ExitCode::SUCCESS;
    }

    let mut assets: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut jobs: usize = 16;
    let mut max_titles: usize = 4;
    let mut timeout_ms: u64 = 25_000;
    let mut only: BTreeSet<String> = BTreeSet::new();
    let mut type_filter: Option<String> = None;
    let mut fixtures_path: Option<PathBuf> = None;
    let mut run_id = new_run_id();

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(v) = a.strip_prefix("--assets=") {
            assets = Some(PathBuf::from(v));
        } else if a == "--assets" {
            i += 1;
            assets = args.get(i).map(PathBuf::from);
        } else if let Some(v) = a.strip_prefix("--out-dir=") {
            out_dir = Some(PathBuf::from(v));
        } else if a == "--out-dir" {
            i += 1;
            out_dir = args.get(i).map(PathBuf::from);
        } else if let Some(v) = a.strip_prefix("--jobs=") {
            jobs = v.parse().unwrap_or(16).max(1);
        } else if let Some(v) = a.strip_prefix("--max-titles=") {
            max_titles = v.parse().unwrap_or(4).max(1);
        } else if let Some(v) = a.strip_prefix("--timeout-ms=") {
            timeout_ms = v.parse().unwrap_or(25_000);
        } else if let Some(v) = a.strip_prefix("--plugin=") {
            only.insert(v.to_string());
        } else if a == "-p" || a == "--plugin" {
            i += 1;
            if let Some(v) = args.get(i) {
                only.insert(v.clone());
            }
        } else if let Some(v) = a.strip_prefix("--type=") {
            type_filter = Some(v.to_ascii_lowercase());
        } else if let Some(v) = a.strip_prefix("--fixtures=") {
            fixtures_path = Some(PathBuf::from(v));
        } else if let Some(v) = a.strip_prefix("--run-id=") {
            run_id = v.to_string();
        } else if a == "--json" {
            // accepted for compatibility; always write files
        } else {
            eprintln!("unknown arg: {a}");
            usage();
            return ExitCode::FAILURE;
        }
        i += 1;
    }

    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            eprintln!("http client: {e}");
            return ExitCode::FAILURE;
        }
    };

    let pack = match resolve_pack(assets, None) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };

    let out = out_dir.unwrap_or_else(|| {
        let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into()));
        // crates/engine → repo root ≈ ../..
        root.join("../..")
            .join("target")
            .join("audit")
            .join(&run_id)
    });
    if let Err(e) = ensure_dir(&out) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }

    let fixtures: FixtureFile = if let Some(p) = fixtures_path {
        match load_fixtures(&p) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        // Prefer pack audit/fixtures.json beside assets
        let beside = match &pack {
            PackSource::Local(dir) => Some(dir.join("audit").join("fixtures.json")),
            PackSource::Remote { .. } => None,
        };
        if let Some(p) = beside {
            if p.is_file() {
                load_fixtures(&p).unwrap_or_else(|_| builtin_fixtures())
            } else {
                builtin_fixtures()
            }
        } else {
            builtin_fixtures()
        }
    };

    let raw = match pack.load_manifest(&client).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let manifest: engine::audit::pack::Manifest = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("invalid manifest.json: {e}");
            return ExitCode::FAILURE;
        }
    };

    let hops: Arc<Vec<HopScript>> = Arc::new(load_hops(&pack, &client, &manifest).await);

    let targets: Vec<ManifestPlugin> = manifest
        .plugins
        .iter()
        .filter(|p| p.kind == "http" || p.kind.is_empty())
        .filter(|p| !is_excluded_type(&p.types))
        .filter(|p| only.is_empty() || only.contains(&p.id))
        .filter(|p| match &type_filter {
            None => true,
            Some(t) => p.types.iter().any(|x| x.eq_ignore_ascii_case(t)),
        })
        .cloned()
        .collect();

    if targets.is_empty() {
        eprintln!("no matching http plugins");
        return ExitCode::FAILURE;
    }

    eprintln!(
        "audit-engine-plugins plugins={} hops={} jobs={} max_titles={} out={}",
        targets.len(),
        hops.len(),
        jobs,
        max_titles,
        out.display()
    );

    let sem = Arc::new(Semaphore::new(jobs));
    let pack = Arc::new(pack);
    let fixtures = Arc::new(fixtures);
    let client = Arc::new(client);

    let mut join = tokio::task::JoinSet::new();
    for plugin in targets {
        let sem = sem.clone();
        let pack = pack.clone();
        let client = client.clone();
        let hops = hops.clone();
        let fixtures = fixtures.clone();
        join.spawn(async move {
            let _permit = sem.acquire().await.expect("semaphore");
            audit_one_plugin(
                pack.as_ref(),
                client.as_ref(),
                &plugin,
                hops.as_ref(),
                fixtures.as_ref(),
                max_titles,
                timeout_ms,
            )
            .await
        });
    }

    let mut plugins_json: Vec<Value> = Vec::new();
    while let Some(joined) = join.join_next().await {
        match joined {
            Ok(row) => {
                let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                let bucket = row
                    .get("extract")
                    .and_then(|v| v.get("bucket"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                let n = row
                    .get("extract")
                    .and_then(|v| v.get("n_streams"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                eprintln!("{id:<24} {bucket:<14} n={n}");
                plugins_json.push(row);
            }
            Err(e) => {
                eprintln!("join error: {e}");
                plugins_json.push(json!({
                    "id": format!("unknown_panic_{}", plugins_json.len()),
                    "js_hosts": [],
                    "flags": "-",
                    "extract": {
                        "bucket": "runtime",
                        "n_streams": 0,
                        "error": format!("task panic: {e}"),
                        "streams": [],
                        "stream_hosts": [],
                        "ms": 0,
                        "attempts": [],
                    },
                    "drift": [],
                }));
            }
        }
    }
    plugins_json.sort_by(|a, b| {
        let ai = a.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let bi = b.get("id").and_then(|v| v.as_str()).unwrap_or("");
        ai.cmp(bi)
    });

    // Baseline drift
    let baseline_path = out
        .parent()
        .unwrap_or(out.as_path())
        .join("baselines")
        .join("fingerprints.json");
    let mut store = load_baseline(&baseline_path);
    for row in &mut plugins_json {
        let id = row
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cur = fingerprint_from_row(row);
        let flags = drift_flags(store.plugins.get(&id), &cur);
        row.as_object_mut()
            .unwrap()
            .insert("drift".into(), json!(flags));
        store.plugins.insert(id, cur);
    }
    let _ = save_baseline(&baseline_path, &store);

    let buckets = recount_buckets(&plugins_json);
    let data = json!({
        "meta": {
            "run_id": run_id,
            "through": 1,
            "pack": pack.label(),
            "jobs": jobs,
            "max_titles": max_titles,
            "timeout_ms": timeout_ms,
        },
        "plugins": plugins_json,
        "buckets": buckets,
        "investigate": [],
    });

    // Tier shard
    let t1_path = out.join("t1.json");
    if let Ok(pretty) = serde_json::to_string_pretty(&data) {
        let _ = std::fs::write(&t1_path, pretty);
    }
    if let Err(e) = write_data_report(&out, &data) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = write_report_md(&out, &data) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    eprintln!(
        "wrote {} and report.md",
        out.join("data_report.json").display()
    );
    ExitCode::SUCCESS
}

async fn audit_one_plugin(
    pack: &PackSource,
    client: &reqwest::Client,
    plugin: &ManifestPlugin,
    hops: &[HopScript],
    fixtures: &FixtureFile,
    max_titles: usize,
    timeout_ms: u64,
) -> Value {
    let code = match pack.load_entry(client, &plugin.entry).await {
        Some(c) => c,
        None => {
            return json!({
                "id": plugin.id,
                "js_hosts": [],
                "extract": {
                    "bucket": "runtime",
                    "n_streams": 0,
                    "error": format!("missing entry {}", plugin.entry),
                    "streams": [],
                    "stream_hosts": [],
                    "ms": 0,
                    "attempts": [],
                },
                "flags": "-",
            });
        }
    };
    let flags = Flags::scan(&code);
    let js_hosts: Vec<String> = hosts_from_js(&code).into_iter().collect();
    let pool: Vec<Fixture> = fixtures_for_types(fixtures, &plugin.types)
        .into_iter()
        .take(max_titles)
        .collect();

    let mut attempts = Vec::new();
    let mut best_streams: Vec<Value> = Vec::new();
    let mut best_bucket = "provider_empty";
    let mut best_error: Option<String> = None;
    let mut best_needs: Option<String> = None;
    let mut hit_fixture: Option<String> = None;
    let mut total_ms: u64 = 0;
    let mut unsupported = false;

    for fix in &pool {
        let ctx = fix.to_ctx(&plugin.config);
        let sw = Instant::now();
        let result = extract(ExtractRequest {
            plugin_id: plugin.id.clone(),
            code: code.clone(),
            ctx,
            timeout_ms,
            allow_host_fallback: false,
            hops: hops.to_vec(),
            hop_depth: 0,
            allow_local_fetch: false,
        })
        .await;
        let ms = sw.elapsed().as_millis() as u64;
        total_ms += ms;
        let n = result.streams.len();
        let bucket = classify_extract(
            n,
            result.needs_host.as_deref(),
            result.error.as_deref(),
            result.unsupported.unwrap_or(false),
        );
        attempts.push(json!({
            "fixture": fix.id_label(),
            "bucket": bucket,
            "n_streams": n,
            "ms": ms,
            "error": result.error,
        }));
        if n > 0 {
            best_streams = result.streams;
            best_bucket = "ok";
            best_error = None;
            best_needs = None;
            hit_fixture = Some(fix.id_label());
            unsupported = false;
            break;
        }
        best_bucket = bucket;
        best_error = result.error;
        best_needs = result.needs_host;
        unsupported = result.unsupported.unwrap_or(false);
        if bucket == "host_only" || bucket == "engine_gap" {
            break;
        }
    }

    // empty_alive vs provider_empty: if all attempts empty with no network-ish error, keep provider_empty
    // (net stats not wired yet — site_drift comes from baseline).
    let stream_hosts: Vec<String> = hosts_from_stream_values(&best_streams)
        .into_iter()
        .collect();

    json!({
        "id": plugin.id,
        "types": plugin.types,
        "js_hosts": js_hosts,
        "flags": flags.label(),
        "extract": {
            "bucket": best_bucket,
            "n_streams": best_streams.len(),
            "error": best_error,
            "needs_host": best_needs,
            "unsupported": unsupported,
            "hit_fixture": hit_fixture,
            "streams": best_streams,
            "stream_hosts": stream_hosts,
            "ms": total_ms,
            "attempts": attempts,
        }
    })
}
