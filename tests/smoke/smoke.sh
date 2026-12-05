#!/usr/bin/env bash
# aigw smoke test — isolated: test ports only (12321/12322, fakes on 1239x).
# Never touches real services (:1234/:1237/:1239/:1246/:3020/:3000).
set -u
cd /tmp/aigw-test
AIGW=/workspace/aigw/target/debug/aigw
# kill strays from earlier runs (bracket trick: pattern must not match this script's own cmdline)
pkill -f "fake_[p]reset.py" 2>/dev/null
pkill -f "target/debu[g]/aigw" 2>/dev/null
sleep 0.5
PASS=0; FAIL=0
ok()  { echo "  PASS: $1"; PASS=$((PASS+1)); }
bad() { echo "  FAIL: $1"; FAIL=$((FAIL+1)); }
check() { # name expected actual
  if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 (want [$2] got [$3])"; fi
}
jget() { python3 -c 'import json,sys
d=json.load(sys.stdin)
try:
    print(eval(sys.argv[1]))
except Exception:
    print("")' "$1" 2>/dev/null; }

cleanup() {
  [ -n "${AIGW_PID:-}" ] && kill "$AIGW_PID" 2>/dev/null
  [ -n "${AIGW_PID2:-}" ] && kill "$AIGW_PID2" 2>/dev/null
  [ -n "${REMOTE_PID:-}" ] && kill "$REMOTE_PID" 2>/dev/null
  pkill -f "fake_preset.py" 2>/dev/null
  wait 2>/dev/null
}
trap cleanup EXIT

rm -rf cache-a cache-b; mkdir -p cache-a cache-b

echo "== phase A: routing / queue / gate / lifecycle (port 12321) =="
export AIGW_CONFIG_PATH=/tmp/aigw-test/config.yaml
export AIGW_CACHE_DIR=/tmp/aigw-test/cache-a
"$AIGW" run > aigw-a.log 2>&1 &
AIGW_PID=$!
for i in $(seq 1 40); do
  curl -sf http://127.0.0.1:12321/health >/dev/null 2>&1 && break
  sleep 0.25
done

# 1. health + models catalog
code=$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:12321/health)
check "health 200" "200" "$code"
dm=$(curl -s http://127.0.0.1:12321/health | jget "d['default_model']")
check "health default_model" "local:fake1" "$dm"
okm=$(curl -s http://127.0.0.1:12321/v1/models | python3 -c '
import json,sys
ids={m["id"] for m in json.load(sys.stdin)["data"]}
print(all(x in ids for x in ["default","local:fake1","local:fake2","local:fake3","fakremote:echo"]))')
check "models catalog lists default+local+remote" "True" "$okm"

# 2. 503 for a preset that is not running (no auto-start)
resp=$(curl -s -X POST http://127.0.0.1:12321/v1/chat/completions \
  -H 'Content-Type: application/json' -d '{"model":"local:fake2","messages":[]}')
code503=$(echo "$resp" | jget "d['error']['code']")
check "503 preset_not_running" "preset_not_running" "$code503"

# 3. admin start fake2 (blocking health-wait)
st=$(curl -s -X POST 'http://127.0.0.1:12321/admin/presets/fake2/start?block_secs=10' | jget "d['status']")
check "admin start fake2" "running" "$st"

# 4. chat completion through fake2 + model rewrite
resp=$(curl -s -X POST http://127.0.0.1:12321/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"local:fake2","messages":[{"role":"user","content":"hi"}]}')
check "chat content" "served-by:fake2" "$(echo "$resp" | jget "d['choices'][0]['message']['content']")"
check "model rewritten to request ref" "local:fake2" "$(echo "$resp" | jget "d['model']")"

# 5. SSE streaming + finish_reason capture
sse=$(curl -s -N -X POST http://127.0.0.1:12321/v1/chat/completions \
  -H 'Content-Type: application/json' -d '{"model":"local:fake2","messages":[],"stream":true}')
case "$sse" in *"[DONE]"*) ok "SSE [DONE] passthrough" ;; *) bad "SSE [DONE]" ;; esac
case "$sse" in *'"finish_reason":"stop"'*) ok "SSE finish_reason stop" ;; *) bad "SSE finish_reason" ;; esac
case "$sse" in *'"model":"local:fake2"'*) ok "SSE model rewrite" ;; *) bad "SSE model rewrite" ;; esac

# 6. concurrency: fake1 has delay 0.6 + concurrency 1 -> 3 parallel must serialize
body=$(curl -s -X POST 'http://127.0.0.1:12321/admin/presets/fake1/start?block_secs=10')
st=$(echo "$body" | jget "d['status']")
[ -n "$st" ] || echo "    (start response: $body)"
check "admin start fake1" "running" "$st"
t0=$(date +%s%N)
PIDS=""
for i in 1 2 3; do
  curl -s -o /dev/null -X POST http://127.0.0.1:12321/v1/chat/completions \
    -H 'Content-Type: application/json' -d '{"model":"local:fake1","messages":[]}' &
  PIDS="$PIDS $!"
done
wait $PIDS
t1=$(date +%s%N)
ms=$(( (t1 - t0) / 1000000 ))
if [ "$ms" -ge 1500 ]; then ok "concurrency=1 serialized 3 requests (${ms}ms)"; else bad "concurrency serialized (${ms}ms < 1500)"; fi

