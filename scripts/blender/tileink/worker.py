"""One renderer child per view. The process never reads a .blend file."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import numpy as np


class Worker:
    def __init__(self, backend):
        self.backend = backend
        # Executable paths come from installation or host environment only.
        path = os.getenv("TILEINK_BLENDER_" + backend.upper())
        exe = Path(path) if path else Path(__file__).parent / "bin" / (backend + ".exe")
        if not exe.is_absolute() or not exe.is_file():
            raise RuntimeError(f"Missing Tileink executable for {backend}")
        self.folder = tempfile.TemporaryDirectory(prefix="tileink-")
        self.root = Path(self.folder.name)
        self.log = self.root / "worker.log"
        with self.log.open("wb") as log:
            # Driver helpers can inherit the working directory and outlive
            # the worker. On Windows that would lock the exchange directory.
            self.child = subprocess.Popen(
                [str(exe), "--blender", str(self.root)], cwd=exe.parent,
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log,
                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
            )
        self.pending = None

    def start(self, request, *, reuse_unchanged=False):
        """Allow omitting identical SceneCache object lists, which are immutable after export."""
        if self.pending is not None:
            raise RuntimeError("Request already in flight")
        objects = request["objects"] if reuse_unchanged and request["version"] == 2 else None
        if objects and objects == getattr(self, "previous", None):
            request = dict(request, reuse_objects=True, objects=[])
        self.previous = objects
        data = json.dumps(request, allow_nan=False, separators=(",", ":"))
        self.child.stdin.write(data.encode() + b"\n")
        self.child.stdin.flush()
        self.pending = request["size"]
        self.timing_only = request.get("timing_only", False)

    def receive(self):
        while line := self.child.stdout.readline():
            if line.startswith(b"TILEINK "):
                reply = json.loads(line[8:])
                w, h = self.pending
                self.pending = None
                if "error" in reply:
                    self.previous = None
                    raise RuntimeError(reply["error"])
                if self.timing_only:
                    return None, reply
                frame = np.fromfile(self.root / "linear.rgba", dtype="<f4")
                return frame.reshape(h, w, 4)[::-1].copy(), reply
        raise RuntimeError(self.log.read_text(errors="replace")[-1024:] or "Tileink stopped")

    def close(self, pending=None):
        if self.child.poll() is None:
            try:
                self.child.stdin.close()
                self.child.wait(timeout=2)
            except (BrokenPipeError, subprocess.TimeoutExpired):
                self.child.kill()
                self.child.wait()
        # Don't remove the exchange directory while the reader copies the frame.
        if pending is not None:
            from concurrent.futures import wait
            wait([pending])
        self.child.stdout.close()
        self.folder.cleanup()
