"""
So bản Kotlin (gốc) và bản thử Rust (nhánh rust-core) trên cùng các bài, từ kết quả kéo về từ máy.

Mỗi thư mục bản (--base, --rust) có: <bài>.sach.flac, <bài>.nguoi_noi.txt (bật lưu âm thanh sạch, lưu bản đồ người
nói), logs/guzz.log* và (tuỳ chọn) rss.csv do vòng đo RSS ghi (time,process,rss_kb). In bảng Markdown và ghi JSON.

  D:\\Guzz\\runtime\\python\\python.exe -B -s tools\\device\\compare_rust.py --base <thư mục> --rust <thư mục> --out so.json
"""
import argparse
import csv
import glob
import json
import os
import re
import subprocess
import sys
from datetime import datetime

import numpy as np
from scipy.optimize import linear_sum_assignment

FFMPEG = os.environ.get("GUZZ_FFMPEG", r"D:\Guzz\runtime\ffmpeg\ffmpeg.exe")
SR = 16000


def decode(path):
    """FLAC → float32 16 kHz mono."""
    out = subprocess.run([FFMPEG, "-v", "error", "-i", path, "-f", "s16le", "-ac", "1", "-ar", str(SR), "-"],
                         capture_output=True, check=True).stdout
    return np.frombuffer(out, dtype="<i2").astype(np.float32) / 32768.0


def snr_db(ref, x):
    """SNR của x so với ref (bản Kotlin làm chuẩn), trên phần chung độ dài."""
    n = min(len(ref), len(x))
    if n == 0:
        return None
    r = ref[:n].astype(np.float64)
    err = r - x[:n].astype(np.float64)
    e = float(np.sum(err ** 2))
    return float("inf") if e == 0 else float(10 * np.log10(float(np.sum(r ** 2)) / e))


TURN = re.compile(r"^\[(\d+):(\d\d):(\d\d) - (\d+):(\d\d):(\d\d)\] (.+)$")


def read_map(path):
    turns = []
    with open(path, encoding="utf-8-sig") as f:
        for line in f:
            m = TURN.match(line.strip())
            if m:
                h1, m1, s1, h2, m2, s2 = (int(v) for v in m.groups()[:6])
                turns.append((h1 * 3600 + m1 * 60 + s1, h2 * 3600 + m2 * 60 + s2, m.group(7)))
    return turns


def grid(turns, n):
    """Nhãn theo từng giây (-1 = không ai nói); chồng lấn thì lượt sau thắng."""
    labels = sorted({t[2] for t in turns})
    g = np.full(n, -1, dtype=np.int32)
    for a, b, s in turns:
        g[a:max(a + 1, b)] = labels.index(s)
    return g, labels


def agreement(ta, tb):
    """Tỉ lệ giây cùng người nói sau khi ghép nhãn tối ưu (Hungarian), trên các giây ít nhất một bản có người nói.
    Bản đồ người nói tính theo âm thanh gốc nên hai bản cùng trục thời gian."""
    n = max([t[1] for t in ta + tb] + [1]) + 1
    ga, la = grid(ta, n)
    gb, lb = grid(tb, n)
    both = (ga >= 0) | (gb >= 0)
    if not both.any() or not la or not lb:
        return None, None, {}
    m = np.zeros((len(la), len(lb)))
    for i in range(len(la)):
        for j in range(len(lb)):
            m[i, j] = np.sum((ga == i) & (gb == j))
    r, c = linear_sum_assignment(-m)
    same = sum(m[i, j] for i, j in zip(r, c))
    speech = float(np.mean((ga >= 0) == (gb >= 0)))
    return float(same / both.sum()), speech, {la[i]: lb[j] for i, j in zip(r, c)}


def minutes(turns):
    out = {}
    for a, b, s in turns:
        out[s] = out.get(s, 0) + (b - a) / 60
    return dict(sorted(out.items(), key=lambda kv: -kv[1]))


LINE = re.compile(r"^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d) \| \w+\s*\| (.*)$")


def log_lines(folder):
    """Các dòng (thời điểm, nội dung) của guzz.log*, cũ trước mới sau (guzz.log.N cũ hơn guzz.log)."""
    files = glob.glob(os.path.join(folder, "logs", "guzz.log*"))
    files.sort(key=lambda p: -int(p.rsplit(".", 1)[1]) if p[-1].isdigit() else 0)
    out = []
    for p in files:
        with open(p, encoding="utf-8", errors="replace") as f:
            for line in f:
                m = LINE.match(line.rstrip("\n"))
                if m:
                    out.append((datetime.fromisoformat(m.group(1)), m.group(2)))
    return out


def timings(lines, name):
    """Mốc của lượt chạy CUỐI của bài: giải mã, lọc dải, khử ồn, phần còn lại của làm sạch, tách giọng, tổng (giây)."""
    runs = []
    cur = None
    for t, msg in lines:
        if msg.startswith("Tệp    : ") and (msg[9:].split(" (")[0].rsplit(".", 1)[0] == name):
            cur = {"start": t}
            runs.append(cur)
            continue
        if msg.startswith("Tệp    : "):
            cur = None
            continue
        if cur is None:
            continue
        if msg.startswith("[2/6]") and "bp" not in cur:
            cur["bp"] = t
        elif msg.startswith("[3/6]") and "dn" not in cur:
            cur["dn"] = t
        elif msg.startswith("[4/6]") and "lv" not in cur:
            cur["lv"] = t
        elif m := re.match(r"Xử lý âm thanh và cắt đoạn xong sau (\d+) giây", msg):
            cur["clean_end"], cur["clean_s"] = t, int(m.group(1))
        elif m := re.match(r"Tách giọng xong sau (\d+) giây: (\d+) lượt nói, (\d+) người nói", msg):
            cur["diar_end"], cur["diar_s"] = t, int(m.group(1))
            cur["raw"] = f"{m.group(3)} người, {m.group(2)} lượt"
        elif msg.startswith("HOÀN THÀNH"):
            cur["done"] = t
            cur = None
    if not runs:
        return {}
    r = runs[-1]
    d = lambda a, b: round((r[b] - r[a]).total_seconds()) if a in r and b in r else None
    return {
        "giai_ma": d("start", "bp"), "loc_dai": d("bp", "dn"), "khu_on": d("dn", "lv"), "con_lai": d("lv", "clean_end"),
        "lam_sach": r.get("clean_s"), "tach_giong": r.get("diar_s"), "tong": d("start", "done"),
        "tho": r.get("raw"), "_start": r.get("start"), "_done": r.get("done"),
    }