# 7. fallback: hold fake1's slot, prefs [local:fake1|fakremote:echo] -> remote serves
python3 fake_preset.py --port 12394 > remote-fake.log 2>&1 &
REMOTE_PID=$!
sleep 0.4
curl -s -o /dev/null -X POST http://127.0.0.1:12321/v1/chat/completions \
  -H 'Content-Type: application/json' -d '{"model":"local:fake1","messages":[]}' &
HOLD=$!
sleep 0.15
resp=$(curl -s -X POST http://127.0.0.1:12321/v1/chat/completions \
  -H 'Content-Type: application/json' -H 'x-aigw-session: s-fb' \
  -H 'x-aigw-model: local:fake1|fakremote:echo' \
  -d '{"model":"local:fake1","messages":[]}')
check "fallback to remote when local maxed" "served-by:echo-model" \
  "$(echo "$resp" | jget "d['choices'][0]['message']['content']")"
wait $HOLD 2>/dev/null

# 8. gate + Q4: fake3 finishes with tool_calls (non-terminal) -> session stays active
st=$(curl -s -X POST 'http://127.0.0.1:12321/admin/presets/fake3/start?block_secs=10' | jget "d['status']")
check "admin start fake3" "running" "$st"
curl -s -o /dev/null -X POST http://127.0.0.1:12321/admin/turns \
  -H 'Content-Type: application/json' \
  -d '{"session":"s1","turn":"t1","phase":"start","models":["local:fake3"]}'
curl -s -o /dev/null -X POST http://127.0.0.1:12321/v1/chat/completions \
  -H 'Content-Type: application/json' -H 'x-aigw-session: s1' -H 'x-aigw-turn: t1' \
  -d '{"model":"local:fake3","messages":[]}'
gate=$(curl -s http://127.0.0.1:12321/state | jget "[g['open'] for g in d['gates'] if g['preset']=='fake3'][0]")
check "gate closed: active tool_calls session + turn" "False" "$gate"
curl -s -o /dev/null -X POST http://127.0.0.1:12321/admin/turns \
  -H 'Content-Type: application/json' -d '{"session":"s1","turn":"t1","phase":"end"}'
gate=$(curl -s http://127.0.0.1:12321/state | jget "[g['open'] for g in d['gates'] if g['preset']=='fake3'][0]")
check "gate still closed after turn end (session active)" "False" "$gate"

# Q4: untagged request waits while the tracked session is active (quiet=3s in test cfg)
t0=$(date +%s%N)
curl -s -o /dev/null -X POST http://127.0.0.1:12321/v1/chat/completions \
  -H 'Content-Type: application/json' -d '{"model":"local:fake1","messages":[]}'
t1=$(date +%s%N)
ms=$(( (t1 - t0) / 1000000 ))
if [ "$ms" -ge 2500 ]; then ok "untagged waited for tracked session (${ms}ms)"; else bad "untagged wait (${ms}ms < 2500)"; fi
gate=$(curl -s http://127.0.0.1:12321/state | jget "[g['open'] for g in d['gates'] if g['preset']=='fake3'][0]")
check "gate open after quiet timeout" "True" "$gate"

# 9. crash restart: kill -9 fake2's process -> monitor restarts it
pid2=$(curl -s http://127.0.0.1:12321/state | jget "[p['pid'] for p in d['presets'] if p['alias']=='fake2'][0]")
kill -9 "$pid2"
restarted=""
for i in $(seq 1 24); do
  sleep 0.5
  ph=$(curl -s http://127.0.0.1:12321/state | jget "[p['phase'] for p in d['presets'] if p['alias']=='fake2'][0]")
  rs=$(curl -s http://127.0.0.1:12321/state | jget "[p['restarts'] for p in d['presets'] if p['alias']=='fake2'][0]")
  if [ "$ph" = "running" ] && [ "${rs:-0}" -ge 1 ]; then restarted="yes"; break; fi
done
check "crashed preset auto-restarted" "yes" "$restarted"

# 10. deliberate stop stays stopped
curl -s -o /dev/null -X POST http://127.0.0.1:12321/admin/presets/fake2/stop
sleep 3
ph=$(curl -s http://127.0.0.1:12321/state | jget "[p['phase'] for p in d['presets'] if p['alias']=='fake2'][0]")
check "deliberate stop stays stopped" "stopped" "$ph"

kill $AIGW_PID 2>/dev/null; wait $AIGW_PID 2>/dev/null

echo "== phase B: auth (port 12322, key required even from loopback) =="
export AIGW_CONFIG_PATH=/tmp/aigw-test/config-auth.yaml
export AIGW_CACHE_DIR=/tmp/aigw-test/cache-b
export AIGW_TEST_KEY=smoke-key
"$AIGW" run > aigw-b.log 2>&1 &
AIGW_PID2=$!
for i in $(seq 1 40); do
  curl -sf http://127.0.0.1:12322/health >/dev/null 2>&1 && break
  sleep 0.25
done
code=$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:12322/health)
check "health needs no key" "200" "$code"
code=$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:12322/v1/models)
check "models without key -> 401" "401" "$code"
code=$(curl -s -o /dev/null -w '%{http_code}' -H 'Authorization: Bearer wrong' http://127.0.0.1:12322/v1/models)
check "models wrong key -> 401" "401" "$code"
code=$(curl -s -o /dev/null -w '%{http_code}' -H 'Authorization: Bearer smoke-key' http://127.0.0.1:12322/v1/models)
check "models with key -> 200" "200" "$code"
kill $AIGW_PID2 2>/dev/null; wait $AIGW_PID2 2>/dev/null

echo
echo "RESULT: $PASS passed, $FAIL failed"
[ "$FAIL" -eq 0 ]