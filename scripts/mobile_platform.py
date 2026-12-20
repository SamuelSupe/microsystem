"""V11. Only system UI input can install an app or grant a document."""
from pathlib import Path
import shutil
import subprocess
import tempfile

# Exclude time, running version and the authorization label. A restored
# snapshot must render exactly what the app showed before it was closed.
VIEW = (28, 224, 334, 322)


def details(g, slot):
    g.touch(140, 292, "catalog")
    return g.touch(132, 215 + (slot - 1)*124, "details")


def button(g, index, page):
    return g.touch(165, 416 + 68*index, page, timeout=32)


def choose(g, row=0):
    button(g, 0, "picker")
    g.touch(140, 145 + row*72, "consent")


def back(g, page):
    return g.touch(32, 58, page)


def installed(m, g, version):
    event = button(g, 0, "app")
    m.check(b"sdk=20" in event and f"op=294 version={version}".encode() in event,
            f"trial was not committed at v{version}: {event!r}")


def run(m):
    disk = m.output / "apps.img"
    shutil.copyfile(m.SEED, disk)
    with m.boot("managed", disk) as g:
        g.touch(180, 378, "editor")
        g.pinyin("xianchangjilu")
        g.save()
        g.home()
        g.touch(180, 378, "editor")
        g.pinyin("nihao")
        g.save()
        g.home()
        g.capture("home")
        g.touch(140, 292, "catalog")
        g.capture("catalog")
        g.touch(132, 215, "details")
        button(g, 0, "install")
        g.capture("install")
        installed(m, g, 1)
        empty = g.capture("empty", region=VIEW)
        choose(g)
        g.capture("consent")
        button(g, 3, "app")
        m.check(empty == g.capture("denied", region=VIEW), "denial changed private data")
        choose(g, row=1)
        button(g, 0, "app")
        event = button(g, 0, "app")
        m.check(b"sdk=21" in event and b"op=295" in event, "import did not commit")
        first = g.capture("import", region=VIEW)
        m.check(first != empty, "selected document was not shown")
        button(g, 0, "picker")
        back(g, "app")
        back(g, "details")
        button(g, 0, "app")
        m.check(first == g.capture("reopen", region=VIEW), "private data not restored")
        choose(g, row=1)
        button(g, 1, "app")
        for _ in range(2):
            m.check(b"sdk=21" in button(g, 0, "app"), "foreground permission lost")
        m.check(b"op=297 " in button(g, 1, "app"), "revocation not acknowledged")
        button(g, 0, "picker")
        back(g, "app")
        g.home()
        # Two slots under the same user, with distinct privately saved content.
        details(g, 2)
        button(g, 0, "install")
        installed(m, g, 1)
        other_empty = g.capture("review-empty", region=VIEW)
        choose(g)
        button(g, 0, "app")
        button(g, 0, "app")
        second = g.capture("review-import", region=VIEW)
        m.check(second != other_empty and second != first, "review did not keep its own snapshot")
        choose(g)
        button(g, 1, "app")
        g.panel()
        g.touch(120, 236, "lock")
        g.unlock()
        details(g, 2)
        button(g, 0, "app")
        button(g, 0, "picker")
        back(g, "app")
        g.home()
        m.emit("document_grants", denied=True, once=True, foreground_reads=2,
               explicit_revocation=True, lock_revocation=True, separate_apps=True)
    m.fsck(disk)

    update = m.output / "update.img"
    shutil.copyfile(disk, update)
    with tempfile.TemporaryDirectory() as tmp, m.backend(Path(tmp), update) as device, m.boot("update", device) as g:
        details(g, 1)
        button(g, 0, "app")
        m.check(first == g.capture("before", region=VIEW), "review affected capture")
        back(g, "details")
        button(g, 1, "install")
        button(g, 1, "details")
        button(g, 0, "app")
        m.check(first == g.capture("cancelled", region=VIEW), "cancelled update changed the app")
        back(g, "details")
        button(g, 1, "install")
        g.capture("update")
        g.command("sync", b"sync: ok")
        control = Path(tmp)
        (control / "armed").touch()
        installed(m, g, 2)
        (control / "armed").unlink()
        phases = ("records", "data-flushed", "superblock", "published")
        trace = (control / "trace").read_text().splitlines()
        m.check(tuple(trace[-4:]) == phases, "incomplete update transaction")
        for phase in phases:
            shutil.copyfile(control / f"{phase}.img", m.output / f"app-cut-{phase}.img")
        m.emit("update_transaction", trace=trace)
        m.check(first == g.capture("migrated", region=VIEW), "migration lost the old snippet")
        choose(g, row=1)
        button(g, 2, "app")
        button(g, 0, "write-back")
        g.capture("write")
        button(g, 0, "app")
        g.readback(2, "摘录 · 现场记录")
        g.readback(1, "你好", m.NOTE2)
        choose(g)
        button(g, 0, "app")
        button(g, 0, "app")
        changed = g.capture("changed", region=VIEW)
        m.check(changed != first, "v2 private record did not change")
        back(g, "details")
        button(g, 1, "rollback")
        g.capture("rollback")
        installed(m, g, 1)
        m.check(first == g.capture("rolled-back", region=VIEW), "rollback did not restore private v1")
        g.readback(2, "摘录 · 现场记录")
        g.home()
        details(g, 2)
        button(g, 0, "app")
        m.check(second == g.capture("other", region=VIEW), "other app changed during rollback")
        g.rotate("app")
        g.capture("landscape")
        g.rotate("app")
        g.home()
        m.emit("package_lifecycle", trial=True, permission_cancel=True, write_revision=2,
               changed_private_data=True, rollback_restored=True, other_app_unchanged=True)
    m.fsck(update)
    with m.boot("remove", update) as g:
        details(g, 1)
        button(g, 0, "app")
        m.check(first == g.capture("previous", region=VIEW), "rollback did not survive reboot")
        back(g, "details")
        button(g, 2, "uninstall")
        g.capture("confirm")
        button(g, 0, "details")
        g.readback(2, "摘录 · 现场记录")
    with m.boot("reinstall", update) as g:
        result = details(g, 1)
        m.check(b"op=288 version=0" in result, "uninstall not persisted")
        button(g, 0, "install")
        installed(m, g, 1)
        m.check(empty == g.capture("reset", region=VIEW), "reinstall recovered deleted state")
        g.home()
        details(g, 2)
        button(g, 0, "app")
        m.check(second == g.capture("retained", region=VIEW), "uninstall removed the other app")
        g.readback(2, "摘录 · 现场记录")
        m.emit("uninstall", isolated=True, clean_reinstall=True, user_document_retained=True)
        # Exercise the other signed entry point and its distinct data format.
        back(g, "details")
        button(g, 1, "install")
        installed(m, g, 2)
        m.check(second == g.capture("review-v2", region=VIEW), "review lost its v1 record")
        # IDs are descending. Review imported note 2, the first row.
        choose(g, row=0)
        button(g, 2, "app")
        button(g, 0, "write-back")
        button(g, 0, "app")
        g.readback(2, "已复核 · 2 字 · 你好", m.NOTE2)
        back(g, "details")
        button(g, 1, "rollback")
        installed(m, g, 1)
        m.check(second == g.capture("review-v1", region=VIEW), "review rollback lost data")
        back(g, "details")
        button(g, 2, "uninstall")
        button(g, 0, "details")
        g.readback(2, "已复核 · 2 字 · 你好", m.NOTE2)
        g.readback(2, "摘录 · 现场记录")
        m.emit("review_lifecycle", migrated=True, write_revision=2, rollback=True, uninstall=True)
    m.fsck(update)

    for i, phase in enumerate(phases):
        cut = m.output / f"app-cut-{phase}.img"
        m.fsck(cut)
        with m.boot("app-cut-"+phase, cut) as g:
            version = 1 if i < 2 else 2
            info = details(g, 1)
            m.check(f"op=288 version={version} ".encode() in info, f"wrong revision after {phase}")
            event = button(g, 0, "app")
            m.check(f"op=293 version={version} rights={2*version-1} schema={version}".encode() in event,
                    "wrong permissions or schema after restart")
            m.check(first == g.capture("restored", region=VIEW), "upgrade interruption lost private data")
            g.readback(1, "现场记录")
            m.emit("package_recovery", stage=phase, version=version, schema=version,
                   usable=True, private_data_restored=True)
        m.fsck(cut)
    negative_cases(m, disk, first)