def peak_rss(folder, start, done):
    """RSS lớn nhất (MB) theo tiến trình trong khoảng [start, done] (vòng đo chỉ ghi giờ, cùng ngày)."""
    p = os.path.join(folder, "rss.csv")
    if not os.path.isfile(p) or start is None or done is None:
        return {}
    a, b = start.strftime("%H:%M:%S"), done.strftime("%H:%M:%S")
    out = {}
    with open(p, encoding="utf-8-sig") as f:
        for row in csv.DictReader(f):
            if a <= row["time"] <= b:
                proc = row["process"].split(".")[-1]
                out[proc] = max(out.get(proc, 0), round(int(row["rss_kb"]) / 1024))
    return out


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", required=True)
    ap.add_argument("--rust", required=True)
    ap.add_argument("--out")
    a = ap.parse_args()
    names = sorted({os.path.basename(p)[:-len(".nguoi_noi.txt")]
                    for d in (a.base, a.rust) for p in glob.glob(os.path.join(d, "*.nguoi_noi.txt"))})
    logs = {k: log_lines(d) for k, d in (("base", a.base), ("rust", a.rust))}
    rows = []
    for n in names:
        r = {"bai": n}
        for k, d in (("base", a.base), ("rust", a.rust)):
            mp = os.path.join(d, n + ".nguoi_noi.txt")
            tm = timings(logs[k], n)
            r[k] = {"turns": read_map(mp) if os.path.isfile(mp) else None,
                    "rss_mb": peak_rss(d, tm.pop("_start", None), tm.pop("_done", None)), "time": tm}
        fa, fb = (os.path.join(d, n + ".sach.flac") for d in (a.base, a.rust))
        if os.path.isfile(fa) and os.path.isfile(fb):
            ya, yb = decode(fa), decode(fb)
            r["sach"] = {"giay_base": round(len(ya) / SR, 1), "giay_rust": round(len(yb) / SR, 1),
                         "snr_db": snr_db(ya, yb)}
        ta, tb = r["base"]["turns"], r["rust"]["turns"]
        if ta is not None and tb is not None:
            r["khop"], r["khop_co_tieng"], r["ghep_nhan"] = agreement(ta, tb)
        for k in ("base", "rust"):
            t = r[k]["turns"] or []
            r[k]["so_nguoi"] = len({x[2] for x in t})
            r[k]["so_luot"] = len(t)
            r[k]["phut"] = {s: round(v, 1) for s, v in minutes(t).items()}
            del r[k]["turns"]
        rows.append(r)

    f = lambda v: "—" if v is None else v
    print("| Bài | Âm thanh sạch (giây K / R), SNR | Người (K / R) | Lượt (K / R) | Khớp người nói | Khớp có tiếng |")
    print("|---|---|---|---|---|---|")
    for r in rows:
        s = r.get("sach", {})
        snr = s.get("snr_db")
        snr_txt = "—" if snr is None else ("trùng" if snr == float("inf") else f"{snr:.1f} dB")
        k, ks = r.get("khop"), r.get("khop_co_tieng")
        print(f"| {r['bai']} | {f(s.get('giay_base'))} / {f(s.get('giay_rust'))}, {snr_txt} | "
              f"{r['base']['so_nguoi']} / {r['rust']['so_nguoi']} | {r['base']['so_luot']} / {r['rust']['so_luot']} | "
              f"{'—' if k is None else f'{k * 100:.1f} %'} | {'—' if ks is None else f'{ks * 100:.1f} %'} |")
    print()
    print("| Bài | Giải mã | Lọc dải | Khử ồn | Còn lại | Làm sạch + cắt | Tách giọng | Tổng | RSS lớn nhất (MB) |")
    print("|---|---|---|---|---|---|---|---|---|")
    for r in rows:
        tb, tr = r["base"]["time"], r["rust"]["time"]
        cells = [f"{f(tb.get(c))} / {f(tr.get(c))}"
                 for c in ("giai_ma", "loc_dai", "khu_on", "con_lai", "lam_sach", "tach_giong", "tong")]
        rss = f"{r['base']['rss_mb']} / {r['rust']['rss_mb']}"
        print(f"| {r['bai']} | " + " | ".join(cells) + f" | {rss} |")
    print("\n(giây; mỗi ô Kotlin / Rust)")
    for r in rows:
        print(f"{r['bai']}: tách giọng thô (trước làm mượt), Kotlin {r['base']['time'].get('tho')} | "
              f"Rust {r['rust']['time'].get('tho')}")
    for r in rows:
        print(f"{r['bai']}: phút theo người, Kotlin {r['base']['phut']} | Rust {r['rust']['phut']}")
    if a.out:
        with open(a.out, "w", encoding="utf-8") as fo:
            json.dump(rows, fo, ensure_ascii=False, indent=1, default=str)


if __name__ == "__main__":
    sys.exit(main())
