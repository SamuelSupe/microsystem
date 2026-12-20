#!/usr/bin/env python3
"""Read-only audit of mobile_soak reports and guest UART logs. Never opens the disk image."""
import argparse
import hashlib
import json
import re
from pathlib import Path


NOTE = "/home/micro/Documents/note-1.txt"
SAMPLE = re.compile(r"free_frames=(\d+) kernel_heap=(\d+)/(\d+) irq=(\d+) ipc=(\d+)\n")
ERROR = re.compile(
    r"\[panic\]|DMA fault|DMA completion timeout|\[service\] stopped|restart-budget-exhausted"
    r"|restart-failed=true|restarting=true|save failed|draft failed|timed out|degraded=true"
    r"|\[power\] (?:blocked=|suspend=|resume failed)|\[resource\] (?:reclaim skipped|freeze deferred)"
    r"|\[jobs\] (?:stopped|event=(?:Expired|Failed)|repeated .*accepted=true)"
)


def check(ok, message):
    if not ok:
        raise ValueError(message)


def uart(directory, boot, complete):
    log = (directory / f"{boot}.log").read_text(errors="replace")
    bad = ERROR.search(log)
    check(not bad, f"{boot}: {bad and bad[0]}")
    # The boot self-tests deliberately fault several tasks before the first frame.
    check(log.count("[mobile] first frame") == 1 and "[fault]" not in log.partition("[mobile] first frame")[2],
          f"{boot}: missing first frame, restart or runtime fault")
    if complete:
        check(log.count("[system] shutdown") == 1, f"{boot}: no clean shutdown")
    return log


