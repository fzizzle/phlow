"""qa/threads.py PID SECONDS LABEL: what each thread of a process uses.

One line for each thread that did anything: milliseconds of a processor a
second, and how often a second it woke up. The process's first thread is the
window's. Reads /proc alone, so the process does not notice.
"""

import os
import sys
import time


def spent(pid):
    threads = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        try:
            base = f"/proc/{pid}/task/{tid}/"
            with open(base + "comm") as f:
                name = f.read().strip()
            with open(base + "schedstat") as f:
                on_cpu = int(f.read().split()[0])
            with open(base + "status") as f:
                wakes = next(int(line.split()[1]) for line in f if line.startswith("voluntary_ctxt"))
        except (FileNotFoundError, ProcessLookupError):
            continue  # It ended meanwhile.
        threads[tid] = ("window" if tid == pid else name, on_cpu, wakes)
    return threads


pid, seconds, label = sys.argv[1], float(sys.argv[2]), sys.argv[3]
before, since = spent(pid), time.monotonic()
time.sleep(seconds)
after, took = spent(pid), time.monotonic() - since
rows = {}
for tid, (name, on_cpu, wakes) in after.items():
    _, on_cpu_before, wakes_before = before.get(tid, (name, 0, 0))
    row = rows.setdefault(name, [0.0, 0.0, 0])
    row[0] += (on_cpu - on_cpu_before) / 1e6 / took
    row[1] += (wakes - wakes_before) / took
    row[2] += 1
total = [sum(r[i] for r in rows.values()) for i in (0, 1)]
print(f"threads: {label}: all {total[0]:.1f} ms/s, {total[1]:.0f} wakes/s")
for name, (ms, wakes, count) in sorted(rows.items(), key=lambda r: -r[1][0]):
    if ms >= 0.05 or wakes >= 1:
        print(f"threads: {label}:   {name + (f' x{count}' if count > 1 else ''):<22} {ms:6.2f} ms/s {wakes:6.1f} wakes/s")
