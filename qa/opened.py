"""Says when windows open: a line `NANOSECONDS PID` for each, until it is ended.

The time is that of the clock `date +%s%N` reads, when niri has the first
picture of the window.
"""

import json
import signal
import subprocess
import sys
import time

events = subprocess.Popen(["niri", "msg", "-j", "event-stream"], stdout=subprocess.PIPE, text=True)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
seen = set()
try:
    for line in events.stdout:
        now = time.time_ns()
        event = json.loads(line)
        for window in event.get("WindowsChanged", {}).get("windows", []):
            seen.add(window["id"])
        window = event.get("WindowOpenedOrChanged", {}).get("window")
        if window and window["id"] not in seen:
            seen.add(window["id"])
            print(now, window["pid"], flush=True)
        elif "WindowsChanged" in event:
            print("ready", flush=True)
finally:
    events.terminate()
    events.wait()
