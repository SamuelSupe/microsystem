"""V12–V13 on the real framebuffer, input path, scheduler and storage broker."""
from pathlib import Path
import re
import shutil
import tempfile
import time

from gui_pixels import decode, pixel

def power(g):
    g.panel()
    g.touch(300, 60, "power")


def press(g, index, screen="power"):
    return g.touch(92 + (index % 2) * 170, 423 + (index // 2) * 68, screen)


def frozen(m, g, name="notes"):
    result = press(g, 0)
    pattern = rb"\[resource\] app=" + name.encode() + rb" op=Inspect pid=(\d+) frozen=1 dispatches=(\d+) ticks=(\d+) wakeups=(\d+) anon=(\d+) shared=(\d+) gui=(\d+) free=(\d+)"
    match = re.search(pattern, result)
    if not match:
        match = re.search(pattern, press(g, 0))
    m.check(match, f"no frozen snapshot for {name}: {result!r}")
    return dict(zip(("pid","dispatches","ticks","wakeups","anonymous","shared","gui","free"),
                    map(int,match.groups())))


def resources(m, seconds=60):
    disk = m.output / "resource.img"
    shutil.copyfile(m.SEED, disk)
    with m.boot("resource", disk) as g:
        g.touch(150, 378, "editor")
        g.pinyin("xianchangjilu")
        g.save()
        g.touch(120, 180, "editor")
        g.pinyin("nihao")
        g.key("left", "editor")
        before = g.capture("original", region=(18,116,330,304))
        m.check(b"draft saved" in g.home(), "missing checkpoint before freeze")
        power(g)
        sample = frozen(m, g)
        m.check(sample["anonymous"] > 0 and sample["shared"] >= sample["gui"] >= 17,
                f"missing memory accounting: {sample}")
        g.capture("frozen")
        start = m.NOW()
        sys_before = g.sample()
        time.sleep(seconds)
        sys_after = g.sample()
        after = frozen(m, g)
        elapsed = m.NOW() - start
        for key in ("pid","dispatches","ticks","wakeups"):
            m.check(sample[key] == after[key], f"frozen task advanced: {sample} -> {after}")
        m.check(elapsed >= seconds and sys_after["ipc"] > sys_before["ipc"],
                "scheduler sample incomplete or core services stalled")
        m.emit("frozen_task", seconds=round(elapsed,3), before=sample, after=after,
               ipc_delta=sys_after["ipc"]-sys_before["ipc"])
        g.home()
        thaw = g.touch(68,510,"editor")
        m.check(b"op=Thaw" in thaw and m.REGISTERED not in thaw, "resume launched a new instance")
        g.touch(120,180,"editor")
        m.check(before==g.capture("thawed",region=(18,116,330,304)), "thaw changed draft or caret")
        g.home()
        power(g)
        frozen(m,g)
        free = g.sample()["free"]
        result = press(g,1)
        m.check(b"reclaimed app=notes reason=pressure" in result and m.RECLAIMED in result, "no reclaim")
        released = g.sample()["free"] - free
        m.check(released>0, f"process did not return pages: {released}")
        g.capture("reclaimed")
        g.home()
        event = g.touch(68,510,"editor")
        m.check(m.REGISTERED in event and b"draft restored" in event, "lost draft after reclaim")
        m.check(before==g.capture("rebuilt",region=(18,116,330,304)), "rebuild changed insertion point")
        g.key("x","editor")
        g.save()
        g.readback(2,"现场记录你x好")
        g.home()
        g.touch(175,510,"files")
        g.touch(130,145,"preview")
        g.home()
        power(g)
        frozen(m,g,"files")
        m.check(b"reclaimed app=notes reason=pressure" in press(g,1), "LRU victim was not the older task")
        for _ in range(3):
            press(g,5)
        m.check(b"reclaimed app=files reason=expiry" in press(g,1), "session expiry did not reclaim")
        g.home()
        m.check(m.REGISTERED in g.touch(175,510,"preview"), "file preview did not rebuild")
        g.home()
        m.check(m.REGISTERED in g.touch(68,510,"editor"), "editor did not rebuild")
        g.readback(2,"现场记录你x好")
        m.emit("memory_pressure", pages_returned=released, draft_caret_preserved=True,
               lru=["notes","files"], expired="files", final_revision=2)
    m.fsck(disk)
    with tempfile.TemporaryDirectory() as tmp, m.backend(Path(tmp), disk, log_name="unsafe-nbdkit.log") as device, m.boot("unsafe",device) as g:
        g.touch(78,510,"notes")
        g.touch(130,145,"editor")
        g.touch(120,180,"editor")
        g.pinyin("nihao")
        g.command("sync", b"sync: ok")
        (Path(tmp)/"full").touch()
        m.check(b"draft failed" in g.home(), "injection missed checkpoint")
        power(g)
        frozen(m,g)
        m.check(b"reclaim skipped" in press(g,1), "evicted uncommitted edits")
        m.check(b"blocked=checkpoint" in press(g,7), "suspended with failed checkpoint")
        g.home()
        g.touch(68,510,"editor")
        g.save()
        g.readback(3,"现场记录你x好你好")
        m.emit("unsafe_checkpoint",reclaimed=False, suspend_blocked=True, recovered_revision=3)
    m.fsck(disk)


def blank(m, g, trace):
    frame = g.tmp / "off.ppm"
    g.qmp("screendump", filename=str(frame), format="ppm")
    _, _, pixels = decode(frame, expected_size=(m.WIDTH,m.HEIGHT))
    m.check(not any(pixels), "dark screen still exposes contents")
    return trace.stat().st_size


def power_and_jobs(m):
    disk = m.output / "energy.img"
    trace = m.output / "energy-gpu.log"
    shutil.copyfile(m.SEED, disk)
    with m.boot("energy", disk, gpu_trace=trace) as g:
        g.touch(150,378,"editor")
        g.pinyin("nihao")
        g.save()
        g.home()
        power(g)
        frozen(m,g)
        g.rotate("power")
        g.capture("landscape")
        g.rotate("power")
        press(g,3)
        start = g.log.stat().st_size
        m.check(b"started id=1" in press(g,2), "missing transfer")
        m.check(b"accepted=false" in press(g,4), "duplicate was not suppressed")
        g.wait(b"Retry(1)",start,timeout=4)
        g.capture("retry")
        press(g,3)
        g.wait(b"Progress(1)",start,timeout=5)
        g.capture("progress")
        press(g,6,"off")
        size = blank(m,g,trace)
        g.wait(b"Completed(1) received=24576",start,timeout=12)
        m.check(size==trace.stat().st_size,"display refreshed while off")
        g.touch(180,702,"lock")
        g.capture("wake")
        g.unlock()
        g.panel()
        g.capture("delivery")
        g.touch(120,360,"power")
        m.check(b"accepted=false" in press(g,4), "retired push replayed")
        press(g,2)
        m.check(b"stopped id=2" in press(g,2), "cancellation ignored")
        press(g,5)
        result=press(g,7)
        m.check(b"suspend=interrupted" in result, "suspend fault missed")
        g.capture("interrupted")
        press(g,5)
        press(g,5)
        press(g,2)
        m.check(b"sync=ok" in press(g,7,"suspended"),"sleep without storage barrier")
        size=blank(m,g,trace)
        time.sleep(15.2)
        m.check(trace.stat().st_size==size,"sleep refreshed display")
        result=g.touch(180,702,"lock")
        m.check(b"failed=transport" in result and b"degraded=true" in result, "resume fault missed")
        g.wait(b"Expired(3)",start,timeout=4)
        g.unlock()
        power(g)
        g.capture("offline")
        m.check(b"online=true" in press(g,3), "could not recover virtual transport")
        press(g,7,"suspended")
        size=blank(m,g,trace)
        time.sleep(0.4)
        m.check(trace.stat().st_size==size,"suspended device refreshed display")
        m.check(b"degraded=false" in g.key("ret","lock"), "key wake did not preserve lock")
        g.unlock()
        g.touch(65,510,"editor")
        g.readback(1,"你好")
        data = g.log.read_bytes()[start:]
        m.check(data.count(b"Completed(")==1 and data.count(b"Progress(1)")==5
                and b"Progress(2)" not in data and b"Progress(3)" not in data,
                "job delivery was duplicated, cancelled or replayed unexpectedly")
        m.emit("power_recovery", interrupted=True, failed_device="transport", recovered=True,
               screen_off_flushes=0, suspend_flushes=0, wake=["touch","key"], locked=True)
        m.emit("leased_transfer", byte_count=24576, retries=data.count(b"Retry(1)"),
               completed=1, duplicate_rejected=2, stopped=2, expired=3)
    m.fsck(disk)
    with m.boot("energy-reboot",disk) as g:
        g.readback(1,"你好")
    m.fsck(disk)
