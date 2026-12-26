#!/usr/bin/env python3
"""Boot both kernels in QEMU without a display and check what they print.

Keys are typed through the QEMU monitor. The kernels copy everything they print
to COM1, so the checks read the serial log. Run it with `make test`.
"""

import pathlib
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
QEMU = "qemu-system-i386"
TIMEOUT = 60  # seconds; generous because CI and emulated containers are slow
PROMPT = "\n> "
KEYS = {" ": "spc", ".": "dot", "\n": "ret"}


class Failure(Exception):
    pass


class Machine:
    """One QEMU instance. The floppy is never written to; the disk is."""

    def __init__(self, image, disk=None, extra=()):
        self.dir = tempfile.TemporaryDirectory(prefix="os-x86-")
        self.log_path = pathlib.Path(self.dir.name) / "serial.log"
        self.log_path.touch()
        cmd = [QEMU, "-m", "128", "-boot", "a", "-display", "none",
               "-serial", f"file:{self.log_path}", "-monitor", "stdio",
               "-drive", f"file={image},format=raw,if=floppy,snapshot=on"]
        if disk:
            cmd += ["-drive", f"file={disk},format=raw,if=ide"]
        self.qemu = subprocess.Popen(cmd + list(extra), stdin=subprocess.PIPE,
                                     stdout=subprocess.DEVNULL, text=True)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        if self.qemu.poll() is None:
            self.qemu.kill()
        self.qemu.wait()
        self.qemu.stdin.close()
        self.dir.cleanup()

    def log(self):
        return self.log_path.read_bytes().decode("latin-1").replace("\r", "")

    def monitor(self, command):
        self.qemu.stdin.write(command + "\n")
        self.qemu.stdin.flush()

    def wait_for(self, text, start=0, timeout=TIMEOUT):
        """Wait until `text` is in the log after `start`; return that part."""
        deadline = time.monotonic() + timeout
        while True:
            new = self.log()[start:]
            if text in new:
                return new
            if time.monotonic() > deadline or self.qemu.poll() is not None:
                raise Failure(f"expected {text!r}, got:\n{new}")
            time.sleep(0.01)

    def key(self, name):
        """Press a key and wait for the kernel to echo it."""
        before = self.log_path.stat().st_size
        self.monitor(f"sendkey {name} 10")
        deadline = time.monotonic() + TIMEOUT
        while self.log_path.stat().st_size == before:
            if time.monotonic() > deadline or self.qemu.poll() is not None:
                raise Failure(f"no reaction to key {name!r}")
            time.sleep(0.002)

    def type(self, text):
        for c in text:
            self.key(KEYS.get(c, c))

    def run(self, command, expect="", then=PROMPT):
        """Run a shell command, check its output and return it."""
        self.type(command)
        start = len(self.log())
        self.key("ret")
        output = self.wait_for(then, start)
        if expect not in output:
            raise Failure(f"{command!r}: expected {expect!r}, got:\n{output}")
        return output


def check(condition, message):
    if not condition:
        raise Failure(message)


def test_mono(tmp):
    disk = tmp / "disk.img"
    shutil.copy(ROOT / "fat.img", disk)
    with Machine(ROOT / "os-image-mono.bin", disk) as vm:
        vm.wait_for("os-x86 kernel shell. type 'help'." + PROMPT)
        vm.run("help", "commands: help mem ps ls cat")
        vm.run("nonsense", "unknown command")
        vm.run("mem", "frames free")
        vm.run("ps", "task 1: ready")
        vm.run("uptime", "s\n")

        listing = vm.run("ls", "HELLO.TXT")
        check("INIT.ELF" in listing, f"INIT.ELF is not listed:\n{listing}")
        vm.run("cat hello.txt", "Hello from FAT12!")
        vm.run("cat missing.txt", "cat: file not found")

        # Overwriting must replace the file, not add a second one.
        vm.run("save notes.txt", "save: ok")
        vm.run("save notes.txt", "save: ok")
        vm.run("cat notes.txt", "saved by the os-x86 shell")
        listing = vm.run("ls")
        check(listing.count("NOTES.TXT") == 1, f"expected one NOTES.TXT:\n{listing}")
        vm.run("rm notes.txt", "rm: ok")
        vm.run("cat notes.txt", "cat: file not found")
        vm.run("save kept.txt", "save: ok")

        vm.run("run init.elf", then="[exit code=")
        check("Hello from an ELF program on disk!" in vm.log(), "no program output")
        # The arrow key brings back the last command.
        start = len(vm.log())
        vm.key("up")
        vm.key("ret")
        vm.wait_for("[exit code=", start)
        vm.run("run hello.txt", then="run: not a valid ELF32 program")

        vm.run("clear")
        vm.run("poweroff", then="powering off.")
        try:
            vm.qemu.wait(TIMEOUT)
        except subprocess.TimeoutExpired:
            raise Failure("poweroff did not stop QEMU")

    # Read the disk with other FAT tools, to prove the writes are valid.
    kept = subprocess.run(["mtype", "-i", disk, "::KEPT.TXT"], capture_output=True, text=True)
    check(kept.stdout == "saved by the os-x86 shell\n", f"KEPT.TXT: {kept}")
    fsck = subprocess.run(["fsck.fat", "-n", disk], capture_output=True, text=True)
    check(fsck.returncode == 0, f"fsck.fat: {fsck.stdout}{fsck.stderr}")


def test_mono_without_disk(tmp):
    with Machine(ROOT / "os-image-mono.bin") as vm:
        vm.wait_for(PROMPT)
        vm.run("ls", "disk error (no disk?)")
        vm.run("halt", then="halted.")


def test_micro(tmp):
    with Machine(ROOT / "os-image-micro.bin") as vm:
        vm.wait_for("client 2: done")
        vm.wait_for("client 3: done")
        log = vm.log()
        for reply in ("2: echo reply = 0xa200", "2: echo reply = 0xa202",
                      "3: echo reply = 0xa300", "3: echo reply = 0xa302"):
            check(reply in log, f"missing {reply!r}:\n{log}")


def run_test(test):
    start = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="os-x86-") as tmp:
        try:
            test(pathlib.Path(tmp))
            error = None
        except Failure as e:
            error = e
    result = f"FAILED\n{error}" if error else "ok"
    print(f"{test.__name__}: {result} ({time.monotonic() - start:.1f}s)", flush=True)
    return error is None


def main():
    tests = (test_mono, test_mono_without_disk, test_micro)
    with ThreadPoolExecutor() as pool:
        passed = list(pool.map(run_test, tests))
    return 0 if all(passed) else 1


if __name__ == "__main__":
    sys.exit(main())
