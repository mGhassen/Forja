use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::{json, Value};

pub fn write_data_report(out_dir: &Path, data: &Value) -> Result<(), String> {
    let path = out_dir.join("data_report.json");
    let pretty = serde_json::to_string_pretty(data).map_err(|e| e.to_string())?;
    fs::write(&path, pretty).map_err(|e| format!("write {}: {e}", path.display()))
}

pub fn write_report_md(out_dir: &Path, data: &Value) -> Result<(), String> {
    let path = out_dir.join("report.md");
    let md = render_report_md(data);
    fs::write(&path, md).map_err(|e| format!("write {}: {e}", path.display()))
}

fn sanitize_cell(raw: &str, max_chars: usize) -> String {
    let flat: String = raw
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            '|' => '/',
            c => c,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    flat.chars().take(max_chars).collect()
}

fn stream_label(stream: &Value) -> String {
    stream
        .get("name")
        .or_else(|| stream.get("title"))
        .or_else(|| stream.get("server"))
        .and_then(|v| v.as_str())
        .unwrap_or("?")
        .to_string()
}

#[derive(Debug, Clone, Default)]
struct PluginStats {
    servers_total: usize,
    servers_green: usize,
    servers_played: usize,
    streams_total: usize,
    streams_probed: usize,
    streams_green: usize,
    streams_play_tried: usize,
    streams_play_ok: usize,
}

