#!/usr/bin/env python3
"""Puts one HackGDL badge back to the initial egg: registers (or reuses) its creature on the deployed backend,
writes the API URL, id and device token into the badge over the USB serial console, clears the "already hatched"
flag and reboots. The badge then shows the egg and waits for MIDDLE or for the presenter to awaken it.

  /tmp/serenv/bin/python tools/provision-badge.py --id badge-02 --personality shy
  /tmp/serenv/bin/python tools/provision-badge.py --id hackgdl-1228          # already registered: only resets

Needs: pyserial (uv venv /tmp/serenv && uv pip install --python /tmp/serenv/bin/python pyserial),
~/.strandlings/demo.token, and the badge's firmware console (`help` answers "commands: show | set ...").
Device tokens are saved to ~/.strandlings/badges/<id>.json (mode 600) and never printed.
DTR/RTS stay low on purpose: toggling them can drop the ESP32-S3 into ROM download mode.
"""
import argparse, glob, json, os, sys, time, urllib.request, urllib.error

import serial

API = os.environ.get("STRANDLINGS_API", "https://5l4itcv3ch.execute-api.us-east-2.amazonaws.com")
HOME = os.path.expanduser("~/.strandlings")
NAMES = {"curious": "Byte", "sarcastic": "Kernel", "shy": "Null", "energetic": "Nova"}


def http(method, path, body=None):
    tok = open(f"{HOME}/demo.token").read().strip()
    req = urllib.request.Request(API + path, method=method, data=json.dumps(body).encode() if body is not None else None,
                                 headers={"authorization": f"Bearer {tok}", "content-type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, json.loads(r.read() or b"{}")
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"{}")


def find_port(wait):
    end = time.time() + wait
    while time.time() < end:
        ports = sorted(glob.glob("/dev/cu.usbmodem*"))
        if ports:
            return ports[0]
        time.sleep(1)
    sys.exit("no badge found on USB (/dev/cu.usbmodem*)")


class Console:
    def __init__(self, port, secret=""):
        self.secret = secret
        self.s = serial.Serial()
        self.s.port, self.s.baudrate, self.s.timeout = port, 115200, 0.3
        self.s.dtr = False
        self.s.rts = False
        self.s.open()

    def read(self, t):
        end, out = time.time() + t, b""
        while time.time() < end:
            out += self.s.read(512)
        return out.decode(errors="replace")

    def cmd(self, c, wait=1.0):
        self.s.write((c + "\r\n").encode())
        time.sleep(0.1)
        return self.read(wait)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--id", required=True, help="agent id, e.g. badge-02")
    ap.add_argument("--personality", default="curious", choices=list(NAMES))
    ap.add_argument("--name", help="creature name (default: the personality's name)")
    ap.add_argument("--force", action="store_true", help="overwrite a badge that already belongs to another registered creature")
    ap.add_argument("--wait", type=int, default=90, help="seconds to wait for the badge on USB")
    a = ap.parse_args()

    ssid, pw = os.environ.get("BADGE_WIFI_SSID"), os.environ.get("BADGE_WIFI_PASS")  # env, so the password never shows in `ps`
    port = find_port(a.wait)
    print("badge on", port)
    c = Console(port)
    c.s.reset_input_buffer()
    if "commands: show" not in c.cmd("help", 1.5):
        sys.exit("this badge does not answer the Strandlings console: it needs the firmware flashed first (ask before flashing)")
    show = c.cmd("show", 1.5)
    cur = next((l.split("id=")[1].split()[0] for l in show.splitlines() if " id=" in l), "")
    known = {os.path.basename(f)[:-5] for f in glob.glob(f"{HOME}/badges/*.json")} | {os.path.basename(f)[6:-5] for f in glob.glob(f"{HOME}/badge-*.json")}
    if cur and cur != a.id and cur in known and not a.force:
        sys.exit(f"this badge is already {cur}, not {a.id}. Is it the one you just unplugged? Plug the next badge (or use --force).")
    os.makedirs(f"{HOME}/badges", exist_ok=True)
    os.chmod(f"{HOME}/badges", 0o700)
    legacy = f"{HOME}/badge-{a.id}.json"
    path = f"{HOME}/badges/{a.id}.json"
    creds = None
    for p in (path, legacy):
        if os.path.exists(p):
            creds = json.load(open(p)); break

    if creds is None:
        st, v = http("POST", "/api/admin/devices", {"agent_id": a.id, "name": a.name, "personality": a.personality, "virtual": False})
        if st != 200:
            sys.exit(f"register failed ({st}): {v}")
        creds = v
        with open(path, "w") as f:
            json.dump(v, f, indent=1)
        os.chmod(path, 0o600)
        print(f"registered {a.id} as {v['name']} ({v['species']}), serial {v['serial_number']}")
    else:
        st, v = http("POST", f"/api/admin/devices/{a.id}/reset")
        print(f"backend reset {a.id}: {st}")
    token = creds["device_token"]

    print("before:", [l.replace(token, "***") for l in show.splitlines() if l.startswith(("ssid=", "awakened="))])
    if ssid and pw:
        c.cmd(f"set ssid {ssid}"); c.cmd(f"set pass {pw}")
    c.cmd(f"set api {API}"); c.cmd(f"set id {a.id}"); c.cmd(f"set token {token}")
    print(c.cmd("reset").strip()[-80:])
    after = c.cmd("show", 1.5).replace(token, "***")
    print("after:", [l for l in after.splitlines() if l.startswith(("ssid=", "awakened="))][:2])
    c.s.write(b"reboot\r\n")
    time.sleep(0.5)
    print("rebooting. The badge shows the egg once Wi-Fi is up.")


if __name__ == "__main__":
    main()
