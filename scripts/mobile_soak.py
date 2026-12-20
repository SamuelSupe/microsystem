"""Wall-clock mixed-use endurance gate. One guest stays up for the entire run."""
from datetime import datetime, timezone
import shutil
import time

from mobile_power import power, press

DAY = 24 * 60 * 60
INTERVAL = 300


def utc():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def cycle(m, g, i, body):
    if i == 1:
        g.touch(150, 378, "editor")
    else:
        g.touch(70, 510, "editor")
    g.key("end", "editor")
    key = chr(ord("a") + (i - 1) % 26)
    g.key(key, "editor")
    body += key
    m.check(b"draft saved" in g.home(), "missing durable draft")
    power(g)
    press(g, 0)
    if i % 6 == 1:
        m.check(b"reclaimed app=" in press(g, 1), "no safe reclaim candidate")
    g.home()
    g.touch(70, 510, "editor")
    g.save()
    g.readback(i, body)
    g.home()
    if i == 1:
        g.touch(180, 510, "files")
        g.touch(120, 145, "preview")
    else:
        g.touch(180, 510, "preview")
    g.home()
    power(g)
    mark = g.log.stat().st_size
    if i % 3 == 1:
        press(g, 3)
    m.check(f"started id={i} ".encode() in press(g, 2), "job missing or ID changed")
    m.check(b"accepted=false" in press(g, 4), "duplicate delivery accepted")
    if i % 3 == 1:
        g.wait(f"Retry({i})".encode(), mark, timeout=5)
        press(g, 3)
    press(g, 6, "off")
    done = f"Completed({i}) received=24576".encode()
    g.wait(done, mark, timeout=18)
    g.touch(180, 702, "lock")
    g.unlock()
    if i % 6 == 1:
        power(g)
        press(g, 7, "suspended")
        g.key("ret", "lock")
        g.unlock()
    m.check(g.log.read_bytes()[mark:].count(done)==1, "duplicate side effect")
    return body


def exercise(m, duration, interval):
    disk = m.output / "endurance.img"
    shutil.copyfile(m.SEED, disk)
    evidence = "soak" if duration == DAY else "rehearsal"
    with m.boot(evidence, disk) as g:
        start = m.NOW()
        m.emit("endurance_start", utc=utc(), planned_seconds=duration, interval=interval)
        initial = g.sample()
        minimum = initial["free"]
        heap_peak = initial["heap"]
        i, body = 0, ""
        while m.NOW()-start < duration:
            i += 1
            body = cycle(m, g, i, body)
            current = g.sample()
            minimum = min(minimum, current["free"])
            heap_peak = max(heap_peak, current["heap"])
            data = g.log.read_bytes()
            m.check(b"[service] stopped" not in data and b"save failed" not in data
                    and b"draft failed" not in data and b"timed out" not in data,
                    "unexpected service restart, timeout or failed write")
            m.emit("endurance_cycle", iteration=i, utc=utc(), seconds=round(m.NOW()-start, 3),
                   sample=current, minimum_free=minimum, peak_heap=heap_peak,
                   launched=data.count(b"[mobile] session="),
                   reclaim=data.count(b"[resource] reclaimed app="),
                   expired=data.count(b"reason=expiry"), deliveries=data.count(b"Completed("))
            deadline = start + min(i * interval, duration)
            while m.NOW() < deadline:
                time.sleep(min(30, max(0, deadline-m.NOW())))
                m.check(g.process.poll() is None, "guest exited during idle period")
                g.command("uptime", timeout=12)
        elapsed = m.NOW()-start
        g.readback(i, body)
        final = g.sample()
        m.check(elapsed >= duration and g.log.read_bytes().count(b"Completed(")==i,
                "incomplete elapsed time or transfer count")
        m.emit("endurance_elapsed", utc=utc(), seconds=round(elapsed,3), cycles=i,
               minimum_free=minimum, peak_heap=heap_peak, initial=initial, final=final,
               qemu_cpu_seconds=round(g.cpu_seconds(),3))
    m.fsck(disk)
    with m.boot(evidence+"-readback",disk) as g:
        m.reopen(g,revision=i,expected=body)
    m.fsck(disk)
    m.emit("endurance_complete", duration_reached=duration, full_day=duration==DAY,
           cold_readback_revision=i, crashes=0, timeouts=0)


def run(m):
    exercise(m, DAY, INTERVAL)