fn plugin_stats(row: &Value) -> PluginStats {
    let streams = row
        .get("extract")
        .and_then(|v| v.get("streams"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let streams_total = row
        .get("extract")
        .and_then(|v| v.get("n_streams"))
        .and_then(|v| v.as_u64())
        .unwrap_or(streams.len() as u64) as usize;

    let mut servers_all = BTreeSet::new();
    for s in &streams {
        servers_all.insert(stream_label(s));
    }

    let probed = row
        .get("streams")
        .and_then(|v| v.get("probed"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let streams_probed = probed.len();
    let mut servers_green = BTreeSet::new();
    let mut streams_green = 0usize;
    for p in &probed {
        if p.get("ok") != Some(&json!(true)) {
            continue;
        }
        streams_green += 1;
        let idx = p.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if let Some(s) = streams.get(idx) {
            servers_green.insert(stream_label(s));
        } else if let Some(name) = p.get("server").and_then(|v| v.as_str()) {
            servers_green.insert(name.to_string());
        }
    }
    // Prefer explicit green count when present
    let streams_green = row
        .get("streams")
        .and_then(|v| v.get("green"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(streams_green);

    let plays = row
        .get("play")
        .and_then(|v| v.get("plays"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut servers_played = BTreeSet::new();
    let mut streams_play_ok = 0usize;
    for p in &plays {
        let ok = p.get("result").and_then(|r| r.get("ok")) == Some(&json!(true));
        if !ok {
            continue;
        }
        streams_play_ok += 1;
        if let Some(name) = p.get("server").and_then(|v| v.as_str()) {
            servers_played.insert(name.to_string());
        } else if let Some(i) = p.get("index").and_then(|v| v.as_u64()) {
            if let Some(s) = streams.get(i as usize) {
                servers_played.insert(stream_label(s));
            }
        } else if let Some(url) = p.get("url").and_then(|v| v.as_str()) {
            if let Some(s) = streams
                .iter()
                .find(|x| x.get("url").and_then(|u| u.as_str()) == Some(url))
            {
                servers_played.insert(stream_label(s));
            }
        }
    }

    PluginStats {
        servers_total: servers_all.len(),
        servers_green: servers_green.len(),
        servers_played: servers_played.len(),
        streams_total,
        streams_probed,
        streams_green,
        streams_play_tried: plays.len(),
        streams_play_ok,
    }
}

pub fn render_report_md(data: &Value) -> String {
    let mut s = String::new();
    s.push_str("# Provider audit report\n\n");
    if let Some(meta) = data.get("meta") {
        s.push_str(&format!(
            "- run: `{}`\n- through: {}\n- pack: `{}`\n- jobs: {}\n\n",
            meta.get("run_id").and_then(|v| v.as_str()).unwrap_or("-"),
            meta.get("through").and_then(|v| v.as_u64()).unwrap_or(0),
            meta.get("pack").and_then(|v| v.as_str()).unwrap_or("-"),
            meta.get("jobs").and_then(|v| v.as_u64()).unwrap_or(1),
        ));
    }

    s.push_str("Counts are **per provider** (one pack plugin).\n\n");
    s.push_str("| column | meaning |\n");
    s.push_str("| --- | --- |\n");
    s.push_str("| extract | provider returned ≥1 stream for a fixture |\n");
    s.push_str(
        "| servers | `green/total` — distinct server labels that had a green URL / all labels seen in extract |\n",
    );
    s.push_str(
        "| streams | `played/green/total` — mpv ok / HTTP green / all extracted stream rows |\n",
    );
    s.push_str("| srv_play | distinct servers with ≥1 stream that actually played |\n\n");
    s.push_str(
        "Per-stream rows are under **Stream detail**. `not_probed` = this run did not HTTP-check that row.\n\n",
    );

    let rows = data
        .get("plugins")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut sum = PluginStats::default();
    let mut extract_ok = 0usize;
    let mut stats_by_row: Vec<PluginStats> = Vec::with_capacity(rows.len());
    for row in &rows {
        let st = plugin_stats(row);
        sum.servers_total += st.servers_total;
        sum.servers_green += st.servers_green;
        sum.servers_played += st.servers_played;
        sum.streams_total += st.streams_total;
        sum.streams_probed += st.streams_probed;
        sum.streams_green += st.streams_green;
        sum.streams_play_tried += st.streams_play_tried;
        sum.streams_play_ok += st.streams_play_ok;
        if row
            .get("extract")
            .and_then(|v| v.get("bucket"))
            .and_then(|v| v.as_str())
            == Some("ok")
        {
            extract_ok += 1;
        }
        stats_by_row.push(st);
    }

    s.push_str("## Totals\n\n");
    s.push_str(&format!(
        "- providers: **{}** (extract ok: **{}**)\n",
        rows.len(),
        extract_ok
    ));
    s.push_str(&format!(
        "- servers green/total (sum): **{}/{}**\n",
        sum.servers_green, sum.servers_total
    ));
    s.push_str(&format!(
        "- servers that played (sum of distinct): **{}**\n",
        sum.servers_played
    ));
    s.push_str(&format!(
        "- streams played/green/total: **{}/{}/{}**\n",
        sum.streams_play_ok, sum.streams_green, sum.streams_total
    ));
    s.push_str(&format!("- streams probed: **{}**\n\n", sum.streams_probed));

    if let Some(buckets) = data.get("buckets").and_then(|v| v.as_object()) {
        s.push_str("## Extract buckets\n\n");
        for (k, v) in buckets {
            s.push_str(&format!("- **{k}**: {v}\n"));
        }
        s.push('\n');
    }

    s.push_str("## Providers\n\n");
    s.push_str(
        "| id | extract | servers green/total | streams played/green/total | srv_play | drift | notes |\n",
    );
    s.push_str("| --- | --- | ---: | ---: | ---: | --- | --- |\n");
    for (row, st) in rows.iter().zip(stats_by_row.iter()) {
        let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("-");
        let extract = row
            .get("extract")
            .and_then(|v| v.get("bucket"))
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let drift = row
            .get("drift")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .filter(|x| !x.is_empty())
            .unwrap_or_else(|| "-".into());
        let notes = sanitize_cell(
            row.get("extract")
                .and_then(|v| v.get("error"))
                .and_then(|v| v.as_str())
                .unwrap_or(""),
            80,
        );
        s.push_str(&format!(
            "| `{id}` | {extract} | {}/{} | {}/{}/{} | {} | {drift} | {notes} |\n",
            st.servers_green,
            st.servers_total,
            st.streams_play_ok,
            st.streams_green,
            st.streams_total,
            st.servers_played,
        ));
    }

    s.push_str("\n## Stream detail\n\n");
    s.push_str("One table per provider that extracted ≥1 stream.\n\n");
    for row in &rows {
        let streams = row
            .get("extract")
            .and_then(|v| v.get("streams"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if streams.is_empty() {
            continue;
        }
        let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("-");
        let st = plugin_stats(row);
        s.push_str(&format!(
            "### `{id}` — servers {}/{} green · streams {}/{}/{} played/green/total · srv_play {}\n\n",
            st.servers_green,
            st.servers_total,
            st.streams_play_ok,
            st.streams_green,
            st.streams_total,
            st.servers_played,
        ));
        s.push_str("| # | server | probe | play | detail |\n");
        s.push_str("| ---: | --- | --- | --- | --- |\n");

        let probed = row
            .get("streams")
            .and_then(|v| v.get("probed"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut probe_by_idx = BTreeMap::new();
        for p in &probed {
            if let Some(i) = p.get("index").and_then(|v| v.as_u64()) {
                probe_by_idx.insert(i as usize, p);
            }
        }
        let plays = row
            .get("play")
            .and_then(|v| v.get("plays"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut play_by_url = BTreeMap::new();
        let mut play_by_idx = BTreeMap::new();
        for p in &plays {
            if let Some(u) = p.get("url").and_then(|v| v.as_str()) {
                play_by_url.insert(u.to_string(), p);
            }
            if let Some(i) = p.get("index").and_then(|v| v.as_u64()) {
                play_by_idx.insert(i as usize, p);
            }
        }

        for (i, stream) in streams.iter().enumerate() {
            let server = sanitize_cell(&stream_label(stream), 80);
            let url = stream.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let (probe, probe_detail) = match probe_by_idx.get(&i) {
                Some(p) if p.get("ok") == Some(&json!(true)) => (
                    "green",
                    p.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
                ),
                Some(p) => (
                    "dead",
                    p.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
                ),
                None => ("not_probed", ""),
            };
            let play_row = play_by_idx
                .get(&i)
                .copied()
                .or_else(|| play_by_url.get(url).copied());
            let (play, play_detail) = match play_row {
                Some(p) => {
                    let ok = p.get("result").and_then(|r| r.get("ok")) == Some(&json!(true));
                    let detail = p
                        .get("result")
                        .and_then(|r| {
                            r.get("error")
                                .and_then(|e| e.as_str())
                                .or_else(|| r.get("bucket").and_then(|b| b.as_str()))
                        })
                        .unwrap_or(if ok { "ok" } else { "" });
                    (if ok { "ok" } else { "fail" }, detail)
                }
                None if probe == "green" => ("not_played", ""),
                None => ("-", ""),
            };
            let detail = sanitize_cell(
                &[probe_detail, play_detail]
                    .iter()
                    .copied()
                    .filter(|x| !x.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                100,
            );
            s.push_str(&format!(
                "| {i} | {server} | {probe} | {play} | {detail} |\n"
            ));
        }
        s.push('\n');
    }

    if let Some(inv) = data.get("investigate").and_then(|v| v.as_array()) {
        if !inv.is_empty() {
            s.push_str("\n## Investigate findings\n\n");
            for row in inv {
                let id = row.get("id").and_then(|v| v.as_str()).unwrap_or("-");
                let summary = row.get("summary").and_then(|v| v.as_str()).unwrap_or("-");
                s.push_str(&format!(
                    "### `{id}`\n\n{}\n\n",
                    sanitize_cell(summary, 2000)
                ));
            }
        }
    }

    s.push_str("\n---\nGenerated from `data_report.json`.\n");
    s
}

pub fn empty_data_report(meta: Value) -> Value {
    json!({
        "meta": meta,
        "plugins": [],
        "buckets": {},
        "investigate": [],
    })
}

pub fn recount_buckets(plugins: &[Value]) -> BTreeMap<String, usize> {
    let mut buckets = BTreeMap::new();
    for row in plugins {
        let b = row
            .get("extract")
            .and_then(|v| v.get("bucket"))
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        *buckets.entry(b.to_string()).or_default() += 1;
    }
    buckets
}
