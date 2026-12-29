"""Temporary: repeat the CI commands from a fresh build; describe a stuck one."""
import os, shutil, subprocess, threading, time

LIMIT = 300  # the whole step normally takes under 130 s


def show(*cmd):
    print("$", *cmd, flush=True)
    try:
        r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        print(r.stdout.decode(errors="replace")[:25000], flush=True)
    except subprocess.TimeoutExpired:
        print("(timed out)", flush=True)


def descendants(root):
    out = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,comm="], capture_output=True, text=True).stdout
    rows = [line.split(None, 2) for line in out.splitlines()]
    found, level = [], [str(root)]
    while level:
        level = [r for r in rows if r[1] in [x if isinstance(x, str) else x[0] for x in level]]
        found += level
    return found


def run(label, cmd):
    """Output goes through a pipe, as in CI."""
    start = time.time()
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    lines = []

    def read():
        for line in p.stdout:
            lines.append(f"{time.time() - start:6.1f} {line.rstrip()}")

    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    reader.join(LIMIT)
    hung = reader.is_alive()
    seconds = round(time.time() - start)
    print(f"##### {label}: {'HANG' if hung else p.wait()} after {seconds} s", flush=True)
    if hung or p.returncode:
        print("\n".join(lines[-60:]), flush=True)
    if hung:
        print("cargo itself has exited:", p.poll() is not None)
        show("ps", "-A", "-o", "pid,ppid,stat,etime,%cpu,%mem,comm")
        show("vm_stat")
        stuck = descendants(p.pid)
        for pid, _, name in stuck[:6]:
            show("sudo", "sample", pid, "2")
            show("sudo", "lsof", "-n", "-P", "-p", pid)
        for pid, _, _ in stuck:
            subprocess.run(["kill", "-9", pid])
        p.kill()
    return hung


def monitor():
    """Printed as it happens, so it survives if the machine freezes."""
    while True:
        time.sleep(10)
        swap = subprocess.run(["sysctl", "-n", "vm.swapusage"], capture_output=True, text=True).stdout.split()
        level = subprocess.run(["sysctl", "-n", "kern.memorystatus_level"], capture_output=True, text=True).stdout.strip()
        rows = subprocess.run(["ps", "-A", "-o", "rss=,comm="], capture_output=True, text=True).stdout.splitlines()
        top = sorted(((int(r.split(None, 1)[0]) // 1024, os.path.basename(r.split(None, 1)[1])) for r in rows if len(r.split(None, 1)) == 2), reverse=True)[:4]
        load = os.getloadavg()[0]
        print(f"[mem] free {level}% swap {swap[5]} load {load:.0f} top {top}", flush=True)


show("sysctl", "hw.memsize", "hw.ncpu", "vm.swapusage")
threading.Thread(target=monitor, daemon=True).start()
end, rounds, hangs = time.time() + 24 * 60, 0, 0
while time.time() < end and hangs < 2:
    rounds += 1
    # The first round uses the restored cache, as CI does.
    if rounds > 1:
        shutil.rmtree("target", ignore_errors=True)
    hangs += run(f"round {rounds} clippy", "cargo clippy --workspace --all-targets -- -D warnings".split())
    hangs += run(f"round {rounds} test", "cargo test --workspace --no-fail-fast".split())
print(rounds, "rounds,", hangs, "hangs")
