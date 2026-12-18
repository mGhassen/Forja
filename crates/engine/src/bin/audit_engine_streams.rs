//! Tier-2: probe extracted stream URLs (green check).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use engine::audit::ensure_dir;
use engine::audit::report::{write_data_report, write_report_md};
use engine::stream_probe::{default_probe_client, probe_top_streams};
use serde_json::{json, Value};
use tokio::sync::Semaphore;

fn usage() {
    eprintln!(
        "audit-engine-streams — probe streams from t1/data_report\n\
         --from=DIR [--out-dir=DIR] [--jobs=N] [--max-streams=N]\n"
    );
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        usage();
        return ExitCode::SUCCESS;
    }

    let mut from: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut jobs: usize = 32;
    let mut max_streams: usize = 10_000;

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(v) = a.strip_prefix("--from=") {
            from = Some(PathBuf::from(v));
        } else if a == "--from" {
            i += 1;
            from = args.get(i).map(PathBuf::from);
        } else if let Some(v) = a.strip_prefix("--out-dir=") {
            out_dir = Some(PathBuf::from(v));
        } else if let Some(v) = a.strip_prefix("--jobs=") {
            jobs = v.parse().unwrap_or(32).max(1);
        } else if let Some(v) = a.strip_prefix("--max-streams=") {
            max_streams = v.parse().unwrap_or(10_000).max(1);
        } else {
            eprintln!("unknown arg: {a}");
            usage();
            return ExitCode::FAILURE;
        }
        i += 1;
    }

    let from = match from {
        Some(p) => p,
        None => {
            eprintln!("--from=DIR required");
            return ExitCode::FAILURE;
        }
    };
    let out = out_dir.unwrap_or_else(|| from.clone());
    if let Err(e) = ensure_dir(&out) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }

    let data_path = if from.join("t1.json").is_file() {
        from.join("t1.json")
    } else {
        from.join("data_report.json")
    };
    let raw = match fs::read_to_string(&data_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("read {}: {e}", data_path.display());
            return ExitCode::FAILURE;
        }
    };
    let mut data: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("json: {e}");
            return ExitCode::FAILURE;
        }
    };

    let client = match default_probe_client() {
        Ok(c) => Arc::new(c),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let sem = Arc::new(Semaphore::new(jobs));

    let plugin_count = data
        .get("plugins")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);

    let mut join = tokio::task::JoinSet::new();
    for idx in 0..plugin_count {
        let plugin = data["plugins"][idx].clone();
        let client = client.clone();
        let sem = sem.clone();
        join.spawn(async move {
            let _p = sem.acquire().await.expect("sem");
            let id = plugin
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let streams = plugin
                .get("extract")
                .and_then(|v| v.get("streams"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let extract_bucket = plugin
                .get("extract")
                .and_then(|v| v.get("bucket"))
                .and_then(|v| v.as_str())
                .unwrap_or("");

            let streams_result = if extract_bucket != "ok" || streams.is_empty() {
                json!({
                    "bucket": "skipped",
                    "green": 0,
                    "probed": [],
                })
            } else {
                let probed = probe_top_streams(&client, &streams, max_streams).await;
                let green = probed
                    .iter()
                    .filter(|p| p.get("ok") == Some(&json!(true)))
                    .count();
                let bucket = if green > 0 { "ok" } else { "dead" };
                json!({
                    "bucket": bucket,
                    "green": green,
                    "probed": probed,
                })
            };
            (idx, id, streams_result)
        });
    }

    let mut results: Vec<(usize, String, Value)> = Vec::new();
    while let Some(j) = join.join_next().await {
        if let Ok(row) = j {
            eprintln!(
                "{:<24} streams={}",
                row.1,
                row.2.get("bucket").and_then(|v| v.as_str()).unwrap_or("?")
            );
            results.push(row);
        }
    }
    results.sort_by_key(|r| r.0);

    for (idx, _id, streams_result) in results {
        if let Some(obj) = data["plugins"][idx].as_object_mut() {
            obj.insert("streams".into(), streams_result);
        }
    }

    if let Some(meta) = data.get_mut("meta").and_then(|v| v.as_object_mut()) {
        meta.insert("through".into(), json!(2));
    }

    let t2 = out.join("t2.json");
    let _ = fs::write(&t2, serde_json::to_string_pretty(&data).unwrap_or_default());
    if let Err(e) = write_data_report(&out, &data) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = write_report_md(&out, &data) {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }
    eprintln!("wrote {}", out.join("data_report.json").display());
    ExitCode::SUCCESS
}
