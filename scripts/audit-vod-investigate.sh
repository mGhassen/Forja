#!/usr/bin/env bash
# Optional LLM / host investigation — run BY CHOICE after audit-vod.sh.
#
#   ./scripts/audit-vod-investigate.sh --from=target/audit/run-… --plugin=vidsrc
#   ./scripts/audit-vod-investigate.sh --from=… --failed-only
#
# Writes investigate.json + INVESTIGATE_AGENT.md and merges a section into report.md.
# Deterministic host redirect checks run here; deeper LLM analysis is for you/agent
# using INVESTIGATE_AGENT.md (does not auto-edit packs).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

FROM=""
PLUGINS=()
FAILED_ONLY=0
ASSETS="$(cd "$ROOT/../forja-packs/providers" 2>/dev/null && pwd || true)"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --from=*) FROM="${1#*=}"; shift ;;
    --from) FROM="$2"; shift 2 ;;
    --plugin=*) PLUGINS+=("${1#*=}"); shift ;;
    --plugin|-p) PLUGINS+=("$2"); shift 2 ;;
    --failed-only) FAILED_ONLY=1; shift ;;
    --assets=*) ASSETS="${1#*=}"; shift ;;
    *) echo "unknown arg: $1"; exit 1 ;;
  esac
done

if [[ -z "$FROM" || ! -f "$FROM/data_report.json" ]]; then
  echo "need --from=DIR with data_report.json"
  exit 1
fi

python3 - "$FROM" "$ASSETS" "$FAILED_ONLY" "${PLUGINS[@]+${PLUGINS[@]}}" <<'PY'
import json, os, re, sys, urllib.request, ssl
from pathlib import Path

from_dir = Path(sys.argv[1])
assets = Path(sys.argv[2]) if sys.argv[2] else None
failed_only = sys.argv[3] == "1"
plugins_arg = sys.argv[4:]

data = json.loads((from_dir / "data_report.json").read_text())
rows = data.get("plugins") or []

def bad(row):
    ex = (row.get("extract") or {}).get("bucket")
    st = (row.get("streams") or {}).get("bucket")
    pl = (row.get("play") or {}).get("bucket")
    drift = row.get("drift") or []
    if drift:
        return True
    if ex not in (None, "ok", "skipped"):
        return True
    if st in ("dead",):
        return True
    if pl in ("dead", "timeout"):
        return True
    return False

selected = []
if plugins_arg:
    want = set(plugins_arg)
    selected = [r for r in rows if r.get("id") in want]
elif failed_only:
    selected = [r for r in rows if bad(r)]
else:
    print("pass --plugin=ID or --failed-only", file=sys.stderr)
    sys.exit(1)

HOST_RE = re.compile(r"https?://([A-Za-z0-9.-]+\.[A-Za-z]{2,})")

def hosts_from_js(text: str):
    return sorted(set(m.group(1).lower() for m in HOST_RE.finditer(text)))

ctx = ssl.create_default_context()

def probe_host(host: str):
    out = {"host": host, "https": None, "final_url": None, "error": None}
    for scheme in ("https", "http"):
        url = f"{scheme}://{host}/"
        try:
            req = urllib.request.Request(url, method="GET", headers={"User-Agent": "ForjaAudit/1.0"})
            with urllib.request.urlopen(req, timeout=8, context=ctx) as resp:
                out["https" if scheme == "https" else "http"] = resp.status
                out["final_url"] = resp.geturl()
                out["error"] = None
                break
        except Exception as e:
            out["error"] = str(e)
    return out

findings = []
for row in selected:
    pid = row.get("id")
    entry = None
    # resolve entry from assets manifest
    js_hosts = row.get("js_hosts") or []
    code = ""
    if assets and (assets / "manifest.json").is_file():
        man = json.loads((assets / "manifest.json").read_text())
        for p in man.get("plugins") or []:
            if p.get("id") == pid:
                entry = p.get("entry")
                break
        if entry and (assets / entry).is_file():
            code = (assets / entry).read_text(errors="ignore")
            js_hosts = hosts_from_js(code) or js_hosts

    probes = [probe_host(h) for h in js_hosts[:12]]
    moved = []
    for pr in probes:
        final = pr.get("final_url") or ""
        if final and pr["host"] not in final:
            moved.append({"from": pr["host"], "to": final})

    summary_lines = [
        f"Plugin `{pid}` investigation (deterministic host probes).",
        f"- extract: {(row.get('extract') or {}).get('bucket')}",
        f"- streams: {(row.get('streams') or {}).get('bucket')}",
        f"- play: {(row.get('play') or {}).get('bucket')}",
        f"- drift flags: {row.get('drift') or []}",
        f"- js hosts probed: {len(probes)}",
    ]
    if moved:
        summary_lines.append("- possible host moves:")
        for m in moved:
            summary_lines.append(f"  - {m['from']} → {m['to']}")
    else:
        summary_lines.append("- no clear redirect host-move from embedded domains")
    summary_lines.append(
        "- Next: open INVESTIGATE_AGENT.md and run an agent/LLM pass for API/server shape changes."
    )

    findings.append({
        "id": pid,
        "entry": entry,
        "js_hosts": js_hosts,
        "probes": probes,
        "possible_moves": moved,
        "summary": "\n".join(summary_lines),
        "suggested_fix": (
            "Update pack base URL / hosts if redirects point elsewhere; "
            "then re-run audit-vod --plugin=" + str(pid)
        ),
    })

inv_path = from_dir / "investigate.json"
inv_path.write_text(json.dumps({"findings": findings}, indent=2) + "\n")

agent = from_dir / "INVESTIGATE_AGENT.md"
agent.write_text(
    "# Provider investigate (LLM / agent)\n\n"
    "You chose to investigate these providers after an audit run.\n\n"
    "Read `investigate.json` and `data_report.json` in this folder.\n"
    "For each finding: check whether the upstream host moved, whether API/embed/CDN servers changed, "
    "fetch candidate pages, and propose a concrete pack JS fix. Do **not** auto-edit packs unless asked.\n\n"
    "Plugins:\n"
    + "\n".join(f"- `{f['id']}`" for f in findings)
    + "\n"
)

# merge into data_report + report.md
data["investigate"] = findings
(from_dir / "data_report.json").write_text(json.dumps(data, indent=2) + "\n")

# append section to report.md
report = from_dir / "report.md"
body = report.read_text() if report.is_file() else "# Provider audit report\n\n"
# strip old investigate section if re-run
marker = "\n## Investigate findings\n"
if marker in body:
    body = body.split(marker)[0].rstrip() + "\n"
body += marker + "\n"
for f in findings:
    body += f"### `{f['id']}`\n\n{f['summary']}\n\n"
body += "\nSee also `investigate.json` and `INVESTIGATE_AGENT.md`.\n"
report.write_text(body)

print(f"wrote {inv_path}")
print(f"wrote {agent}")
print(f"updated {report}")
PY
