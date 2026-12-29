"""Temporary: repeat the test programs; describe any that takes over 75 s."""
import json, os, subprocess, sys, time

tests = []
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]:
        tests.append((m["target"]["name"], m["executable"], os.path.dirname(m["manifest_path"])))
print(len(tests), "test programs", flush=True)


def show(*cmd):
    print("$", *cmd, flush=True)
    try:
        r = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        print(r.stdout.decode(errors="replace")[:30000], flush=True)
    except subprocess.TimeoutExpired:
        print("(timed out)", flush=True)


end, rounds, hangs, runs = time.time() + 9 * 60, 0, 0, {}
while time.time() < end and hangs < 3:
    rounds += 1
    for name, exe, cwd in tests:
        # A file, not a pipe: leftover processes would keep a pipe open.
        with open("out.txt", "w") as out:
            p = subprocess.Popen([exe], cwd=cwd, stdout=out, stderr=subprocess.STDOUT)
            start = time.time()
            try:
                code = p.wait(timeout=75)
            except subprocess.TimeoutExpired:
                code = "HANG"
        runs.setdefault(name, []).append(round(time.time() - start, 1))
        if code == 0:
            continue
        print(f"##### {name}: {code} in round {rounds}", flush=True)
        print(open("out.txt").read()[-5000:], flush=True)
        if code == "HANG":
            hangs += 1
            show("ps", "-A", "-o", "pid,ppid,stat,etime,comm")
            show("sudo", "sample", str(p.pid), "2")
            show("sudo", "lsof", "-n", "-P", "-d", "0-60", "-c", "sleep", "-c", "sh", "-c", "ps", "-p", str(p.pid))
            p.kill()
            p.wait()
print(rounds, "rounds,", hangs, "hangs")
for name, times in runs.items():
    print(f"{name}: {len(times)} runs, longest {max(times)} s")
