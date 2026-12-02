#!/usr/bin/env python3
"""Measures the agent turn on Amazon Bedrock AgentCore Runtime: the first call of a new session (the microVM is created)
against later calls of the same session (the microVM is warm). Needs a valid AWS session and the deployed runtime.

  AWS_PROFILE=free-tier-Strands python3 tools/agentcore-latency.py --agent hackgdl-1228 --calls 4
  python3 tools/agentcore-latency.py --agent hackgdl-1228 --sessions 2 --calls 3      # two creatures' worth of sessions

Each call is a real turn: the creature decides something with Amazon Bedrock and the result is committed to DynamoDB.
"""
import argparse, json, os, subprocess, sys, tempfile, time, uuid


def aws(*args):
    p = subprocess.run(["aws", *args], capture_output=True, text=True)
    if p.returncode != 0:
        raise SystemExit(f"aws {' '.join(args[:3])} failed: {p.stderr.strip()[:400]}")
    return p.stdout


def runtime_arn(stack):
    out = json.loads(aws("cloudformation", "describe-stacks", "--stack-name", stack, "--query", "Stacks[0].Outputs", "--output", "json"))
    for o in out:
        if o["OutputKey"] == "AgentRuntimeArn":
            return o["OutputValue"]
    raise SystemExit("the stack has no AgentRuntimeArn output: was it deployed with AgentCore?")


def invoke(arn, session, op):
    with tempfile.TemporaryDirectory() as d:
        payload = os.path.join(d, "in.json")
        out = os.path.join(d, "out.json")
        open(payload, "w").write(json.dumps(op))
        t = time.time()
        aws("bedrock-agentcore", "invoke-agent-runtime", "--agent-runtime-arn", arn, "--runtime-session-id", session,
            "--content-type", "application/json", "--accept", "application/json", "--payload", f"fileb://{payload}", out)
        dt = time.time() - t
        body = json.loads(open(out).read() or "{}")
    return dt, body


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--agent", required=True, help="creature id, e.g. hackgdl-1228")
    ap.add_argument("--stage", default="demo")
    ap.add_argument("--calls", type=int, default=4)
    ap.add_argument("--sessions", type=int, default=1, help="how many separate sessions (new microVMs) to measure")
    a = ap.parse_args()
    arn = runtime_arn(f"Strandlings-{a.stage}")
    print(f"runtime {arn}")
    rows = []
    for s in range(a.sessions):
        # a fresh session id means a fresh microVM, so the first call includes its start-up
        session = f"strandlings-latency-probe-{uuid.uuid4().hex}"
        for i in range(a.calls):
            dt, body = invoke(arn, session, {"op": "ambient", "agent": a.agent})
            kind = "new session (cold)" if i == 0 else "same session (warm)"
            rows.append((s + 1, i + 1, kind, dt, body.get("ok"), (body.get("summary") or body.get("error") or "")[:70]))
            print(f"session {s+1} call {i+1}  {kind:20s} {dt:6.2f} s  ok={body.get('ok')}  {rows[-1][5]}")
    cold = [r[3] for r in rows if r[1] == 1]
    warm = [r[3] for r in rows if r[1] > 1]
    print()
    if cold: print(f"cold  (new session): median {sorted(cold)[len(cold)//2]:.2f} s over {len(cold)}")
    if warm: print(f"warm  (same session): median {sorted(warm)[len(warm)//2]:.2f} s over {len(warm)}")
    print("Each turn includes one Amazon Bedrock model call, so the warm number is mostly model time.")
