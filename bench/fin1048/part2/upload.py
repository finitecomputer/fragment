# FIN-1048 Part 2: the runtime disk's objects, their sums, the loader and FPAC
# into the claude-fin1048 branch's bucket (wrangler on preview's account).
import concurrent.futures, json, os, subprocess, sys, time
P = os.path.dirname(os.path.abspath(__file__))
WR = os.path.join(P, "..", "wr.sh")
BUCKET = "fragment-blobs-claude-fin1048"
PREFIX = "volumes/hermes-4d1efa1bbb12/"

def put(key, path):
    for attempt in range(4):
        r = subprocess.run([WR, "r2", "object", "put", f"{BUCKET}/{key}", "--file", path, "--remote"], capture_output=True, text=True)
        if r.returncode == 0:
            return os.path.getsize(path)
        time.sleep(2 + attempt * 3)
    raise SystemExit(f"put {key}: {r.stderr[-300:]}")

def main():
    root = os.path.join(P, "vol", "o")
    files, sums = [], {}
    for d, _, names in os.walk(root):
        for n in names:
            if n.endswith(".sha256") or n.endswith(".tmp"):
                continue
            f = os.path.join(d, n)
            name = os.path.relpath(f, root)
            sums[name] = open(f + ".sha256").read().strip()
            files.append((PREFIX + name, f))
    t0 = time.time()
    total = 0
    with concurrent.futures.ThreadPoolExecutor(12) as ex:
        for i, n in enumerate(ex.map(lambda kf: put(*kf), files)):
            total += n
            if i % 100 == 99:
                print(f"  {i + 1}/{len(files)} objects, {total / 1e9:.2f} GB, {time.time() - t0:.0f} s", flush=True)
    tmp = os.path.join(P, "up")
    os.makedirs(tmp, exist_ok=True)
    json.dump(sums, open(os.path.join(tmp, "sums.json"), "w"))
    heads = {"nopack": open(os.path.join(P, "head.2")).read().strip(), "pack": open(os.path.join(P, "head.3")).read().strip()}
    json.dump({"prefix": PREFIX, "volume": int(open(os.path.join(P, "vol", "volume")).read()), "heads": heads}, open(os.path.join(tmp, "root.json"), "w"))
    open(os.path.join(tmp, "mode"), "w").write("off")
    put(PREFIX + "sums.json", os.path.join(tmp, "sums.json"))
    put("fin1048/root.json", os.path.join(tmp, "root.json"))
    put("fin1048/boot/loader.sh", os.path.join(P, "loader.sh"))
    put("fin1048/boot/fpac", os.path.join(P, "bin", "fpac"))
    put("fin1048/mode", os.path.join(tmp, "mode"))
    print(f"uploaded {len(files)} objects, {total / 1e9:.2f} GB in {time.time() - t0:.0f} s; heads {heads}")

if __name__ == "__main__" and len(sys.argv) == 1:
    main()
elif len(sys.argv) == 3:
    # one file again: `upload.py <key> <path>` (the loader, while iterating)
    put(sys.argv[1], sys.argv[2])
