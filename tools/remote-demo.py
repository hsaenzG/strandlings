#!/usr/bin/env python3
"""Runs the Genesis scenario against a DEPLOYED Strandlings API using only HTTP, the way two real badges would:
the presenter registers and triggers, each badge activates itself, plays its own half of the challenge, polls its
commands and acknowledges them. Exits non-zero if any check fails.

  tools/remote-demo.py --api https://xxxx.execute-api.us-east-2.amazonaws.com --token <presenter token>
"""
import argparse
import hashlib
import json
import random
import string
import sys
import time
import urllib.error
import urllib.request


class Api:
    def __init__(self, base, token):
        self.base = base.rstrip("/")
        self.token = token

    def call(self, method, path, headers=None, body=None):
        h = {"content-type": "application/json", **(headers or {})}
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.base + path, data=data, method=method, headers=h)
        try:
            with urllib.request.urlopen(req, timeout=40) as r:
                raw = r.read()
                return r.status, (json.loads(raw) if raw[:1] in (b"{", b"[") else raw), dict(r.headers)
        except urllib.error.HTTPError as e:
            raw = e.read()
            try:
                return e.code, json.loads(raw), dict(e.headers)
            except Exception:
                return e.code, raw, dict(e.headers)

    def admin(self, method, path, body=None):
        s, v, _ = self.call(method, "/api/admin" + path, {"authorization": f"Bearer {self.token}", "x-presenter-name": "remote-demo"}, body)
        return s, v

    def device(self, id, tok, method, path, body=None):
        s, v, _ = self.call(method, f"/api/device/{id}{path}", {"x-device-token": tok}, body)
        return s, v

    def owner(self, id, tok, method, path, body=None):
        return self.call(method, f"/api/owner/{id}{path}", {"x-owner-token": tok}, body)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--api", required=True)
    ap.add_argument("--token", required=True)
    ap.add_argument("--pace", type=float, default=0.0, help="seconds to pause between steps")
    a = ap.parse_args()
    api = Api(a.api, a.token)
    checks, steps = [], []

    def step(n, title, detail=""):
        steps.append((n, title, detail))
        print(f"[{n:02d}] {title} {detail}".rstrip(), flush=True)
        time.sleep(a.pace)

    def check(name, ok):
        checks.append((name, bool(ok)))
        if not ok:
            print(f"     FAILED CHECK: {name}", file=sys.stderr, flush=True)

    suffix = "".join(random.choices(string.ascii_lowercase + string.digits, k=4))
    ids = {"A": f"byte-{suffix}", "B": f"null-{suffix}"}
    tok = {}

    # 1 register two badges
    for k, personality in (("A", "curious"), ("B", "shy")):
        s, v = api.admin("POST", "/devices", {"agent_id": ids[k], "personality": personality})
        check(f"register {ids[k]}", s == 200)
        tok[k] = (v.get("device_token", ""), v.get("owner_token", ""), v.get("serial_number", ""))
    check("serial numbers are unique", tok["A"][2] != tok["B"][2] and tok["A"][2].startswith("GEN-"))
    step(1, "Registered two Genesis badges", f"{tok['A'][2]} {tok['B'][2]}")

    # 2 awakening, once
    greetings = {}
    for k in "AB":
        s, v = api.device(ids[k], tok[k][0], "POST", "/activate")
        check(f"{ids[k]} awakens", s == 200 and v.get("first_time") is True)
        greetings[k] = (v.get("greeting"), v.get("greeting_source"))
        s, v2 = api.device(ids[k], tok[k][0], "POST", "/activate")
        check(f"{ids[k]} never repeats the awakening", s == 200 and v2.get("first_time") is False)
    step(2, "Awakening played once per badge", json.dumps(greetings))

    # 3-4 first interaction, different outfits (humans win over the agent)
    for k in "AB":
        ev = {"schema_version": 1, "event_id": f"{ids[k]}-btn-1", "device_id": ids[k], "event_type": "BUTTON_PRESSED", "timestamp": int(time.time() * 1000), "payload": {"button": "middle"}}
        s, v = api.device(ids[k], tok[k][0], "POST", "/events", ev)
        check(f"{ids[k]} first interaction", s == 200 and v.get("interactions") == 1)
        s, dup = api.device(ids[k], tok[k][0], "POST", "/events", ev)
        check(f"{ids[k]} duplicate event ignored", s == 200 and dup.get("duplicate") is True)
    s, st = api.device(ids["A"], tok["A"][0], "GET", "/state")
    mine = st.get("inventory", [])
    check("Hello World reward arrived (backpack)", "agent-builder-backpack" in mine)
    s, _, _ = api.owner(ids["A"], tok["A"][1], "POST", "/equip", {"item_id": "agent-builder-backpack"})
    check("owner equips the backpack", s == 200)
    step(4, "Different accessories equipped", f"A owns {mine}")

    # 5 ambient activity chosen by the agent (Strands when the cloud is enabled)
    s, v = api.admin("POST", f"/devices/{ids['A']}/ambient")
    check("ambient decision", s == 200)
    step(5, "Ambient activity", json.dumps(v))

    # 6-7 proximity + introductions
    s, v = api.admin("POST", "/proximity", {"a": ids["A"], "b": ids["B"]})
    check("friendship established", s == 200 and v.get("friends") is True)
    step(7, "Introductions done, friendship established", json.dumps(v))

    # 8 The First Encounter (Strands writes the story; both decide independently)
    s, v = api.admin("POST", "/quests/trigger", {"a": ids["A"], "b": ids["B"], "template": "first-encounter"})
    q = v.get("quest", {})
    check("both accepted independently", s == 200 and q.get("state") == "active")
    step(8, "The First Encounter", json.dumps({"title": q.get("flavor", {}).get("title"), "source": q.get("flavor", {}).get("source"), "decisions": q.get("decisions"), "reasons": q.get("decision_reasons")}))
    qid = q.get("id", "")

    # 9 each badge plays its own half
    clues = {}
    for k in "AB":
        s, c = api.device(ids[k], tok[k][0], "GET", f"/quest/{qid}/clue")
        check(f"{ids[k]} gets its clue", s == 200)
        clues[k] = dict((i, sym) for i, sym in c.get("clue", []))
    check("the halves do not overlap", set(clues["A"]) & set(clues["B"]) == set())
    seq = {**clues["A"], **clues["B"]}
    done = None
    for i in sorted(seq):
        k = "A" if i in clues["A"] else "B"
        s, r = api.device(ids[k], tok[k][0], "POST", f"/quest/{qid}/submit", {"step": i, "symbol": seq[i]})
        check(f"step {i + 1} accepted", s == 200 and r.get("accepted_step") is True)
        done = r
    check("quest completed", bool(done) and done.get("state") == "completed")
    step(9, "Challenge completed with two badges", json.dumps(done.get("celebration", {}) if done else {}))

    # 10-12 rewards, synchronized celebration
    cel = []
    for k in "AB":
        s, st = api.device(ids[k], tok[k][0], "GET", "/state")
        check(f"{ids[k]} owns the Genesis collectibles", {"genesis-commemorative-badge", "space-explorer-helmet", "genesis-crown"} <= set(st.get("inventory", [])))
        s, cm = api.device(ids[k], tok[k][0], "GET", "/commands")
        starts = [x["start_at"] for c in cm.get("commands", []) for x in c["actions"] if x["type"] == "CELEBRATE"]
        cel.append(starts)
        top = max((c["seq"] for c in cm.get("commands", [])), default=0)
        s, ack = api.device(ids[k], tok[k][0], "POST", "/ack", {"seq": top})
        check(f"{ids[k]} acknowledges its commands", s == 200 and ack.get("acked", 0) >= 1)
    check("celebration starts at the same instant on both badges", len(cel[0]) == 1 and cel[0] == cel[1])
    step(12, "Synchronized celebration", json.dumps(cel))

    # 13 dashboard totals
    s, state, _ = api.call("GET", "/api/state")
    totals = state.get("totals", {})
    check("dashboard shows friendship and completed quest", totals.get("friendships", 0) >= 1 and totals.get("quests_completed", 0) >= 1)
    check("dashboard exposes no tokens", tok["A"][0] not in json.dumps(state) and tok["A"][1] not in json.dumps(state))
    step(13, "Dashboard", json.dumps(totals))

    # 14 consent, preview, approve, public card + QR
    s, v, _ = api.owner(ids["A"], tok["A"][1], "POST", "/consent", {"consent": True})
    link = (v or {}).get("public_link", "")
    pid = link.rsplit("/", 1)[-1]
    check("public link created with consent", s == 200 and pid.startswith("p"))
    s, png, h = api.owner(ids["A"], tok["A"][1], "GET", "/card/square")
    digest = hashlib.sha256(png).hexdigest() if isinstance(png, bytes) else ""
    check("1080x1080 PNG preview", s == 200 and isinstance(png, bytes) and png[:8] == b"\x89PNG\r\n\x1a\n" and int.from_bytes(png[16:20], "big") == 1080)
    check("approval is bound to the previewed bytes", digest == h.get("x-card-sha256", h.get("X-Card-Sha256", "")))
    s, v, _ = api.owner(ids["A"], tok["A"][1], "POST", "/card/square/approve", {"sha256": digest})
    check("card approved, not auto-published", s == 200 and v.get("published_automatically") is False)
    s, pub, _ = api.call("GET", f"/api/public/{pid}/card/square.png")
    check("approved card is served publicly", s == 200 and isinstance(pub, bytes) and pub == png)
    s, prof, _ = api.call("GET", f"/api/public/{pid}")
    leak = any(x in json.dumps(prof) for x in (tok["A"][0], tok["A"][1], ids["A"]))
    check("public profile leaks no credentials or ids", s == 200 and not leak)
    s, qr, _ = api.call("GET", f"/api/public/{pid}/qr.png")
    check("QR code", s == 200 and isinstance(qr, bytes) and qr[:4] == b"\x89PNG")
    step(14, "Shareable card approved by the owner", link)

    # 15 audit trail
    s, audit = api.admin("GET", "/audit")
    actions = {e["action"] for e in audit.get("audit", [])}
    check("presenter actions are audited", {"register_device", "simulate_proximity", "trigger_quest"} <= actions)
    step(15, "Audit log", ", ".join(sorted(actions)))

    failed = [n for n, ok in checks if not ok]
    print(json.dumps({"ok": not failed, "checks": len(checks), "failed": failed, "agents": ids}, indent=2))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
