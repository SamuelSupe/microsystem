#!/usr/bin/env python3
"""AArch64 mobile acceptance. External keyboard actions are explicit. Always copy the seed."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time

from gui_pixels import check_integer_scale, crop_crc, decode, normalize_capture, pixel

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / os.getenv("CARGO_TARGET_DIR", "target")
KERNEL = Path(os.getenv("MICROSYSTEM_MOBILE_KERNEL",
                        TARGET / "aarch64-unknown-none-softfloat/release/microsystem-kernel"))
SEED = Path(os.getenv("MICROSYSTEM_DISK_PATH", "build/microsystem.img"))
MFSCTL = Path(os.getenv("MICROSYSTEM_MFSCTL", TARGET / "release/mfsctl"))
SCALE = int(os.getenv("MICROSYSTEM_MOBILE", "2"))
WIDTH, HEIGHT = 360 * SCALE, 800 * SCALE
NOTE = "/home/micro/Documents/note-1.txt"
NOTE2 = "/home/micro/Documents/note-2.txt"
DRAFT = "/home/micro/.mobile-draft"
PREFS = "/home/micro/.mobile-settings"
FIRST = "现场记录 A1"
SECOND = FIRST + "已复核"
# UART output may end mid-word while the guest is still writing the line.
SCREEN = re.compile(rb"\[mobile\] screen=([a-z-]+)\r?\n")
REGISTERED = b"[gui] mica client registered command=65536 event=4096 endpoint-isolated=true"
RECLAIMED = b"[gui] mica client unregistered endpoint=0 resources-reclaimed=true"
PANIC = re.compile(rb"\[panic\]|DMA fault|\[block\] DMA completion timeout|restart-budget-exhausted")
NOW = time.monotonic


def check(ok, explanation):
    if not ok:
        raise RuntimeError(explanation)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def emit(phase, **fields):
    row = json.dumps(dict(phase=phase, **fields), ensure_ascii=False)
    print(row, flush=True)
    with (output / "report.jsonl").open("a") as stream:
        print(row, file=stream)


def qemu_args(disk, tmp):
    args = [
        "qemu-system-aarch64", "-machine", "virt-7.2,virtualization=on,gic-version=3,iommu=smmuv3",
        "-cpu", "cortex-a72", "-accel", "tcg,thread=multi", "-smp", "2", "-m", "256M",
        "-display", "none", "-vnc", f"unix:{tmp}/vnc", "-serial", "stdio", "-monitor", "none",
        "-qmp", f"unix:{tmp}/qmp,server=on,wait=off", "-no-reboot", "-L", "/usr/lib/ipxe/qemu",
        "-semihosting-config", "enable=on,target=native", "-kernel", str(KERNEL),
        "-drive", f"if=none,file={disk},format=raw,cache=writeback,werror=report,id=disk0",
        "-netdev", "user,id=net0,restrict=on", "-object", "rng-random,filename=/dev/urandom,id=rng0",
    ]
    for address, (kind, options) in enumerate([
        ("blk", "drive=disk0,"), ("gpu", ""), ("keyboard", ""), ("tablet", ""),
        ("net", "netdev=net0,mac=52:54:00:12:34:56,"), ("rng", "rng=rng0,"),
    ], 2):
        args += ["-device", f"virtio-{kind}-pci,{options}disable-legacy=on,iommu_platform=on,romfile=,addr={address}"]
    return args


class Guest:
    def __init__(self, name, log, process, client, tmp):
        self.name = name
        self.log = log
        self.process = process
        self.client = client
        self.tmp = tmp
        self.seq = 0
        self.width, self.height = 360, 800

    def wait(self, marker, offset=0, timeout=30):
        deadline = NOW() + timeout
        while NOW() < deadline:
            tail = self.log.read_bytes()[offset:]
            bad = PANIC.search(tail)
            if bad:
                raise RuntimeError(f"{self.name}: {bad[0]!r}")
            found = marker in tail if isinstance(marker, bytes) else marker.search(tail)
            if found:
                return tail
            if self.process.poll() is not None:
                raise RuntimeError(f"{self.name}: exited {self.process.returncode} before {marker}")
            time.sleep(0.003)
        raise RuntimeError(f"{self.name}: missing {marker!r} after offset {offset}")

    def command(self, text, marker=b"micro> ", timeout=30):
        offset = self.log.stat().st_size
        self.process.stdin.write(text.encode() + b"\n")
        self.process.stdin.flush()
        return self.wait(marker, offset, timeout).replace(b"\r", b"")

    def qmp(self, action, **args):
        self.seq += 1
        record = dict(execute=action, arguments=args, id=self.seq)
        with (output / f"{self.name}.qmp.jsonl").open("a") as stream:
            print(json.dumps(record), file=stream)
        self.client.write(json.dumps(record).encode() + b"\n")
        while True:
            reply = json.loads(self.client.readline())
            if reply.get("id") == self.seq:
                check("return" in reply, f"{action}: {reply}")
                return reply["return"]

    def capture(self, name, *, region=None):
        # The QEMU PPM path gives unfiltered RGB without requiring a PNG library.
        path = self.tmp / "capture.ppm"
        self.qmp("screendump", filename=str(path), format="ppm")
        width, height = self.width * SCALE, self.height * SCALE
        image = decode(path, expected_size=(width, height))
        meta = normalize_capture(path, expected_size=(width, height))
        dest = output / f"{self.name}-{name}.png"
        shutil.copyfile(path, dest)
        check_integer_scale(image, SCALE)
        corners = [pixel(image, x, y) for x in (0, width-1) for y in (0, height-1)]
        check(all(any(color) for color in corners), f"{name}: blank display corner {corners}")
        region = region or (12, 92, self.width-12, self.height-70)
        body = crop_crc(image, *(v * SCALE for v in region))
        emit("capture", file=dest.name, corners=corners, region=region, body_crc=body, **meta)
        return body

    def ready(self, recovery, started):
        self.wait(b"[mobile] first frame", timeout=120)
        self.first_frame = NOW() - started
        self.wait(b"online=9/9 switches=", timeout=120)
        self.online = NOW() - started
        self.wait(b"micro> ")
        self.wait(b"[gui] mobile display scale=" + str(SCALE).encode())
        self.wait(b"[mobile] screen=" + (b"recovery" if recovery else b"lock"))
        serial = self.log.read_bytes()
        check(b"ready=9/9" in serial and (recovery or b" degraded " not in serial), "degraded boot")
        check(b"application capacity live=16 overflow=Busy all-reclaimed=true" in serial,
              "application capacity probe did not complete")
        check(not re.search(rb"\[user\] (terminal|files|monitor|sshd) service ELF", serial),
              "unexpected desktop or SSH service")
        pages = (WIDTH * HEIGHT * 4 + 4095) // 4096
        check(f"stride={4 * WIDTH} pages={pages} pool=1792".encode() in serial,
              "unexpected display budget")
        if not recovery:
            check(b"[identity] mobile uid=1000 role=operator" in serial, "wrong mobile identity")

    def position(self, x, y):
        check(0 <= x < self.width and 0 <= y < self.height, f"bad touch: {x},{y}")
        return [dict(type="abs", data=dict(axis=axis, value=round(v * 32767 / maximum)))
                for axis, v, maximum in [("x", x, self.width-1), ("y", y, self.height-1)]]

    def expect_screen(self, offset, screen, action, timeout=8):
        data = self.wait(SCREEN, offset, timeout)
        shown = SCREEN.findall(data)[-1].decode()
        check(shown == screen, f"{action}: expected {screen}, got {shown}")
        return data

    def key(self, code, screen, *, shift=False):
        offset = self.log.stat().st_size
        keys = ["shift", code] if shift else [code]
        events = [dict(type="key", data=dict(down=down, key=dict(type="qcode", data=key)))
                  for down in (True, False) for key in (keys if down else reversed(keys))]
        self.qmp("input-send-event", events=events)
        return self.expect_screen(offset, screen, f"key {code}")

    def rotate(self, screen, *, button=False):
        data = self.touch(180, 15, screen) if button else self.key("f6", screen)
        self.width, self.height = self.height, self.width
        orientation = "landscape" if self.width > self.height else "portrait"
        width, height = self.width * SCALE, self.height * SCALE
        pages = (width * height * 4 + 4095) // 4096
        geometry = f"[gui] rotated resolution={width}x{height} stride={width * 4} pages={pages}"
        check(geometry.encode() in data and f"[mobile] rotation={orientation}".encode() in data,
              f"missing physical rotation to {orientation}")
        return data

    def touch(self, x, y, screen, *, end=None, hold=0, timeout=8):
        offset = self.log.stat().st_size
        down = dict(type="btn", data=dict(button="left", down=True))
        up = dict(type="btn", data=dict(button="left", down=False))
        events = self.position(x, y) + [down]
        if end:
            self.qmp("input-send-event", events=events)
            self.qmp("input-send-event", events=self.position(*end))
            if hold:
                time.sleep(hold)
            events = []
        self.qmp("input-send-event", events=events + [up])
        return self.expect_screen(offset, screen, f"touch {x},{y} -> {end}", timeout)

    def home(self):
        center = self.width // 2
        return self.touch(center, self.height-10, "home", end=(center, self.height-280))

    def panel(self):
        center = self.width // 2
        self.touch(center, 8, "panel", end=(center, 290))

    def lock(self):
        self.panel()
        self.touch(180, 240, "lock")

    def unlock(self):
        self.touch(180, 702, "home", end=(180, 320))

    def pinyin(self, keys):
        rows = (("qwertyuiop", 18, 540), ("asdfghjkl", 36, 596), ("zxcvbnm", 72, 652))
        offset = 420 if self.width > self.height else 0
        for key in keys:
            row, x, y = next(line for line in rows if key in line[0])
            self.touch(offset + x + 36 * row.index(key), y - offset, "editor")
        return self.touch(55 + offset, 480 - offset, "editor")

    def save(self):
        data = self.touch(310, 60, "editor", timeout=30)
        check(b"[mobile] saved" in data, "missing save confirmation")

    def readback(self, revision, expected, note=NOTE):
        body = f"MSNOTE1 {revision}\n{expected}".encode()
        # cat supplies a final newline even when the underlying file has none.
        check(f" {len(body)} {note}\n".encode() in self.command("wc " + note),
              f"stored length differs for {note}")
        text = self.command("cat " + note)
        check(b"\n" + body + b"\nmicro> " in text, f"readback differs for {note}, see {self.log}")
        emit("readback", boot=self.name, note=note, revision=revision, bytes=len(expected.encode()),
             sha256=hashlib.sha256(expected.encode()).hexdigest())

    def sample(self):
        data = self.command("sysinfo")
        match = re.search(rb"free_frames=(\d+) kernel_heap=(\d+)/(\d+) irq=(\d+) ipc=(\d+)", data)
        ticks = re.search(rb"ticks=\[(\d+),(\d+)\]", data)
        check(match and ticks, f"invalid sysinfo: {data!r}")
        stats = dict(zip(("free", "heap", "heap_total", "irq", "ipc"), map(int, match.groups())))
        return dict(stats, ticks=list(map(int, ticks.groups())))

    def cpu_seconds(self):
        fields = Path(f"/proc/{self.process.pid}/stat").read_text().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


@contextmanager
def boot(name, disk, *, recovery=False, gpu_trace=None):
    log = output / f"{name}.log"
    with tempfile.TemporaryDirectory() as temp, log.open("wb") as stream:
        tmp = Path(temp)
        args = qemu_args(disk, tmp)
        if gpu_trace:
            args += ["-trace", f"enable=virtio_gpu_cmd_res_flush,file={gpu_trace}"]
        started = NOW()
        proc = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=stream, stderr=stream)
        try:
            with socket.socket(socket.AF_UNIX) as client:
                client.settimeout(15)
                while not (tmp / "qmp").exists():
                    check(NOW() - started < 15 and proc.poll() is None, "QMP failed to start")
                    time.sleep(0.02)
                client.connect(str(tmp / "qmp"))
                with client.makefile("rwb", buffering=0) as qmp:
                    check("QMP" in json.loads(qmp.readline()), "missing QMP greeting")
                    g = Guest(name, log, proc, qmp, tmp)
                    g.qmp("qmp_capabilities")
                    g.ready(recovery, started)
                    locked = NOW() - started
                    if not recovery:
                        g.unlock()
                    g.interactive = NOW() - started
                    emit("boot", name=name, first_frame_seconds=round(g.first_frame, 4),
                         online_seconds=round(g.online, 4), ready_seconds=round(locked, 4),
                         unlocked_seconds=None if recovery else round(g.interactive, 4))
                    yield g
                    if getattr(g, "power_cut", False):
                        proc.kill()
                        proc.wait(timeout=30)
                        return
                    g.command("shutdown", b"[system] shutdown")
                    check(proc.wait(timeout=30) == 0, f"{name}: abnormal shutdown")
                    check(not PANIC.search(log.read_bytes()), f"{name}: unexpected guest error")
        except Exception:
            print(log.read_bytes()[-2048:].decode(errors="replace"), flush=True)
            raise
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            proc.stdin.close()


def fsck(disk):
    result = subprocess.check_output([MFSCTL, "fsck", disk], text=True, timeout=60).strip()
    emit("fsck", image=disk.name, result=result)


def write_note(g, capture):
    home = g.capture("home") if capture else None
    g.touch(180, 378, "editor")
    if capture:
        # Cancel an unfinished preedit, then verify no raw 'q' lands in the note.
        g.touch(18, 540, "editor")
        g.touch(5, 300, "editor", end=(100, 300))
    g.pinyin("xianchangjilu")
    for x, y in [(165, 710), (25, 710), (24, 652), (36, 596), (80, 710),
                 (54, 540), (336, 652), (18, 540)]:
        g.touch(x, y, "editor")
    if capture:
        g.capture("keyboard")
    g.save()
    g.readback(1, FIRST)
    g.home()
    g.touch(180, 510, "files")
    if capture:
        # A drag starting on the first row must not activate that row.
        g.touch(150, 145, "files", end=(150, 46))
        g.touch(5, 300, "files", end=(40, 220))
    g.touch(150, 145, "preview")
    if capture:
        first_preview = g.capture("preview")
        check(first_preview != home, "preview did not replace home")
    g.home()
    g.touch(70, 510, "editor")
    g.touch(120, 180, "editor")
    g.pinyin("yifuhe")
    g.save()
    g.readback(2, SECOND)
    if capture:
        g.home()
        g.touch(180, 510, "preview")
        check(g.capture("preview-updated") != first_preview, "resumed file preview is stale")
        g.home()
        g.touch(70, 510, "editor")
    saved = g.capture("saved") if capture else None
    g.lock()
    if capture:
        g.touch(310, 60, "lock")
        g.touch(180, 378, "lock")
        check(g.capture("lock") != saved, "document remained visible while locked")
    return saved


def reopen(g, capture=False, revision=2, expected=SECOND):
    g.touch(70, 510, "notes")
    data = g.touch(150, 145, "editor")
    check(b"[mobile] loaded" in data, "editor did not load the saved note")
    g.readback(revision, expected)
    if capture:
        return g.capture("reopened")


def editing_round(index):
    disk = output / f"edit-{index}.img"
    shutil.copyfile(SEED, disk)
    with boot(f"edit-{index}", disk) as guest:
        saved = write_note(guest, index == 1)
        seconds = guest.interactive
    with boot(f"read-{index}", disk) as guest:
        reopened = reopen(guest, index == 1)
        check(reopened == saved, "reopened document pixels differ")
    fsck(disk)
    if index != 1:
        disk.unlink()
    return seconds


def service_recovery(disk, rounds):
    for name in ("windowd", "mfs", "block"):
        # A dirty restart leaves its own draft. Each service must start
        # without an older recovery record that could mask a failed write.
        copy = output / f"restart-{name}.img"
        shutil.copyfile(disk, copy)
        with boot("recovery-" + name, copy) as g:
            reopen(g)
            for index in range(rounds):
                unsaved = index == rounds - 1
                if unsaved:
                    g.touch(120, 180, "editor")
                    g.pinyin("yifuhe")
                    # Prove the editor is dirty, then decline to discard it.
                    # A service restart must recover the last committed version.
                    check(b"[mobile] draft saved" in tasks(g), "restart draft missing")
                    g.touch(306, 145, "confirm")
                    g.touch(180, 480, "tasks")
                    g.touch(150, 145, "editor")
                    g.readback(2, SECOND)
                g.home()
                g.touch(70, 510, "editor")
                offset = g.log.stat().st_size
                response = g.command("service restart " + name)
                check(f"service: {name} accepted".encode() in response, f"restart: {response!r}")
                g.wait(b"[mobile] screen=lock", offset, timeout=120)
                g.unlock()
                reopen(g)
                emit("restart", service=name, round=index+1, unsaved_edit=unsaved,
                     recovered_revision=2)
            g.home()
            viewport(g.touch(180, 710, "editor"), SECOND + "已复核")
            g.readback(2, SECOND)
            emit("restart_draft", service=name, restored=True)
        fsck(copy)


def identity(disk):
    copy = output / "identity.img"
    shutil.copyfile(disk, copy)
    with boot("revoke", copy) as g:
        reopen(g)
        owner = g.command("stat " + NOTE)
        check(b"uid=1000 gid=1000" in owner, f"wrong document ownership: {owner!r}")
        offset = g.log.stat().st_size
        g.command("user disable micro", b"user: disable saved")
        g.wait(b"[mobile] screen=recovery", offset)
        g.capture("no-user")
    with boot("disabled", copy, recovery=True) as g:
        g.wait(b"[identity] mobile recovery=true")
        offset = g.log.stat().st_size
        g.command("user enable micro", b"user: enable saved")
        g.command("user switch micro", b"user: switch saved")
        g.wait(b"[mobile] screen=lock", offset)
        g.unlock()
        reopen(g)
    fsck(copy)
    corrupt = output / "invalid-account.bin"
    corrupt.write_bytes(b"incomplete")
    subprocess.run([MFSCTL, "put", copy, corrupt, "/.system/accounts"], check=True)
    with boot("invalid-account", copy, recovery=True) as g:
        g.wait(b"fail-closed=true")
        check(b"screen=home" not in g.log.read_bytes(), "invalid account reached home")
        g.capture("unavailable")
    emit("identity", revoked=True, reenabled=True, corrupt_account="recovery")


def interactions(disk):
    copy = output / "preferences.img"
    shutil.copyfile(disk, copy)
    prefs = "cat " + PREFS
    with boot("preferences", copy) as g:
        g.touch(70, 510, "notes")
        g.touch(150, 145, "notes", end=(150, 45))
        g.touch(4, 300, "home", end=(140, 300))
        g.touch(290, 510, "settings")
        defaults = g.capture("before")
        for y in [145, 217, 289]:
            g.touch(180, y, "settings")
        changed = g.capture("after")
        check(defaults != changed, "settings did not redraw after toggles")
        check(b"MSPREF1 0 1 1\n" in g.command(prefs), "preference write failed")
    with boot("gestures", copy) as g:
        g.touch(290, 510, "settings")
        check(changed == g.capture("restored"), "settings not restored on reboot")
        g.touch(60, 770, "home")
        g.touch(70, 510, "notes")
        g.touch(180, 770, "home")
        g.touch(300, 770, "tasks")
        g.touch(150, 145, "notes")
        g.touch(180, 770, "home")
        g.touch(290, 510, "settings")
        for y in [145, 289, 217]:
            g.touch(180, y, "settings")
        check(defaults == g.capture("reset"), "original settings were not restored")
        check(b"MSPREF1 1 0 0\n" in g.command(prefs), "preference reset failed")
        g.home()

        # Two launches arriving in one input batch must share one instance.
        down = dict(type="btn", data=dict(button="left", down=True))
        up = dict(type="btn", data=dict(button="left", down=False))
        offset = g.log.stat().st_size
        g.qmp("input-send-event", events=g.position(180, 378) + [down, up, down, up])
        g.wait(b"[mobile] screen=editor", offset, timeout=10)
        g.pinyin("xianchangjilu")
        g.touch(25, 710, "editor")
        g.touch(36, 596, "editor")
        # Span several input batches with a drag across the keyboard. Only the
        # typed 'a' should be deleted, leaving the Chinese text unchanged.
        events = g.position(54, 540) + [down]
        for i in range(24):
            events.extend(g.position(66 + 12*i, 540))
        start = g.log.stat().st_size
        g.qmp("input-send-event", events=events + [up])
        g.wait(b"[mobile] screen=editor", start, timeout=8)
        g.touch(336, 652, "editor")
        g.save()
        g.readback(1, "现场记录", NOTE2)
        g.touch(120, 180, "editor")
        g.pinyin("yifuhe")
        tasks(g)
        g.touch(306, 145, "confirm")
        g.capture("unsaved")
        g.touch(180, 480, "tasks")
        g.touch(150, 145, "editor")
        tasks(g)
        g.touch(306, 145, "confirm")
        g.touch(180, 415, "tasks")
        trace = g.wait(RECLAIMED, offset, timeout=10)
        check(trace.count(REGISTERED) == trace.count(RECLAIMED) == 1, "duplicate task")
        g.readback(1, "现场记录", NOTE2)
    fsck(copy)
    emit("interactions", preferences_restored=True, three_button_navigation=True,
         duplicate_launch_merged=True, drag_moves=24, cancelled_close=True, discarded_edit=True)


def long_document(disk):
    copy = output / "long-document.img"
    shutil.copyfile(disk, copy)
    # The character 跨 spans both the 4 KiB broker boundary and the preview
    # limit. The second page must survive edits even though it is not visible.
    prefix = "A" * 3700 + "B" * 395
    document = prefix + "跨页文档" + "测试尾部" * 32
    source = output / "long-note.txt"
    source.write_text("MSNOTE1 7\n" + document)
    subprocess.run([MFSCTL, "put", copy, source, NOTE], check=True)
    for i in range(2):
        with boot(f"long-{i}", copy) as g:
            g.touch(180, 510, "files")
            g.touch(150, 145, "preview")
            top = g.capture("preview")
            for _ in range(9):
                g.touch(200, 680, "preview", end=(200, 100))
            tail = g.capture("preview-end")
            check(top != tail, "long preview did not scroll")
            if i == 0:
                original_tail = tail
            else:
                check(original_tail == tail, "text beyond the preview limit changed the visible tail")
            g.home()
            reopen(g, revision=7+i, expected=document)
            if i == 0:
                g.touch(120, 180, "editor")
                g.pinyin("yifuhe")
                g.save()
                document += "已复核"
                g.readback(8, document)
    fsck(copy)
    emit("cross_page_document", bytes=len(document.encode()), preview_limit=4096, reboot_revision=8)


def viewport(data, before_caret, *, selected="", large=False):
    caret = len(before_caret.encode())
    anchor = caret + len(selected.encode())
    marker = (f"[mobile] viewport caret={caret} visible=true large={str(large).lower()} "
              f"keyboard=true anchor={anchor}\n")
    check(marker.encode() in data.replace(b"\r", b""), f"expected {marker.strip()}, got {data!r}")


def rotation_and_navigation():
    disk = output / "rotation.img"
    shutil.copyfile(SEED, disk)
    with boot("rotation", disk) as g:
        g.touch(290, 510, "settings")
        normal = g.capture("normal")
        g.touch(180, 361, "settings")
        check(normal != g.capture("large"), "large text setting did not redraw")
        g.touch(180, 217, "settings")
        g.touch(180, 770, "home")
        button = (8, 334, 352, 422)
        unfocused = g.capture("home", region=button)
        for name, backwards in [("新建便签", False), ("便签", False), ("新建便签", True)]:
            event = g.key("tab", "home", shift=backwards)
            check(f"[mobile] focus={name}\n".encode() in event.replace(b"\r", b""),
                  f"unexpected accessible focus order: {event!r}")
        check(unfocused != g.capture("focus", region=button), "Tab did not show keyboard focus")
        g.key("ret", "editor")

        # Force the insertion point beyond the initial viewport, select one
        # multibyte character and replace it after rotating with the IME open.
        lines = "\n" * 18
        for _ in lines:
            g.touch(312, 710, "editor")
        viewport(g.pinyin("xianchangjilu"), lines + "现场记录", large=True)
        prefix = lines + "现场记"
        viewport(g.key("left", "editor", shift=True), prefix, selected="录", large=True)
        g.capture("selection")
        # Rotate during a press on Save. Releasing this old press must not
        # submit anything in the new orientation or advance the note revision.
        down = dict(type="btn", data=dict(button="left", down=True))
        up = dict(type="btn", data=dict(button="left", down=False))
        g.qmp("input-send-event", events=g.position(310, 60) + [down])
        viewport(g.rotate("editor"), prefix, selected="录", large=True)
        g.qmp("input-send-event", events=[up])
        g.capture("landscape")
        body = prefix + "已复核"
        viewport(g.pinyin("yifuhe"), body, large=True)
        # The text stays fixed as the caret moves. Check the document alone
        # so a changing keyboard, clock or status label cannot mask clipping.
        field = (20, 100, 340, 280)
        end = g.capture("replaced", region=field)
        viewport(g.key("left", "editor"), body[:-1], large=True)
        check(end != g.capture("caret-left", region=field), "caret did not move on screen")
        viewport(g.key("right", "editor"), body, large=True)
        check(end == g.capture("caret-end", region=field), "caret did not return to its position")
        g.save()
        g.readback(1, body)
        g.touch(400, 343, "home")
        g.rotate("home", button=True)
        g.capture("portrait")

        g.panel()
        g.capture("notification")
        g.touch(302, 365, "panel")
        g.touch(120, 365, "panel")
        g.touch(180, 160, "settings")
        for y in [433, 505]:
            g.touch(180, y, "settings")
        g.touch(180, 770, "home")
        g.touch(180, 510, "files")
        g.touch(150, 145, "preview")
        g.home()
        g.panel()
        g.touch(120, 365, "panel")
    with boot("accessibility", disk) as g:
        check(b"MSPREF2 1 0 1 1 1 1\n" in g.command("cat " + PREFS),
              "extended settings did not survive reboot")
        reopen(g, revision=1, expected=body)
        viewport(g.touch(120, 180, "editor"), body, large=True)
        field = (20, 114, 340, 392)
        large = g.capture("restored", region=field)
        g.home()
        g.touch(290, 510, "settings")
        g.touch(180, 361, "settings")
        g.home()
        g.touch(70, 510, "editor")
        viewport(g.touch(120, 180, "editor"), body)
        check(large != g.capture("normal", region=field), "document font did not change")
        g.pinyin("yifuhe")
        g.save()
        g.readback(2, body + "已复核")
        g.home()
        g.panel()
        g.touch(120, 365, "panel")
    fsck(disk)
    emit("rotation", scale=SCALE, large=True, selection_replaced=True,
         stale_press_cancelled=True, external_keyboard=True, muted=["notes", "files"])


def draft_and_notifications():
    disk = output / "draft.img"
    shutil.copyfile(SEED, disk)
    original = "现场记录"
    draft = original + "已复核"
    with (
        tempfile.TemporaryDirectory() as tmp,
        backend(Path(tmp), disk, log_name="draft-nbdkit.log") as device,
        boot("draft", device) as g,
    ):
        g.touch(180, 378, "editor")
        g.pinyin("xianchangjilu")
        g.save()
        g.home()
        g.touch(180, 510, "files")
        g.touch(150, 145, "preview")
        g.home()
        g.panel()
        g.capture("files")
        g.touch(120, 365, "preview")
        trace = g.log.read_bytes()
        check(trace.count(REGISTERED) == 2 and b"[mobile] session=notes" in trace
              and b"[mobile] session=files" in trace, "missing independent Mica clients")
        tasks(g)
        offset = g.log.stat().st_size
        g.touch(306, 145, "tasks")
        g.wait(b"[gui] mica client unregistered endpoint=1 resources-reclaimed=true", offset)
        g.touch(150, 145, "editor")
        g.touch(120, 180, "editor")
        g.pinyin("yifuhe")
        full = Path(tmp) / "full"
        full.touch()
        result = g.home()
        check(not full.exists() and b"[mobile] draft failed" in result
              and b"[mobile] draft saved" not in result, "failed draft was acknowledged")
        g.readback(1, original)
        viewport(g.touch(180, 710, "editor"), draft)
        check(b"[mobile] draft saved" in g.home(), "backgrounding did not persist the draft")
        g.readback(1, original)
        record = f"MSDRAFT1 1 1 {len(draft.encode())} 0\n{draft}\n"
        check(record.encode() in g.command("cat " + DRAFT), "unexpected draft record")
        check(b"mode=600 uid=1000 gid=1000" in g.command("stat " + DRAFT),
              "incorrect draft permissions")
        g.touch(290, 510, "settings")
        g.panel()
        g.capture("notifications")
        viewport(g.touch(120, 365, "editor"), draft)
        g.capture("returned")
        g.home()
        g.panel()
        g.touch(306, 305, "panel")
        g.touch(120, 365, "panel")
        g.capture("cleared")
    fsck(disk)

    # Fork the same backgrounded state. Simulate intervening writes with the
    # VM stopped, leaving the exact recovery record produced above untouched.
    conflict = output / "conflict.img"
    shutil.copyfile(disk, conflict)
    published = output / "published-draft.img"
    shutil.copyfile(disk, published)
    with boot("resume", disk) as g:
        viewport(g.touch(180, 710, "editor"), draft)
        g.capture("editor")
        g.readback(1, original)
        g.save()
        g.readback(2, draft)
        check(b"stat: failed" in g.command("stat " + DRAFT), "saved draft was not removed")
    fsck(disk)
    emit("draft", revision=2, notifications=["preview", "editor"], restored=True,
         enospc_retried=True, independent_clients=True)

    # A crash between publishing the document and removing its draft is
    # distinguishable from a conflicting write with the same revision.
    source = output / "published.txt"
    source.write_text("MSNOTE1 2\n" + draft)
    subprocess.run([MFSCTL, "put", published, source, NOTE], check=True)
    with boot("published-draft", published) as g:
        g.touch(180, 710, "editor")
        g.readback(2, draft)
        check(b"stat: failed" in g.command("stat " + DRAFT), "published draft still pending")
    fsck(published)
    emit("draft_published", revision=2, recognized=True)

    newer = "新版正文"
    source = output / "newer.txt"
    source.write_text("MSNOTE1 2\n" + newer)
    subprocess.run([MFSCTL, "put", conflict, source, NOTE], check=True)
    discard = output / "discard.img"
    shutil.copyfile(conflict, discard)
    with boot("conflict", conflict) as g:
        g.touch(180, 710, "conflict")
        g.capture("choice")
        g.touch(180, 484, "home")
        g.readback(2, newer)
        g.touch(180, 710, "conflict")
        g.touch(180, 346, "editor")
        g.readback(2, newer)
        g.save()
        g.readback(1, draft, NOTE2)
        g.readback(2, newer)
    with boot("copy", conflict) as g:
        g.readback(1, draft, NOTE2)
        g.readback(2, newer)
        check(b"stat: failed" in g.command("stat " + DRAFT), "copied draft was not removed")
    fsck(conflict)
    with boot("discard", discard) as g:
        g.touch(180, 710, "conflict")
        g.touch(180, 416, "home")
        reopen(g, revision=2, expected=newer)
        check(b"stat: failed" in g.command("stat " + DRAFT), "discarded draft was not removed")
    fsck(discard)
    emit("draft_conflict", original_revision=2, copy_revision=1, cancelled=True, discarded=True)
    return disk


def notification_limit(initialized):
    disk = output / "notifications.img"
    # First boot provisions the operator's private Documents directory.
    shutil.copyfile(initialized, disk)
    for index in range(1, 7):
        source = output / f"document-{index}.txt"
        source.write_text("MSNOTE1 1\n" + ("现场记录\n" * index) + "已复核")
        note = f"/home/micro/Documents/note-{index}.txt"
        subprocess.run([MFSCTL, "put", disk, source, note], check=True)
    with boot("notifications", disk) as g:
        # Vary line count, then use each real preview as its own reference.
        # Keep the clock, badges and notification controls outside this crop.
        field = (20, 120, 340, 350)
        previews = {}
        g.touch(180, 510, "files")
        for row, index in enumerate(range(6, 0, -1)):
            g.touch(150, 145 + 72 * row, "preview")
            previews[index] = g.capture(f"reference-{index}", region=field)
            g.touch(36, 60, "files")
        check(len(set(previews.values())) == 6, "indistinguishable preview references")
        g.panel()
        g.capture("five")
        # Newest first: [1, 2, 3, 4, 5], with document 6 evicted.
        g.touch(120, 362 + 66 * 5, "panel")
        g.touch(120, 362 + 66 * 4, "preview")
        check(g.capture("oldest", region=field) == previews[5], "wrong eviction order")
        g.touch(36, 60, "files")
        g.touch(150, 217, "preview")
        g.panel()
        g.touch(120, 362, "preview")
        check(g.capture("latest", region=field) == previews[5], "wrong latest preview")
        g.panel()
        g.touch(302, 362, "panel")
        g.touch(120, 362, "preview")
        check(g.capture("next", region=field) == previews[1], "duplicate preview notification")
        g.panel()
        g.touch(306, 305, "panel")
        g.touch(120, 362, "panel")
        g.capture("empty")
    fsck(disk)
    emit("notification_limit", distinct=6, retained=5, oldest=5, deduplicated=True, cleared=True)


@contextmanager
def backend(control, disk, *, log_name="nbdkit.log"):
    endpoint = control / "device"
    env = dict(os.environ, MICROSYSTEM_FLUSH_DIR=str(control), MICROSYSTEM_FLUSH_IMAGE=str(disk),
               PYTHONPATH=str(ROOT / "scripts"))
    with (output / log_name).open("wb") as log:
        proc = subprocess.Popen(["nbdkit", "-f", "--exit-with-parent", "-t", "1", "-U",
                                 str(endpoint), "python", "scripts/mobile_disk.py"],
                                env=env, stdout=log, stderr=log)
        try:
            start = NOW()
            while not endpoint.exists():
                check(proc.poll() is None and NOW()-start < 10, "nbdkit did not start, see nbdkit.log")
                time.sleep(0.02)
            yield f"nbd:unix:{endpoint}"
        finally:
            proc.terminate()
            proc.wait(timeout=10)


def storage_faults(disk):
    # Snapshot the actual write stream, then boot each point independently.
    # These model orderly sector writes interrupted between requests, not torn sectors.
    copy = output / "nbd.img"
    shutil.copyfile(disk, copy)
    revision3 = SECOND + "已复核"
    with tempfile.TemporaryDirectory() as tmp:
        control = Path(tmp)
        with backend(control, copy) as device, boot("nbd", device) as g:
            reopen(g)
            g.touch(120, 180, "editor")
            g.pinyin("yifuhe")
            g.command("sync", b"sync: ok")
            (control / "armed").touch()
            g.save()
            (control / "armed").unlink()
            g.readback(3, revision3)
            g.touch(120, 180, "editor")
            g.pinyin("yifuhe")
            for fault in ("full", "sync-error"):
                # Failed staging leaves dirty data for the periodic writer.
                # Drain it before arming the next device-wide one-shot fault.
                g.command("sync", b"sync: ok")
                marker = control / fault
                marker.touch()
                response = g.touch(310, 60, "editor", timeout=30)
                check(not marker.exists() and b"[mobile] save failed" in response
                      and b"[mobile] saved" not in response, f"unreported error: {fault}")
                g.readback(3, revision3)
                emit("save_rejected", fault=fault, preserved_revision=3)
            g.save()
            g.readback(4, revision3 + "已复核")
            # One save outlives the mobile broker's deadline. The old reply
            # must drain before an idempotent retry on the same base revision.
            g.touch(120, 180, "editor")
            g.pinyin("yifuhe")
            slow = control / "slow"
            slow.touch()
            start = NOW()
            response = g.touch(310, 60, "editor", timeout=40)
            elapsed = NOW() - start
            slow.unlink()
            check(b"[mobile] save failed" in response and b"[mobile] saved" not in response,
                  "timed-out save was acknowledged")
            g.readback(5, revision3 + "已复核已复核")
            g.save()
            g.readback(5, revision3 + "已复核已复核")
            emit("save_timeout", seconds=round(elapsed, 2), retry_revision=5)
        fsck(copy)
        trace = (control / "trace").read_text().splitlines()
        stages = ["records", "data-flushed", "superblock", "published"]
        check(trace[-4:] == stages, f"incomplete write sequence: {trace}")
        emit("disk_injection", checkpoints=trace, enospc=True, flush_error=True)
        for stage in stages:
            saved = control / (stage + ".img")
            fsck(saved)
            with boot("cut-" + stage, saved) as g:
                if stage in stages[:2]:
                    reopen(g)
                    g.touch(120, 180, "editor")
                    g.pinyin("yifuhe")
                    g.save()
                else:
                    reopen(g, revision=3, expected=revision3)
                g.readback(3, revision3)
            fsck(saved)
            emit("disk_recovery", stage=stage, final_revision=3)


def tasks(g):
    return g.touch(180, 790, "tasks", end=(180, 520), hold=0.6)


def task_cycle(g):
    before = g.log.stat().st_size
    start = NOW()
    g.touch(180, 378, "editor")
    opened = NOW() - start
    g.home()
    start = NOW()
    g.touch(70, 510, "editor")
    resumed = NOW() - start
    tasks(g)
    g.touch(306, 145, "tasks")
    trace = g.wait(RECLAIMED, before, timeout=10)
    check(trace.count(REGISTERED) == 1 and trace.count(RECLAIMED) == 1,
          "expected one Mica session across foreground/background and close")
    g.home()
    return (round(opened * 1000, 2), round(resumed * 1000, 2))


def task_stress(g, warmup, rounds):
    for _ in range(warmup):
        task_cycle(g)
    time.sleep(0.3)  # init reaps exited applications on its periodic cleanup deadline
    before = g.sample()
    for i in range(rounds):
        task_cycle(g)
        if (i + 1) % 10 == 0:
            emit("task_sample", iteration=i+1, **g.sample())
    time.sleep(0.3)
    after = g.sample()
    emit("task_cycles", warmup=warmup, rounds=rounds, before=before, after=after)
    check(after["free"] >= before["free"], "task cycles lost free pages")
    # A fresh client must still be able to use the reclaimed endpoint.
    offset = g.log.stat().st_size
    reopen(g)
    tasks(g)
    g.touch(306, 145, "tasks")
    trace = g.wait(RECLAIMED, offset, timeout=10)
    check(trace.count(REGISTERED) == trace.count(RECLAIMED) == 1, "endpoint reuse failed")
    g.home()
    emit("endpoint_reuse", reopened_revision=2, reclaimed=True)


def summary(values):
    return dict(n=len(values), median=round(statistics.median(values), 3),
                p95=sorted(values)[math.ceil(0.95 * len(values))-1],
                maximum=max(values))


def performance(disk, quick):
    rounds, seconds = (2, 3) if quick else (30, 60)
    trace = output / "perf-gpu.log"
    with boot("perf", disk, gpu_trace=trace) as g:
        before = g.sample()
        # Establish that tracing works before treating a quiet interval as zero updates.
        full = f"w {WIDTH}, h {HEIGHT}, x 0, y 0"
        baseline = trace.read_text()
        check(full in baseline, "missing initial scanout in QEMU GPU trace")
        start, cpu = NOW(), g.cpu_seconds()
        time.sleep(seconds)
        elapsed = NOW() - start
        consumed = g.cpu_seconds() - cpu
        changes = trace.read_text()[len(baseline):]
        rects = re.findall(r"w (\d+), h (\d+), x (\d+), y (\d+)", changes)
        check(len(rects) == changes.count("virtio_gpu_cmd_res_flush"), "unrecognized GPU trace")
        after = g.sample()
        emit("idle", duration=round(elapsed, 3), before=before, after=after,
             gpu_flushes=len(rects), full_screen_flushes=changes.count(full),
             dirty_pixels=sum(int(w)*int(h) for w, h, _, _ in rects),
             qemu_cpu_seconds=round(consumed, 3),
             ipc_per_second=round((after["ipc"] - before["ipc"]) / elapsed, 2),
             irq_per_second=round((after["irq"] - before["irq"]) / elapsed, 2),
             nonfree_mib=round(256 - before["free"] / 256, 3))
        closed, live = zip(*(task_cycle(g) for _ in range(rounds)))
        emit("task_timing", closed_ms=closed, live_ms=live,
             closed=summary(closed), live=summary(live))
    fsck(disk)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--quick", action="store_true", help="run a short acceptance sample")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--perf", action="store_true", help="measure idle and task transitions separately")
    mode.add_argument("--interaction-only", action="store_true", help="only run mobile interaction V10")
    mode.add_argument("--platform-only", action="store_true", help="only run managed application V11")
    mode.add_argument("--resources-only", action="store_true", help="only run V12")
    mode.add_argument("--power-only", action="store_true", help="only run virtual power and leased jobs")
    mode.add_argument("--update-only", action="store_true", help="only run A/B fault checks")
    mode.add_argument("--soak", action="store_true", help="24 hours of continuous mixed device use")
    args = parser.parse_args()
    full = not any((args.perf, args.interaction_only, args.platform_only, args.resources_only,
                    args.power_only, args.update_only, args.soak))
    if args.quick and not (full or args.perf):
        parser.error("the selected gate cannot be combined with --quick")
    check(Path("/opt/orbstack-guest").is_dir() or Path("/.dockerenv").exists(),
          "use the local OrbStack container or Linux guest")
    check(os.getenv("ARCH", "aarch64") == "aarch64" and SCALE in (1, 2), "expected AArch64, 1x or 2x")
    os.chdir(ROOT)
    kernel_id, seed_id = digest(KERNEL), digest(SEED)
    parent = TARGET / "mobile" / kernel_id[:12]
    parent.mkdir(parents=True, exist_ok=True)
    global output
    output = Path(tempfile.mkdtemp(dir=parent, prefix=time.strftime("%Y%m%d-%H%M%S-")))
    emit("start", directory=str(output), scale=SCALE, quick=args.quick, perf=args.perf,
         interaction_only=args.interaction_only, platform_only=args.platform_only,
         resources_only=args.resources_only, power_only=args.power_only, update_only=args.update_only,
         soak=args.soak,
         kernel_sha256=kernel_id, seed_sha256=seed_id,
         qemu=subprocess.check_output(["qemu-system-aarch64", "--version"], text=True).splitlines()[0])
    try:
        if args.perf:
            disk = output / "perf.img"
            shutil.copyfile(SEED, disk)
            performance(disk, args.quick)
        elif full:
            rounds = 1 if args.quick else 10
            boots = [round(editing_round(i+1), 4) for i in range(rounds)]
            emit("edit_reboot", cold_start_seconds=summary(boots), samples=boots)
            disk = output / "edit-1.img"
            service_recovery(disk, 1 if args.quick else 3)
            interactions(disk)
            long_document(disk)
            if not args.quick:
                identity(disk)
                storage_faults(disk)
            with boot("tasks", disk) as guest:
                task_stress(guest, 1 if args.quick else 10, 2 if args.quick else 100)
            fsck(disk)
        if not args.quick and (full or args.interaction_only):
            rotation_and_navigation()
            initialized = draft_and_notifications()
            notification_limit(initialized)
        if not args.quick and (full or args.platform_only):
            import mobile_platform
            mobile_platform.run(sys.modules[__name__])
        if not args.quick and (full or args.resources_only):
            import mobile_power
            mobile_power.resources(sys.modules[__name__])
        if not args.quick and (full or args.power_only):
            import mobile_power
            mobile_power.power_and_jobs(sys.modules[__name__])
        if not args.quick and (full or args.update_only):
            import mobile_update
            mobile_update.run(sys.modules[__name__])
        if args.soak:
            import mobile_soak
            mobile_soak.run(sys.modules[__name__])
        check(digest(SEED) == seed_id, "source disk changed during gate")
        check(digest(KERNEL) == kernel_id, "kernel changed during gate")
    except Exception as err:
        emit("failed", message=str(err))
        raise
    emit("complete", result="pass", quick=args.quick, perf=args.perf)


if __name__ == "__main__":
    main()
