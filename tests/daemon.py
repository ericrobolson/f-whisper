"""Linux smoke test. Run in Xvfb with a synthetic ALSA input only."""
import ctypes
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import threading
import time

assert "xvfb-run" in os.environ["XAUTHORITY"], "use xvfb-run -a python3 tests/daemon.py"
x11 = ctypes.CDLL("libX11.so.6")
xtest = ctypes.CDLL("libXtst.so.6")
x11.XOpenDisplay.restype = ctypes.c_void_p
display = ctypes.c_void_p(x11.XOpenDisplay(None))
assert display


def toggle():
    x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    key = x11.XKeysymToKeycode(display, 0xff13)  # XK_Pause
    assert key
    xtest.XTestFakeKeyEvent(display, key, 1, 0)
    xtest.XTestFakeKeyEvent(display, key, 0, 0)
    x11.XFlush(display)


def feed(pipe, mode):
    with pipe.open("wb", buffering=0) as audio:
        try:
            sample = struct.pack("<f", 0.25) * 1024
            for _ in range(100):
                audio.write(sample)
                time.sleep(0.005)
            while True:
                audio.write(bytes(4096) if mode == "sentence" else sample)
                time.sleep(0.005)
        except BrokenPipeError:
            pass


def check(root, mode):
    model = root / "model"
    model.touch()
    pipe = root / "mic"
    os.mkfifo(pipe)
    conf = root / "alsa.conf"
    # No system ALSA includes. PipeWire hooks can replace the fake default.
    conf.write_text(f'''pcm.null {{ type null }}
pcm.!default {{
 type file
 slave.pcm "null"
 file "/dev/null"
 infile "{pipe}"
 format "raw"
}}
''')
    cmd = ["target/debug/f-whisper", "--model-path", str(model),
           "--server-path", "tests/server.py"]
    if mode != "stream":
        cmd.extend(["--mode", mode])
    env = dict(os.environ, ALSA_CONFIG_PATH=str(conf), XDG_SESSION_TYPE="x11")
    for key in ("F_WHISPER_MODE", "F_WHISPER_HOTKEY"):
        env.pop(key, None)
    with subprocess.Popen(cmd, env=env, stderr=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as proc:
        try:
            recordings = 0
            for line in proc.stderr:
                print(line.strip(), flush=True)
                if line.startswith("Ready."):
                    if recordings == 2:
                        proc.terminate()
                    else:
                        threading.Thread(target=feed, args=(pipe, mode), daemon=True).start()
                        toggle()
                elif line.startswith("Recording..."):
                    recordings += 1
                    if mode == "final":
                        time.sleep(0.3)
                        toggle()
                elif line.startswith("Live: ") or line.startswith("Phrase: "):
                    assert line.strip() == ("Live: " if mode == "stream" else "Phrase: ") + "test transcript"
                    toggle()
                elif "microphone:" in line:
                    raise RuntimeError(line)
            result = proc.wait()
            assert result == 0 and proc.stdout.read() == "test transcript\n" * 2
            assert not Path(model.with_suffix(".socket").read_text()).exists(), "server socket leaked"
        finally:
            if proc.poll() is None:
                proc.kill()


for mode in ("stream", "sentence", "final"):
    with tempfile.TemporaryDirectory() as directory:
        check(Path(directory), mode)
