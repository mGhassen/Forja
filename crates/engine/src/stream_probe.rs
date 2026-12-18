//! HTTP / HLS reachability probe for audit (stricter than soft app checks).

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, RANGE};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub ok: bool,
    pub reason: String,
    pub status: Option<u16>,
}

fn headers_from_value(v: Option<&Value>) -> HeaderMap {
    let mut map = HeaderMap::new();
    let Some(Value::Object(obj)) = v else {
        return map;
    };
    for (k, val) in obj {
        let Some(s) = val.as_str() else { continue };
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(s),
        ) {
            map.insert(name, value);
        }
    }
    map
}

fn looks_hls(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    l.contains(".m3u8") || l.contains("/hls") || l.contains("format=m3u8")
}

fn is_html(ct: &str, body_prefix: &[u8]) -> bool {
    let ct = ct.to_ascii_lowercase();
    if ct.contains("text/html") {
        return true;
    }
    let head =
        String::from_utf8_lossy(&body_prefix[..body_prefix.len().min(64)]).to_ascii_lowercase();
    head.contains("<!doctype html") || head.contains("<html")
}

fn magic_ok(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    // MPEG-TS sync
    if bytes[0] == 0x47 {
        return true;
    }
    // fMP4 / ISO BMFF
    if bytes.len() >= 8 {
        let box_type = &bytes[4..8];
        if box_type == b"ftyp" || box_type == b"styp" || box_type == b"moof" {
            return true;
        }
    }
    // ID3 / MPEG audio / common media — accept non-HTML binary
    !is_html("", bytes)
}

