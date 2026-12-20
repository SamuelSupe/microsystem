#!/usr/bin/env python3
"""V13 A/B boot selector and power-cut exercise for the local mobile QEMU profile."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

# This is a host bootloader model. The update inputs are local, trusted builds.
# A slot contains the kernel (including bootfs) and its own MFS1 data snapshot.
MIN_VERSION = 3
DATA_LAYOUT = "MFS1/MSNOTE1/MSDRAFT1/MSPREF2"
ATTEMPTS = 2
CUT_EXIT = 86


class RecoveryRequired(RuntimeError):
    pass


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def checkpoint(name, cut):
    if name == cut:
        os._exit(CUT_EXIT)  # Only in the forked updater. Skip cleanup and all later writes.


def write_file(source, destination, cut=None):
    with source.open("rb") as src, destination.open("wb") as dst:
        if cut == "writing":
            dst.write(src.read(source.stat().st_size // 2))
        else:
            shutil.copyfileobj(src, dst)
        dst.flush()
        os.fsync(dst.fileno())
    checkpoint("writing", cut)


def manifest(kernel, version):
    return dict(version=version, sha256=digest(kernel), layout=DATA_LAYOUT)


class Slots:
    def __init__(self, root, fsck):
        self.root = root
        self.fsck = fsck

    def kernel(self, slot):
        return self.root / f"{slot}.kernel"

    def disk(self, slot):
        return self.root / f"{slot}.img"

    def state(self):
        try:
            record = json.loads((self.root / "boot.json").read_bytes())
            data = record["data"].encode()
            if record["checksum"] != hashlib.sha256(data).hexdigest():
                raise RecoveryRequired("damaged boot control")
            return json.loads(data)
        except (AttributeError, KeyError, TypeError, ValueError, OSError) as err:
            raise RecoveryRequired("unreadable boot control") from err

    def store(self, state, cut=None):
        state["generation"] += 1
        pending = self.root / "boot.new"
        data = json.dumps(state, sort_keys=True)
        with pending.open("w") as stream:
            json.dump(dict(data=data, checksum=hashlib.sha256(data.encode()).hexdigest()), stream)
            stream.flush()
            os.fsync(stream.fileno())
        checkpoint("before-switch", cut)
        os.replace(pending, self.root / "boot.json")
        fd = os.open(self.root, os.O_DIRECTORY | os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
        checkpoint("after-switch", cut)

    def valid(self, entry):
        slot = entry["slot"]
        if (slot not in ("A", "B") or entry["version"] < MIN_VERSION
                or entry["layout"] != DATA_LAYOUT):
            return False
        try:
            if digest(self.kernel(slot)) != entry["sha256"]:
                return False
            self.fsck(self.disk(slot))
        except (OSError, subprocess.CalledProcessError):
            return False
        return True

    def provision(self, kernel, disk):
        write_file(kernel, self.kernel("A"))
        write_file(disk, self.disk("A"))
        active = dict(slot="A", **manifest(kernel, MIN_VERSION))
        if not self.valid(active):
            raise RecoveryRequired("baseline slot failed validation")
        self.store(dict(generation=0, active=active, trial=None))

    def stage(self, kernel, release, cut=None):
        state = self.state()
        active = state["active"]
        if state["trial"] or not self.valid(active):
            raise RecoveryRequired("cannot replace a pending trial or an invalid baseline")
        if release["version"] <= active["version"] or release["layout"] != DATA_LAYOUT:
            raise ValueError("update violates version or data layout policy")
        slot = "B" if active["slot"] == "A" else "A"
        write_file(kernel, self.kernel(slot), cut)
        write_file(self.disk(active["slot"]), self.disk(slot))
        candidate = dict(slot=slot, **release)
        snapshot = digest(self.disk(active["slot"]))
        if not self.valid(candidate) or digest(self.disk(slot)) != snapshot:
            raise ValueError("incomplete kernel or data snapshot")
        state["trial"] = dict(candidate=candidate, phase="probe", left=ATTEMPTS, snapshot=snapshot)
        self.store(state, cut)

    def can_try(self, trial, active):
        candidate = trial["candidate"]
        if (not 0 < trial["left"] <= ATTEMPTS or candidate["slot"] == active["slot"]
                or candidate["version"] <= active["version"] or not self.valid(candidate)):
            return False
        disk = self.disk(candidate["slot"])
        # Never reapply a partial migration. A retry of the first phase starts
        # with confirmed data. A reboot must see the exact first-boot result.
        if trial["phase"] == "probe" and trial["left"] < ATTEMPTS:
            if not self.valid(active):
                raise RecoveryRequired("cannot recreate the trial data")
            write_file(self.disk(active["slot"]), disk)
        return trial["phase"] in ("probe", "restart") and digest(disk) == trial["snapshot"]

    def select(self):
        state = self.state()
        active, trial = state["active"], state["trial"]
        if trial:
            if self.can_try(trial, active):
                trial["left"] -= 1
                self.store(state)  # Charge the attempt before transferring control.
                return trial["candidate"], trial["phase"], state["generation"]
            if not self.valid(active):
                raise RecoveryRequired("no compatible fallback")
            state["trial"] = None
            self.store(state)
        elif not self.valid(active):
            raise RecoveryRequired("no compatible confirmed slot")
        return active, "confirmed", state["generation"]

    def healthy(self, generation):
        state = self.state()
        trial = state["trial"]
        if not trial or generation != state["generation"] or trial["left"] == ATTEMPTS:
            raise ValueError("stale or missing boot confirmation")
        if not self.valid(trial["candidate"]):
            raise RecoveryRequired("trial failed post-boot verification")
        if trial["phase"] == "probe":
            trial.update(phase="restart", left=ATTEMPTS,
                         snapshot=digest(self.disk(trial["candidate"]["slot"])))
        else:
            state.update(active=trial["candidate"], trial=None)
        self.store(state)


def interrupted_stage(slots, kernel, release, cut):
    child = os.fork()
    if child == 0:
        try:
            slots.stage(kernel, release, cut)
        except Exception as err:
            print(f"updater: {err}", file=sys.stderr, flush=True)
        finally:
            os._exit(1)
    _, status = os.waitpid(child, 0)
    if os.waitstatus_to_exitcode(status) != CUT_EXIT:
        raise RuntimeError(f"updater did not reach {cut}")


def previous(m):
    directory = os.getenv("MICROSYSTEM_PREVIOUS_DEVICE")
    if not directory:
        return m.KERNEL, m.SEED
    device = Path(directory)
    sums = {}
    for line in (device / "SHA256SUMS").read_text().splitlines():
        checksum, name = line.split()
        sums[name] = checksum
    paths = device / "microsystem-kernel", device / "microsystem.img"
    for path in paths:
        m.check(digest(path) == sums[path.name], f"baseline mismatch: {path.name}")
    return paths


def exercise(m, slots, name, expected, phase, *, interrupt=False, confirmed_new=False):
    release, mode, generation = slots.select()
    slot = release["slot"]
    m.check((slot, mode) == (expected, phase), f"{name}: unexpected selection {slot} {mode}")
    m.emit("update_selection", case=name, **slots.state(), selected=slot, mode=mode)
    kernel = m.KERNEL
    m.KERNEL = slots.kernel(slot)
    try:
        with m.boot("update-" + name, slots.disk(slot)) as guest:
            # m.boot already checked service readiness, lock and touch unlock.
            if name in ("committed", "rollback"):
                guest.capture("unlocked")
            guest.readback(1, "现场记录")
            if mode == "probe":
                guest.touch(180, 378, "editor")
                guest.pinyin("nihao")
                guest.save()
                guest.readback(1, "你好", m.NOTE2)
            elif confirmed_new or mode == "restart":
                guest.readback(1, "你好", m.NOTE2)
            else:
                m.check(b"wc: failed" in guest.command("wc " + m.NOTE2),
                        "trial write escaped its slot")
            guest.power_cut = interrupt
    finally:
        m.KERNEL = kernel
    if interrupt:
        m.check(guest.process.returncode == -signal.SIGKILL, "trial was not stopped abruptly")
        m.emit("update_trial_cut", case=name, signal="SIGKILL", generation=generation)
        return
    if mode != "confirmed":
        slots.healthy(generation)
    else:
        m.fsck(slots.disk(slot))
    m.emit("update_healthy", case=name, **slots.state())


def run(m):
    """Run inside the existing mobile acceptance driver with an isolated disk pair."""
    old_kernel, old_seed = previous(m)
    kernel, seed = m.KERNEL, m.SEED
    sources = {p: digest(p) for p in (old_kernel, old_seed, kernel, seed)}
    release = manifest(kernel, MIN_VERSION + 1)
    m.emit("update_start", previous_kernel=sources[old_kernel], candidate_kernel=sources[kernel],
           baseline_seed=sources[old_seed], different_kernels=sources[old_kernel] != sources[kernel],
           attempts_per_phase=ATTEMPTS)
    # Keep the slot files on the same filesystem as the run, not /tmp (tmpfs).
    with tempfile.TemporaryDirectory(prefix="mobile-ab-", dir=m.output) as tmp:
        root = Path(tmp)
        baseline = root / "baseline.img"
        shutil.copyfile(old_seed, baseline)
        m.KERNEL = old_kernel
        try:
            with m.boot("update-baseline", baseline) as guest:
                guest.touch(180, 378, "editor")
                guest.pinyin("xianchangjilu")
                guest.save()
                guest.readback(1, "现场记录")
        finally:
            m.KERNEL = kernel
        m.fsck(baseline)
        slots = Slots(root, m.fsck)
        slots.provision(old_kernel, baseline)
        for invalid in (dict(release, version=MIN_VERSION - 1), dict(release, layout="unknown"),
                        dict(release, sha256="0" * 64)):
            original = slots.state()
            try:
                slots.stage(kernel, invalid)
            except ValueError:
                m.check(original == slots.state(), "rejected image changed the selection")
            else:
                raise RuntimeError("invalid update accepted")
        m.emit("update_rejected", downgrade=True, layout=True, digest=True)

        for cut in ("writing", "before-switch"):
            interrupted_stage(slots, kernel, release, cut)
            m.emit("update_interrupted", point=cut, staged_bytes=slots.kernel("B").stat().st_size,
                   pending_control=(root / "boot.new").exists())
            exercise(m, slots, cut, "A", "confirmed")
        slots.stage(kernel, release)
        with slots.kernel("B").open("r+b") as file:
            file.truncate(4096)
        exercise(m, slots, "invalid-slot", "A", "confirmed")

        # Even another healthy MFS1 volume must not substitute for the user snapshot.
        slots.stage(kernel, release)
        write_file(old_seed, slots.disk("B"))
        exercise(m, slots, "wrong-data", "A", "confirmed")

        interrupted_stage(slots, kernel, release, "after-switch")
        m.emit("update_interrupted", point="after-switch", **slots.state())
        before = digest(slots.disk("A"))
        for attempt in range(ATTEMPTS):
            exercise(m, slots, f"trial-{attempt + 1}", "B", "probe", interrupt=True)
            if attempt == 0:
                stale = slots.state()["generation"]
        try:
            slots.healthy(stale)
        except ValueError:
            m.emit("update_late_confirmation", rejected=True, generation=stale)
        else:
            raise RuntimeError("outdated boot confirmed a different trial")
        m.check(digest(slots.disk("A")) == before, "trial touched confirmed disk")
        exercise(m, slots, "rollback", "A", "confirmed")
        m.check(slots.state()["trial"] is None, "exhausted trial still pending")
        m.emit("update_rollback", restored_slot="A", attempts=ATTEMPTS, data_unchanged=True)

        slots.stage(kernel, release)
        exercise(m, slots, "probe", "B", "probe")
        m.check(slots.state()["active"]["slot"] == "A", "committed before restart")
        exercise(m, slots, "restart", "B", "restart")
        exercise(m, slots, "committed", "B", "confirmed", confirmed_new=True)
        m.check(slots.state()["trial"] is None, "trial not confirmed")
        m.emit("update_commit", selected="B", version=release["version"], reboot_readback=True)
        # Never guess a rollback target when there is no trustworthy boot record.
        (root / "boot.json").write_bytes(b"{")
        try:
            slots.select()
        except RecoveryRequired:
            m.emit("update_recovery_required", cause="damaged-control")
        else:
            raise RuntimeError("started a slot without valid control metadata")
    m.check(all(digest(p) == h for p, h in sources.items()), "source artifacts changed")
    m.emit("update_complete", result="pass", sources_unchanged=True)


if __name__ == "__main__":
    if not (Path("/opt/orbstack-guest").is_dir() or Path("/.dockerenv").exists()):
        raise SystemExit("run inside local OrbStack")
    spec = importlib.util.spec_from_file_location("mobile", Path(__file__).with_name("mobile-qemu.py"))
    mobile = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mobile)
    parent = mobile.TARGET / "mobile" / digest(mobile.KERNEL)[:12]
    parent.mkdir(parents=True, exist_ok=True)
    mobile.output = Path(tempfile.mkdtemp(dir=parent, prefix=time.strftime("update-%Y%m%d-%H%M%S-")))
    mobile.emit("start", directory=str(mobile.output), scale=mobile.SCALE)
    try:
        run(mobile)
    except Exception as error:
        mobile.emit("failed", message=str(error))
        raise
    mobile.emit("complete", result="pass")
