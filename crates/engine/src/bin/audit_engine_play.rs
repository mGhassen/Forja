//! Tier-3: spawn local mpv and require real A/V progress.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use engine::audit::report::{write_data_report, write_report_md};
use engine::audit::{ensure_dir, new_run_id};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout};

fn usage() {
    eprintln!(
        "audit-engine-play — local mpv play of green streams\n\
         --from=DIR [--out-dir=DIR] [--jobs=N] [--max-play=N]\n"
    );
}

fn mpv_on_path() -> bool {
    std::process::Command::new("mpv")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn header_fields(stream: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(obj) = stream.get("headers").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                out.push(format!("{k}: {s}"));
            }
        }
    }
    out
}

async fn play_one(url: &str, headers: &[String]) -> Value {
    let ipc = std::env::temp_dir().join(format!("forja-audit-mpv-{}.sock", std::process::id()));
    let _ = fs::remove_file(&ipc);
    let ipc_s = ipc.display().to_string();

    let mut cmd = Command::new("mpv");
    cmd.arg("--vo=null")
        .arg("--ao=null")
        .arg("--no-config")
        .arg("--quiet")
        .arg("--idle=once")
        .arg(format!("--input-ipc-server={ipc_s}"))
        .arg("--no-terminal");
    if !headers.is_empty() {
        cmd.arg(format!("--http-header-fields={}", headers.join(",")));
    }
    cmd.arg(url);
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return json!({
                "ok": false,
                "bucket": "runtime",
                "error": format!("spawn mpv: {e}"),
            });
        }
    };

    // Wait for IPC socket
    let mut ready = false;
    for _ in 0..40 {
        if ipc.exists() {
            ready = true;
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    if !ready {
        let _ = child.kill().await;
        let _ = fs::remove_file(&ipc);
        return json!({
            "ok": false,
            "bucket": "timeout",
            "error": "mpv ipc not ready",
        });
    }

    let stream = match tokio::net::UnixStream::connect(&ipc).await {
        Ok(s) => s,
        Err(e) => {
            let _ = child.kill().await;
            let _ = fs::remove_file(&ipc);
            return json!({
                "ok": false,
                "bucket": "runtime",
                "error": format!("ipc connect: {e}"),
            });
        }
    };
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    async fn ipc_cmd(
        writer: &mut tokio::net::unix::OwnedWriteHalf,
        lines: &mut tokio::io::Lines<BufReader<tokio::net::unix::OwnedReadHalf>>,
        cmd: &str,
    ) -> Option<Value> {
        let payload = format!("{{\"command\":{cmd}}}\n");
        writer.write_all(payload.as_bytes()).await.ok()?;
        writer.flush().await.ok()?;
        for _ in 0..20 {
            let line = timeout(Duration::from_millis(500), lines.next_line())
                .await
                .ok()?
                .ok()??;
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v.get("error").and_then(|e| e.as_str()) == Some("success")
                    || v.get("data").is_some()
                {
                    return Some(v);
                }
            }
        }
        None
    }

    // Load file explicitly in case idle
    let _ = ipc_cmd(
        &mut writer,
        &mut lines,
        &format!("[\"loadfile\",\"{}\"]", url.replace('\"', "\\\"")),
    )
    .await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut ok = false;
    let mut time_pos = 0.0_f64;
    let mut has_video = false;
    let mut has_audio = false;
    let mut last_err: Option<String> = None;

    while tokio::time::Instant::now() < deadline {
        let pos = ipc_cmd(&mut writer, &mut lines, "[\"get_property\",\"time-pos\"]").await;
        if let Some(v) = pos {
            if let Some(p) = v.get("data").and_then(|d| d.as_f64()) {
                time_pos = p;
            }
        }
        let vp = ipc_cmd(
            &mut writer,
            &mut lines,
            "[\"get_property\",\"video-params\"]",
        )
        .await;
        if let Some(v) = vp {
            if v.get("data").map(|d| !d.is_null()).unwrap_or(false) {
                has_video = true;
            }
        }
        let tracks = ipc_cmd(&mut writer, &mut lines, "[\"get_property\",\"track-list\"]").await;
        if let Some(v) = tracks {
            if let Some(arr) = v.get("data").and_then(|d| d.as_array()) {
                has_audio = arr
                    .iter()
                    .any(|t| t.get("type").and_then(|x| x.as_str()) == Some("audio"));
                has_video = has_video
                    || arr
                        .iter()
                        .any(|t| t.get("type").and_then(|x| x.as_str()) == Some("video"));
            }
        }
        if time_pos >= 3.0 && has_video && has_audio {
            ok = true;
            break;
        }
        // Check end-file via pause/eof
        let eof = ipc_cmd(
            &mut writer,
            &mut lines,
            "[\"get_property\",\"eof-reached\"]",
        )
        .await;
        if let Some(v) = eof {
            if v.get("data") == Some(&json!(true)) && time_pos < 3.0 {
                last_err = Some("eof_early".into());
                break;
            }
        }
        sleep(Duration::from_millis(400)).await;
    }

    let _ = ipc_cmd(&mut writer, &mut lines, "[\"quit\"]").await;
    let _ = child.kill().await;
    let _ = fs::remove_file(&ipc);

    if ok {
        json!({
            "ok": true,
            "bucket": "ok",
            "time_pos": time_pos,
            "has_video": has_video,
            "has_audio": has_audio,
        })
    } else {
        json!({
            "ok": false,
            "bucket": if last_err.is_some() { "dead" } else { "timeout" },
            "time_pos": time_pos,
            "has_video": has_video,
            "has_audio": has_audio,
            "error": last_err.unwrap_or_else(|| "no_av_progress".into()),
        })
    }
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
    let mut jobs: usize = 6;
    let mut max_play: usize = 10_000;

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
            jobs = v.parse().unwrap_or(6).max(1);
        } else if let Some(v) = a.strip_prefix("--max-play=") {
            max_play = v.parse().unwrap_or(10_000).max(1);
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

    if !mpv_on_path() {
        eprintln!("mpv not found on PATH — install mpv for tier-3 play");
        return ExitCode::FAILURE;
    }

    let data_path = if from.join("t2.json").is_file() {
        from.join("t2.json")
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

    let plugins = data
        .get("plugins")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let sem = Arc::new(Semaphore::new(jobs));
    let mut join = tokio::task::JoinSet::new();

    for (idx, plugin) in plugins.into_iter().enumerate() {
        let sem = sem.clone();
        let max_play = max_play;
        join.spawn(async move {
            let _p = sem.acquire().await.expect("sem");
            let id = plugin
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let streams_bucket = plugin
                .get("streams")
                .and_then(|v| v.get("bucket"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let extract_streams = plugin
                .get("extract")
                .and_then(|v| v.get("streams"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let probed = plugin
                .get("streams")
                .and_then(|v| v.get("probed"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            if streams_bucket != "ok" {
                return (idx, id, json!({"bucket":"skipped","plays":[]}));
            }

            let mut plays = Vec::new();
            let mut any_ok = false;
            let mut tried = 0usize;
            // Play every green stream (up to max_play) — do not stop at first success.
            for p in &probed {
                if tried >= max_play {
                    break;
                }
                if p.get("ok") != Some(&json!(true)) {
                    continue;
                }
                let index = p.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let stream = extract_streams.get(index).cloned().unwrap_or(json!({}));
                let url = stream
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if url.is_empty() {
                    continue;
                }
                tried += 1;
                let headers = header_fields(&stream);
                let result = play_one(&url, &headers).await;
                if result.get("ok") == Some(&json!(true)) {
                    any_ok = true;
                }
                let server = stream
                    .get("name")
                    .or_else(|| stream.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                plays.push(json!({
                    "index": index,
                    "server": server,
                    "url": url,
                    "result": result
                }));
            }

            let bucket = if any_ok {
                "ok"
            } else if plays.is_empty() {
                "skipped"
            } else {
                "dead"
            };
            (idx, id, json!({"bucket": bucket, "plays": plays}))
        });
    }

    let mut results = Vec::new();
    while let Some(j) = join.join_next().await {
        if let Ok(row) = j {
            eprintln!(
                "{:<24} play={}",
                row.1,
                row.2.get("bucket").and_then(|v| v.as_str()).unwrap_or("?")
            );
            results.push(row);
        }
    }
    results.sort_by_key(|r| r.0);

    if let Some(arr) = data.get_mut("plugins").and_then(|v| v.as_array_mut()) {
        for (idx, _id, play) in results {
            if let Some(plugin) = arr.get_mut(idx) {
                if let Some(obj) = plugin.as_object_mut() {
                    obj.insert("play".into(), play);
                }
            }
        }
    }
    if let Some(meta) = data.get_mut("meta").and_then(|v| v.as_object_mut()) {
        meta.insert("through".into(), json!(3));
        meta.insert("run_id".into(), json!(new_run_id()));
    }

    let t3 = out.join("t3.json");
    let _ = fs::write(&t3, serde_json::to_string_pretty(&data).unwrap_or_default());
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
