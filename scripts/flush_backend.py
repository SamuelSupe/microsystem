"""Local nbdkit backend for the slow and stalled VirtIO flush regression."""

import os
from pathlib import Path
import time

API_VERSION = 2
control = Path(os.environ["MICROSYSTEM_FLUSH_DIR"])


def open(readonly):
    return os.open(os.environ["MICROSYSTEM_FLUSH_IMAGE"], os.O_RDWR)


def close(fd):
    os.close(fd)


def get_size(fd):
    return os.fstat(fd).st_size


def pread(fd, buf, offset, flags):
    buf[:] = os.pread(fd, len(buf), offset)


def pwrite(fd, buf, offset, flags):
    if os.pwrite(fd, buf, offset) != len(buf):
        raise OSError("short disk write")


def flush(fd, flags):
    # The server runs one request at a time. Leave each marker in place until
    # stable storage is confirmed so the test can detect early acknowledgments.
    for stage in ("data", "publish", "hold"):
        marker = control / stage
        if not marker.exists():
            continue
        if stage == "hold":
            (control / "pending").touch()
            while not (control / "release").exists():
                time.sleep(0.02)
        else:
            time.sleep(6.2)
        os.fdatasync(fd)
        marker.unlink()
        return
    os.fdatasync(fd)
