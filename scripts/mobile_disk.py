"""nbdkit single-worker device for the mobile note recovery gate."""

import errno
import os
from pathlib import Path
import shutil
import time

import nbdkit
from flush_backend import API_VERSION, close, control, get_size, open, pread
from flush_backend import flush as disk_flush, pwrite as disk_write

disk = Path(os.environ["MICROSYSTEM_FLUSH_IMAGE"])
stage = None


def snapshot(label):
    # Overwrite the set once per transaction. The final transaction publishes
    # the document. Earlier transactions may only have staged a temporary file.
    shutil.copyfile(disk, control / (label + ".img"))
    with (control / "trace").open("a") as trace:
        print(label, file=trace)


def fail_once(marker, code):
    path = control / marker
    if path.exists():
        path.unlink()
        nbdkit.set_error(code)
        raise OSError(code, marker)


def pwrite(fd, buf, offset, flags):
    global stage
    fail_once("full", errno.ENOSPC)
    disk_write(fd, buf, offset, flags)
    if not (control / "armed").exists():
        return
    # MFS1 alternates its two 4 KiB superblocks at LBA 0 and 8.
    if offset < 8192:
        stage = "superblock"
        snapshot(stage)
    elif stage != "records":
        stage = "records"
        snapshot(stage)


def flush(fd, flags):
    global stage
    fail_once("sync-error", errno.EIO)
    # Two barriers for staging plus two for publishing. Each finishes within
    # the driver's 10 s watchdog, but the save exceeds its 25 s application SLA.
    if (control / "slow").exists():
        time.sleep(6.6)
    disk_flush(fd, flags)
    if stage and (control / "armed").exists():
        snapshot("published" if stage == "superblock" else "data-flushed")
    stage = None