def negative_cases(m, original, first):
    for name in ("tampered", "trial-failure"):
        disk = m.output / (name + ".img")
        shutil.copyfile(original, disk)
        source = m.ROOT / "assets/msapp/tests/faults" / (name + ".msapp")
        subprocess.run([m.MFSCTL, "put", disk, source, "/.system/managed/1-2.msapp"], check=True)
        with m.boot(name, disk) as g:
            details(g, 1)
            if name == "trial-failure":
                button(g, 1, "install")
                error = button(g, 0, "details")
                m.check(b"op=294 " not in error and b"failed op=293" in error, "invalid trial accepted")
            else:
                error = button(g, 1, "details")
                m.check(b"failed op=300 status=-3" in error, "tampered package accepted")
            g.capture("rejected")
            event = button(g, 0, "app")
            m.check(b"op=293 version=1" in event and first == g.capture("old", region=VIEW),
                    "rejected update did not retain the old app and data")
            m.emit("package_rejected", reason=name, old_version_usable=True)
        m.fsck(disk)

    disk = m.output / "private-full.img"
    shutil.copyfile(original, disk)
    with (tempfile.TemporaryDirectory() as tmp, m.backend(Path(tmp), disk,
          log_name="private-nbdkit.log") as device, m.boot("private-full", device) as g):
        details(g, 1)
        button(g, 0, "app")
        choose(g)
        button(g, 0, "app")
        g.command("sync", b"sync: ok")
        marker = Path(tmp) / "full"
        marker.touch()
        event = button(g, 0, "details")
        m.check(not marker.exists() and b"failed op=295" in event, "missing private storage failure")
        button(g, 0, "app")
        m.check(first == g.capture("recovered", region=VIEW), "unpublished private state survived")
        m.emit("private_storage_full", recovered=True)
    m.fsck(disk)
