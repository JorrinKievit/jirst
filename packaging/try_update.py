#!/usr/bin/env python3
"""Has an installed Jirst update itself, on Mac, Windows and Linux.

Usage: RELEASE_KEY=... packaging/try_update.py <the installed program> <its file in dist>

The update is the same program, called version 99.0.0. So it goes in for real, and the new one then says
that it is still the old version. What counts is that the file was replaced and the new one runs.
"""
import http.server, os, pathlib, platform, shutil, subprocess, sys, tempfile, threading, time

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import feed

SYSTEM = platform.system()
FOLDER = pathlib.Path(tempfile.mkdtemp())


def wait(what, until, seconds):
    end = time.time() + seconds
    while time.time() < end:
        if until():
            return print("ok:", what, flush=True)
        time.sleep(0.5)
    sys.exit(f"Not in {seconds} s: {what}")


def running(program):
    if SYSTEM == "Windows":
        out = subprocess.run(["powershell", "-NoProfile", "-Command", f"(Get-Process jirst -ErrorAction SilentlyContinue | Where-Object Path -eq '{program}').Id"], capture_output=True, text=True)
        return [int(it) for it in out.stdout.split()]
    if SYSTEM == "Darwin":
        out = subprocess.run(["ps", "-axo", "pid=,comm="], capture_output=True, text=True).stdout
        found = (line.strip().split(" ", 1) for line in out.splitlines())
        return [int(pid) for pid, path in found if path.strip() == str(program)]
    # An AppImage runs from a folder of its own, so only its data folder tells which one it is.
    found = []
    for it in pathlib.Path("/proc").glob("[0-9]*/environ"):
        try:
            if f"JIRST_DIR={FOLDER}\0".encode() in it.read_bytes():
                found.append(int(it.parent.name))
        except OSError:
            pass
    return found


def stop(program):
    for pid in running(program):
        command = ["taskkill", "/F", "/PID", str(pid)] if SYSTEM == "Windows" else ["kill", str(pid)]
        subprocess.run(command, capture_output=True)
    wait("it stopped", lambda: not running(program), 20)


def main():
    program, name = pathlib.Path(sys.argv[1]).resolve(), sys.argv[2]
    text = feed.feed("99.0.0", "2026-12-28", "### New\n- **Boats.** They float", [name])
    # Jirst and the installer have no use for it.
    del os.environ["RELEASE_KEY"]

    class Releases(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/latest/download/latest.json":
                body = text.encode()
            elif self.path == f"/download/v99.0.0/{name}":
                body = (feed.ROOT / "dist" / name).read_bytes()
            else:
                return self.send_error(404)
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Releases)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    mine = FOLDER / "a file of someone"
    mine.write_text("stays")
    env = {**os.environ, "JIRST_DIR": str(FOLDER), "JIRST_RELEASES": f"http://127.0.0.1:{server.server_port}"}
    updates = FOLDER / "updates"
    # Its time and number change when another file takes its place.
    identity = lambda: program.exists() and (program.stat().st_ino, program.stat().st_ctime_ns)
    try:
        subprocess.Popen([program], env=env)
        wait("it downloaded the update", (updates / "latest.json").exists, 60)
        before = identity()
        stop(program)
        assert identity() == before, "nothing goes in while Jirst is open"
        subprocess.Popen([program], env=env)
        wait("it is being put in place", (updates / "tried").exists, 30)
        wait("another file is in its place", lambda: identity() not in (False, before), 90)
        wait("the new one runs", lambda: running(program), 60)
        time.sleep(5)
        assert running(program), "and keeps running"
        assert mine.read_text() == "stays"
    finally:
        stop(program)
        shutil.rmtree(FOLDER, ignore_errors=True)
    print("The update works")


main()
