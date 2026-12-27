#!/usr/bin/env bash
# Check a running MyProxy instance end to end using the local controller.
# Usage: scripts/verify-live-proxy.sh [data-dir]
set -euo pipefail

DATA="${1:-$HOME/Library/Application Support/com.myproxy.desktop}"
eval "$(python3 - "$DATA" <<'PY'
import json, os, shlex, sys
store = json.load(open(os.path.join(sys.argv[1], "store.json")))
s = store["settings"]
print(f"PORT={s['mixedPort']!s}")
print(f"CONTROL={s['controllerPort']!s}")
print(f"SECRET={shlex.quote(s['controllerSecret'])}")
PY
)"
LOCAL="http://127.0.0.1:${CONTROL}"
auth=(-H "Authorization: Bearer ${SECRET}")

echo "== core version =="
curl -fsS "${auth[@]}" "$LOCAL/version"; echo
echo "== mode =="
curl -fsS "${auth[@]}" "$LOCAL/configs" | python3 -c 'import sys,json; j=json.load(sys.stdin); print(j["mode"])'
echo "== subscription providers =="
curl -fsS "${auth[@]}" "$LOCAL/providers/proxies" | python3 -c '
import sys,json
for k,v in json.load(sys.stdin)["providers"].items():
    if k.startswith("sub_"):
        nodes=v.get("proxies") or []
        print(k, "nodes", len(nodes), "alive", sum(1 for n in nodes if n.get("alive")))
'
echo "== selected exit =="
curl -fsS "${auth[@]}" "$LOCAL/proxies/Proxy" | python3 -c 'import sys,json; print(json.load(sys.stdin).get("now"))'
echo "== proxied egress =="
curl -fsS --noproxy '' -x "http://127.0.0.1:${PORT}" --max-time 25 -w 'HTTP:%{http_code} time:%{time_total}\n' https://api.ipify.org; echo
echo "== rule routing (CN direct) =="
curl -fsS --noproxy '' -x "http://127.0.0.1:${PORT}" --max-time 20 -o /dev/null -w 'HTTP:%{http_code} time:%{time_total}\n' https://www.baidu.com