pub async fn probe_stream_url(
    client: &reqwest::Client,
    url: &str,
    headers: Option<&Value>,
) -> ProbeResult {
    if url.is_empty() || !url.contains("://") {
        return ProbeResult {
            ok: false,
            reason: "junk".into(),
            status: None,
        };
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("magnet:") || lower.contains("demo-video") {
        return ProbeResult {
            ok: false,
            reason: "junk".into(),
            status: None,
        };
    }

    let hdrs = headers_from_value(headers);
    if looks_hls(url) {
        return probe_hls(client, url, hdrs).await;
    }
    probe_range(client, url, hdrs).await
}

async fn probe_range(client: &reqwest::Client, url: &str, mut hdrs: HeaderMap) -> ProbeResult {
    hdrs.insert(RANGE, HeaderValue::from_static("bytes=0-1023"));
    let resp = match client.get(url).headers(hdrs).send().await {
        Ok(r) => r,
        Err(e) => {
            return ProbeResult {
                ok: false,
                reason: format!("network:{e}"),
                status: None,
            };
        }
    };
    let status = resp.status().as_u16();
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp.bytes().await.unwrap_or_default();
    if is_html(&ct, &bytes) {
        return ProbeResult {
            ok: false,
            reason: "html_soft_404".into(),
            status: Some(status),
        };
    }
    if status != 200 && status != 206 {
        return ProbeResult {
            ok: false,
            reason: format!("http_{status}"),
            status: Some(status),
        };
    }
    if !magic_ok(&bytes) && status == 200 && bytes.len() < 16 {
        return ProbeResult {
            ok: false,
            reason: "empty_body".into(),
            status: Some(status),
        };
    }
    ProbeResult {
        ok: true,
        reason: "range_ok".into(),
        status: Some(status),
    }
}

async fn probe_hls(client: &reqwest::Client, url: &str, hdrs: HeaderMap) -> ProbeResult {
    let resp = match client.get(url).headers(hdrs.clone()).send().await {
        Ok(r) => r,
        Err(e) => {
            return ProbeResult {
                ok: false,
                reason: format!("network:{e}"),
                status: None,
            };
        }
    };
    let status = resp.status().as_u16();
    if status != 200 {
        return ProbeResult {
            ok: false,
            reason: format!("http_{status}"),
            status: Some(status),
        };
    }
    let text = resp.text().await.unwrap_or_default();
    if !text.contains("#EXTM3U") {
        return ProbeResult {
            ok: false,
            reason: "not_m3u8".into(),
            status: Some(status),
        };
    }
    // Prefer a media playlist line (URI) or nested playlist.
    let media_uri = text.lines().find_map(|line| {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            return None;
        }
        Some(t.to_string())
    });
    let Some(uri) = media_uri else {
        return ProbeResult {
            ok: false,
            reason: "no_playlist_uri".into(),
            status: Some(status),
        };
    };
    let media_url = resolve_relative(url, &uri);
    // If nested master, one more hop.
    let media_text = match client.get(&media_url).headers(hdrs.clone()).send().await {
        Ok(r) => r.text().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    let (playlist, playlist_base): (String, String) = if media_text.contains("#EXTINF") {
        (media_text, media_url.clone())
    } else if text.contains("#EXTINF") {
        (text.clone(), url.to_string())
    } else if media_text.contains("#EXTM3U") {
        let nested = media_text.lines().find_map(|line| {
            let t = line.trim();
            if t.is_empty() || t.starts_with('#') {
                None
            } else {
                Some(resolve_relative(&media_url, t))
            }
        });
        if let Some(u) = nested {
            let nested_text = match client.get(&u).headers(hdrs.clone()).send().await {
                Ok(r) => r.text().await.unwrap_or_default(),
                Err(_) => String::new(),
            };
            (nested_text, u)
        } else {
            (String::new(), url.to_string())
        }
    } else {
        (String::new(), url.to_string())
    };

    let segment = playlist.lines().find_map(|line| {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            None
        } else {
            Some(t.to_string())
        }
    });
    let Some(seg) = segment else {
        return ProbeResult {
            ok: false,
            reason: "no_segment".into(),
            status: Some(status),
        };
    };
    let seg_url = resolve_relative(&playlist_base, &seg);
    let mut seg_hdrs = hdrs;
    seg_hdrs.insert(RANGE, HeaderValue::from_static("bytes=0-1023"));
    let seg_resp = match client.get(&seg_url).headers(seg_hdrs).send().await {
        Ok(r) => r,
        Err(e) => {
            return ProbeResult {
                ok: false,
                reason: format!("segment_network:{e}"),
                status: None,
            };
        }
    };
    let seg_status = seg_resp.status().as_u16();
    let bytes = seg_resp.bytes().await.unwrap_or_default();
    if seg_status != 200 && seg_status != 206 {
        return ProbeResult {
            ok: false,
            reason: format!("segment_http_{seg_status}"),
            status: Some(seg_status),
        };
    }
    if is_html("", &bytes) {
        return ProbeResult {
            ok: false,
            reason: "segment_html".into(),
            status: Some(seg_status),
        };
    }
    ProbeResult {
        ok: true,
        reason: "hls_segment_ok".into(),
        status: Some(seg_status),
    }
}

fn resolve_relative(base: &str, rel: &str) -> String {
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    if let Ok(base_url) = url::Url::parse(base) {
        if let Ok(joined) = base_url.join(rel) {
            return joined.to_string();
        }
    }
    rel.to_string()
}

pub fn stream_headers_value(stream: &Value) -> Option<&Value> {
    stream.get("headers")
}

pub async fn probe_top_streams(
    client: &reqwest::Client,
    streams: &[Value],
    max_k: usize,
) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, stream) in streams.iter().enumerate() {
        if out.len() >= max_k {
            break;
        }
        let url = stream.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let result = probe_stream_url(client, url, stream_headers_value(stream)).await;
        out.push(serde_json::json!({
            "index": i,
            "url": url,
            "ok": result.ok,
            "reason": result.reason,
            "status": result.status,
            "server": stream_headers_label(stream),
        }));
    }
    out
}

fn stream_headers_label(stream: &Value) -> String {
    stream
        .get("name")
        .or_else(|| stream.get("title"))
        .or_else(|| stream.get("server"))
        .and_then(|v| v.as_str())
        .unwrap_or("?")
        .to_string()
}

pub fn default_probe_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .map_err(|e| e.to_string())
}