def readback(row, log, boot, i):
    body = ("abcdefghijklmnopqrstuvwxyz" * ((i + 25) // 26))[:i]
    digest = hashlib.sha256(body.encode()).hexdigest()
    check((row["boot"], row["note"], row["revision"], row["bytes"], row["sha256"])
          == (boot, NOTE, i, i, digest), f"{boot} revision {i}: bad readback report")
    check(f"cat {NOTE}\n" in log and f"\nMSNOTE1 {i}\n{body}\nmicro> " in log,
          f"{boot} revision {i}: UART content mismatch")


def transfer(log, i):
    prefix = f"cycle {i}: "
    jobs = re.findall(r"\[jobs\] ([^\n]+)", log)
    offline = i % 3 == 1
    controls = [f"started id={i} lease=15", f"repeated id={i} accepted=false"]
    if offline:
        controls = ["online=false", *controls, "online=true"]
    check([j for j in jobs if not j.startswith("event=")] == controls,
          prefix + "bad job ID, duplicate handling or network transitions")
    events = re.findall(r"\[jobs\] event=(\w+)\((\d+)\) received=(\d+) work_ns=(\d+)", log)
    retries = sum(kind == "Retry" for kind, *_ in events)
    check((1 <= retries <= 3 if offline else retries == 0)
          and len(events) + len(controls) == len(jobs)
          and [kind for kind, *_ in events] == ["Retry"] * retries + ["Progress"] * 5 + ["Completed"],
          prefix + "unexpected retry, packet or completion sequence")
    work = [int(e[3]) for e in events]
    check(work == sorted(work) and work[-1] > 0 and all(
        int(job) == i and int(received) == (24576 if kind == "Completed" else 0)
        for kind, job, received, _ in events), prefix + "receipt, work or ID mismatch")
    check(log.index(f"started id={i} ") < log.index("[mobile] screen=off")
          < log.index(f"event=Completed({i})") < log.index("[power] wake=touch"),
          prefix + "delivery outside screen-off period")
    if offline:
        check(log.index(f"event=Retry({i})") < log.index("[jobs] online=true")
              < log.index(f"event=Progress({i})"), prefix + "bad reconnect sequence")
    return retries, work[-1]


def preview(log, i):
    # A screen marker alone is also emitted when the reader fails to start.
    before, marker, after = log.partition("[mobile] screen=preview\n")
    frozen = re.search(r"app=files op=Freeze pid=(\d+) frozen=1 dispatches=(\d+)", after)
    check(marker and frozen and int(frozen[2]) > 0, f"cycle {i}: missing frozen reader after preview")
    if "[mobile] session=files" not in before:
        thaw = re.search(r"app=files op=Thaw pid=(\d+) frozen=0 dispatches=(\d+)", before)
        check(thaw and thaw[1] == frozen[1] and int(thaw[2]) < int(frozen[2]),
              f"cycle {i}: no reader dispatch after thaw")


def sessions(log, active, totals):
    for action, app in re.findall(r"(\[mobile\] session=|\[resource\] reclaimed app=)(notes|files)", log):
        launch = action == "[mobile] session="
        check((app in active) != launch, f"{app}: unpaired session or reclaim")
        (active.add if launch else active.remove)(app)
        totals["launched" if launch else "reclaim"] += 1
    totals["expired"] += log.count("reason=expiry")
    check(log.count("[gui] mica client registered ") == log.count("[mobile] session=")
          and log.count("[gui] mica client unregistered ") == log.count("[resource] reclaimed app="),
          "unexpected GUI registration or exit")


def audit(directory, rehearsal, progress):
    # The producer flushes each JSON record after the corresponding UART evidence.
    # Snapshot the report first and ignore only an unfinished last line in live mode.
    raw = (directory / "report.jsonl").read_bytes()
    if progress and not raw.endswith(b"\n"):
        raw = raw[:raw.rfind(b"\n") + 1]
    rows = [json.loads(line) for line in raw.splitlines()]
    phases = [r["phase"] for r in rows]
    check("failed" not in phases, f"producer failed: {rows[-1] if rows else ''}")
    boot = "rehearsal" if rehearsal else "soak"
    check(phases[:3] == ["start", "boot", "endurance_start"] and rows[1]["name"] == boot,
          "missing or mismatched run header")
    duration, interval = rows[2]["planned_seconds"], rows[2]["interval"]
    check((0 < duration < 86400 and interval > 0) if rehearsal else (duration, interval) == (86400, 300),
          "unexpected duration or cycle interval")
    target = (duration + interval - 1) // interval
    expected = ["start", "boot", "endurance_start"] + ["readback", "endurance_cycle"] * target
    expected += ["readback", "endurance_elapsed", "fsck", "boot", "readback", "fsck",
                 "endurance_complete", "complete"]
    complete = phases == expected
    n = phases.count("endurance_cycle")
    check(complete or (progress and phases == expected[:len(phases)]),
          f"incomplete or invalid report ({n}/{target} cycles)")
    log = uart(directory, boot, complete)
    samples = list(SAMPLE.finditer(log))
    check(len(samples) >= n + 1 and (not complete or len(samples) == n + 2), "missing/extra sysinfo")
    values = [dict(zip(("free", "heap", "heap_total", "irq", "ipc"), map(int, m.groups())))
              for m in samples]
    minimum, peak = values[0]["free"], values[0]["heap"]
    active, totals = set(), dict(launched=0, reclaim=0, expired=0)
    elapsed = retries = work = 0
    for i in range(1, n + 1):
        block = log[samples[i-1].end():samples[i].start()]
        rb, row = rows[2*i+1:2*i+3]
        check(row["iteration"] == row["deliveries"] == i and row["seconds"] > elapsed
              and row["seconds"] >= (i-1) * interval, f"cycle {i}: timing or sequence mismatch")
        check((i-1) * interval - elapsed < 30 or "uptime: " in block,
              f"cycle {i}: no heartbeat during preceding idle")
        elapsed = row["seconds"]
        readback(rb, block, boot, i)
        draft = block.partition("[mobile] draft saved\n")[2].partition("[mobile] saved\n")
        check(draft[1] and re.search(r"app=notes op=Freeze pid=\d+ frozen=1 ", draft[0]),
              f"cycle {i}: no frozen editor between draft and save")
        if i % 6 == 1:
            check("reason=pressure" in block and "[power] suspended sync=ok" in block
                  and "[power] wake=key" in block, f"cycle {i}: missing reclaim or suspend/resume")
        preview(block, i)
        retry, cost = transfer(block, i)
        retries += retry
        work += cost
        sessions(block, active, totals)
        minimum = min(minimum, values[i]["free"])
        peak = max(peak, values[i]["heap"])
        check(all(row["sample"][k] == v for k, v in values[i].items())
              and (minimum, peak) == (row["minimum_free"], row["peak_heap"])
              and all(row[k] == v for k, v in totals.items()), f"cycle {i}: sample or session mismatch")
    tail = log[samples[n].end():]
    heartbeats = [int(t) for t in re.findall(r"uptime: (\d+) ms", log)]
    check(all(a < b for a, b in zip(heartbeats, heartbeats[1:])), "guest uptime stopped or reset")
    if complete:
        rb, end, first, cold, cold_rb, second, done, result = rows[-8:]
        check(end["seconds"] >= max(duration, elapsed) and end["cycles"] == n
              and done["full_day"] is (not rehearsal) and done["duration_reached"] == duration
              and done["cold_readback_revision"] == n and done["crashes"] == done["timeouts"] == 0
              and result["result"] == "pass", "invalid duration or completion record")
        check(duration - elapsed < 30 or "uptime: " in tail, "no heartbeat during final idle")
        check("[jobs]" not in tail, "unexpected job activity during final idle")
        sessions(tail, active, totals)
        check((minimum, peak) == (end["minimum_free"], end["peak_heap"])
              and all(end[name][k] == v for name, sample in (("initial", values[0]), ("final", values[-1]))
                      for k, v in sample.items()), "initial, final or peak sample mismatch")
        minimum, peak = min(minimum, values[-1]["free"]), max(peak, values[-1]["heap"])
        elapsed = end["seconds"]
        readback(rb, tail, boot, n)
        check(all(r["image"] == "endurance.img" and r["result"].startswith("MFS1 clean ")
                  for r in (first, second)), "failed fsck before or after cold readback")
        check(cold["name"] == boot + "-readback", "missing cold boot")
        cold_log = uart(directory, cold["name"], True)
        check("[mobile] loaded" in cold_log and "[mobile] screen=editor" in cold_log,
              "missing cold editor load")
        readback(cold_rb, cold_log, cold["name"], n)
    return dict(status="pass" if complete else "progress", run=boot, cycles=n, target=target,
                reported_seconds=elapsed, minimum_free=minimum, peak_heap=peak, heartbeats=len(heartbeats),
                last_uptime_ms=heartbeats[-1] if heartbeats else None, **totals,
                reader_dispatch_cycles=n, rejected_duplicates=n, deliveries=n, received_bytes=n*24576,
                retries=retries, job_work_ns=work, cold_readback_and_fsck=complete)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--progress", action="store_true", help="allow an unfinished report prefix")
    parser.add_argument("--rehearsal", action="store_true", help="check a short run, not the 24-hour gate")
    args = parser.parse_args()
    try:
        print(json.dumps(audit(args.directory, args.rehearsal, args.progress)))
    except (OSError, ValueError, KeyError, IndexError, TypeError) as error:
        parser.exit(1, f"soak audit failed: {error}\n")
