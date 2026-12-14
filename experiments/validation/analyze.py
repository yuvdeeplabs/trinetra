"""Summarises a cs2-overhead.ps1 results folder: per round and per condition (Trinetra off / on).
Standard library only. Usage: python analyze.py <results-folder>"""
import csv, json, statistics as st, sys
from pathlib import Path


def pct(xs, p):
    xs = sorted(xs)
    if not xs:
        return float("nan")
    k = (len(xs) - 1) * p / 100
    lo, hi = int(k), min(int(k) + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)


def frames(path):
    with open(path, newline="", encoding="utf-8-sig") as f:
        rows = list(csv.DictReader(f))
    if not rows:
        return []
    # PresentMon 2.x names it FrameTime; 1.x MsBetweenPresents
    col = "FrameTime" if "FrameTime" in rows[0] else "MsBetweenPresents"
    return [float(r[col]) for r in rows if r.get(col) not in (None, "", "NA")]


def system(path):
    with open(path, newline="", encoding="utf-8-sig") as f:
        rows = list(csv.DictReader(f))
    num = lambda r, k: float(r[k]) if r.get(k) not in (None, "", "[N/A]") else None
    out = {k: [v for r in rows if (v := num(r, k)) is not None] for k in ("cpu_total_pct", "mem_used_mb", "smi_util", "smi_power_w", "smi_mem_mb", "trinetra_private_mb")}
    tc = [(num(r, "unix"), num(r, "trinetra_cpu_s")) for r in rows]
    tc = [x for x in tc if x[0] is not None and x[1] is not None]
    out["trinetra_cpu_pct_of_core"] = 100 * (tc[-1][1] - tc[0][1]) / ((tc[-1][0] - tc[0][0]) / 1000) if len(tc) > 1 and tc[-1][1] > 0 else None
    return out


def round_summary(folder, tag):
    ft = frames(folder / f"{tag}-frames.csv")
    sysd = system(folder / f"{tag}-system.csv")
    mean = lambda xs: st.fmean(xs) if xs else float("nan")
    return {
        "round": tag,
        "frames": len(ft),
        "avg_fps": 1000 / mean(ft) if ft else float("nan"),
        # two common "1 % low" definitions: the 99th-percentile frame time, and the slowest 1 % averaged
        "p1_fps": 1000 / pct(ft, 99) if ft else float("nan"),
        "low1_avg_fps": 1000 / mean(sorted(ft)[-max(1, len(ft) // 100):]) if ft else float("nan"),
        "ft_p50": pct(ft, 50), "ft_p99": pct(ft, 99), "ft_p999": pct(ft, 99.9),
        "cpu_pct": mean(sysd["cpu_total_pct"]), "gpu_util": mean(sysd["smi_util"]), "gpu_w": mean(sysd["smi_power_w"]),
        "ram_mb": mean(sysd["mem_used_mb"]), "vram_mb": mean(sysd["smi_mem_mb"]),
        "trinetra_cpu": sysd["trinetra_cpu_pct_of_core"], "trinetra_mb": mean(sysd["trinetra_private_mb"]) if sysd["trinetra_private_mb"] else None,
    }


def main():
    folder = Path(sys.argv[1])
    meta = json.loads((folder / "meta.json").read_text(encoding="utf-8-sig"))
    tags = sorted(p.name[: -len("-frames.csv")] for p in folder.glob("*-frames.csv"))
    rows = [round_summary(folder, t) for t in tags]
    keys = ["avg_fps", "p1_fps", "low1_avg_fps", "ft_p50", "ft_p99", "ft_p999", "cpu_pct", "gpu_util", "gpu_w", "ram_mb", "vram_mb"]
    print(f"{meta.get('gpu')} | {meta.get('cpu')} | window state when on: {meta.get('on_state')}")
    print("round      frames  " + "  ".join(f"{k:>12}" for k in keys) + "  trin_cpu  trin_MB")
    for r in rows:
        tc = "" if r["trinetra_cpu"] is None else f"{r['trinetra_cpu']:.2f}%"
        tm = "" if r["trinetra_mb"] is None else f"{r['trinetra_mb']:.0f}"
        print(f"{r['round']:<10} {r['frames']:>6}  " + "  ".join(f"{r[k]:>12.2f}" for k in keys) + f"  {tc:>8}  {tm:>7}")
    print("\ncondition  " + "  ".join(f"{k:>18}" for k in keys[:6]))
    for cond in ("off", "on"):
        rs = [r for r in rows if r["round"].endswith(cond)]
        if not rs:
            continue
        cells = []
        for k in keys[:6]:
            xs = [r[k] for r in rs]
            cells.append(f"{st.fmean(xs):8.2f} +/-{(st.stdev(xs) if len(xs) > 1 else 0):6.2f}")
        print(f"{cond:<10} " + "  ".join(f"{c:>18}" for c in cells))
    off = [r for r in rows if r["round"].endswith("off")]
    on = [r for r in rows if r["round"].endswith("on")]
    if len(off) > 1 and len(on) > 1:
        d = st.fmean(r["avg_fps"] for r in on) - st.fmean(r["avg_fps"] for r in off)
        noise = max(st.stdev(r["avg_fps"] for r in off), st.stdev(r["avg_fps"] for r in on))
        verdict = "within run-to-run noise" if abs(d) <= noise else "larger than run-to-run noise"
        print(f"\nAverage FPS with Trinetra minus without: {d:+.2f} ({d / st.fmean(r['avg_fps'] for r in off) * 100:+.2f} %), {verdict} (+/-{noise:.2f}).")


if __name__ == "__main__":
    main()
