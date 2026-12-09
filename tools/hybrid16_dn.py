"""Tom-trained mu-law clean-up for the 0-4 kHz band of the 16 kHz Tom (H8 follow-up, "H9").

H8 (hybrid16_v5.py --eq h8) carries the real SS/RS take below 4 kHz wherever a run was verified and the AudioSR
build (= tom8's mu-law audio, upsampled) elsewhere. Those verified stretches are paired data: the same take with and
without mu-law grain. A small net learns a per-bin GAIN in [0, 1] on 0-4 kHz (STFT 512 / 128, noisy phase kept), from
the AudioSR low band to the H8 low band, and is then applied where H8 has no real take. It can only turn energy down,
so it cannot invent a band. Above 4 kHz the output stays pure AudioSR, as in H8.

Covered frames = frames whose H8 low band differs from AudioSR (H8 is bit-identical to AudioSR elsewhere), eroded
3 frames. Held out: every 20th recording.

    python -I hybrid16_dn.py train --asr ASR.vdb --h8 H8.vdb          -> C:\\tmp\\hybrid16\\dn.pt, dn_eval.json
    python -I hybrid16_dn.py demo  --asr ASR.vdb --h8 H8.vdb          -> C:\\tmp\\hybrid16_dn\\  (held-out recordings)
    python -I hybrid16_dn.py full  --asr ASR.vdb --h8 H8.vdb          -> C:\\tmp\\hybrid16\\tom16_h9.vdb
"""
import argparse
import json
import shutil
import struct
from pathlib import Path

import numpy as np
import soundfile as sf
import torch
import torch.nn as nn
from scipy import signal as sg
from tqdm import tqdm

OUT = Path(r"C:\tmp\hybrid16")
DEMO = Path(r"C:\tmp\hybrid16_dn")
DEV = "cuda"
NFFT, HOP = 512, 128
NB = 129                      # bins 0..4000 Hz at 16 kHz / 512
HOLD = 20
ERODE = 3
LP4 = sg.firwin(511, 4000, fs=16000)


def vdb(path):
    """-> (data offset, [(start sample, name)], int16 samples) of an XOR-0xCE RIFF vdb."""
    raw = np.fromfile(path, dtype=np.uint8)
    buf = (raw ^ np.uint8(0xCE)).tobytes()
    out, p, end = {}, 12, 8 + struct.unpack_from("<I", buf, 4)[0]
    while p + 8 <= end:
        fcc, size = buf[p:p + 4], struct.unpack_from("<I", buf, p + 4)[0]
        out[fcc] = (p + 8, size)
        p += 8 + size + (size & 1)
    ip = out[b"indx"][0]
    n = struct.unpack_from("<I", buf, ip)[0]
    ip += 4
    ents = []
    for _ in range(n):
        o = struct.unpack_from("<I", buf, ip)[0]
        nl = struct.unpack_from("<H", buf, ip + 4)[0]
        ents.append((o // 2, buf[ip + 6:ip + 6 + nl].decode("latin-1")))
        ip += 6 + nl
    d0, dn = out[b"data"]
    return d0, ents, np.frombuffer(buf, dtype="<i2", count=dn // 2, offset=d0).copy()


def spans(ents, n):
    st = [o for o, _ in ents]
    return [(nm, s, e) for (s, nm), e in zip(ents, st[1:] + [n])]


def zconv(x, h):
    return sg.fftconvolve(x, h, mode="same")


def stft(x):
    # full scale -> 1: int16-scale magnitudes reach ~8e6 and overflow the float16 cache
    w = torch.hann_window(NFFT, device=DEV)
    return torch.stft(torch.as_tensor(x, dtype=torch.float32, device=DEV) / 32768, NFFT, HOP, window=w, center=True,
                      return_complex=True)


def istft(X, n):
    w = torch.hann_window(NFFT, device=DEV)
    return torch.istft(X, NFFT, HOP, window=w, center=True, length=n).cpu().numpy().astype(np.float64) * 32768


def feats(X):
    return torch.log10(X[:NB].abs() ** 2 + 1e-8)


def covered(asr, h8):
    """Frame mask: H8's low band carries the real take (differs from AudioSR), eroded ERODE frames each side."""
    d = np.abs(h8.astype(np.int32) - asr.astype(np.int32)) > 0
    nf = len(asr) // HOP + 1
    pad = np.r_[np.zeros(NFFT // 2, bool), d, np.zeros(NFFT, bool)]
    fr = np.array([pad[i * HOP:i * HOP + NFFT].mean() > 0.5 for i in range(nf)])
    k = np.ones(2 * ERODE + 1)
    return np.convolve(fr.astype(float), k, mode="same") >= len(k) - 1e-6


class Net(nn.Module):
    def __init__(self, ch=256, dil=(1, 2, 4, 8, 1, 2)):
        super().__init__()
        self.inp = nn.Conv1d(NB, ch, 5, padding=2)
        self.blocks = nn.ModuleList(nn.Sequential(nn.GELU(), nn.Conv1d(ch, ch, 3, padding=d, dilation=d), nn.GELU(),
                                                  nn.Conv1d(ch, ch, 1)) for d in dil)
        self.out = nn.Conv1d(ch, NB, 1)

    def forward(self, f):
        h = self.inp(f)
        for b in self.blocks:
            h = h + b(h)
        return torch.sigmoid(self.out(h))


def load(a):
    _, ents, xa = vdb(a.asr)
    _, ents2, xh = vdb(a.h8)
    assert ents == ents2 and len(xa) == len(xh), "the two vdbs must share one layout"
    return spans(ents, len(xa)), xa, xh


def dataset(sp, xa, xh):
    """Per recording: (features [NB, T] on GPU, input magnitude, target magnitude, covered mask) for covered ones."""
    out = {}
    for i, (nm, s, e) in enumerate(tqdm(sp, desc="frames")):
        if e - s < NFFT * 4:
            continue
        a, h = xa[s:e], xh[s:e]
        m = covered(a, h)
        if m.sum() < 20:
            continue
        A, H = stft(a.astype(np.float32)), stft(h.astype(np.float32))
        out[i] = (feats(A).half(), A[:NB].abs().half(), H[:NB].abs().half(), torch.as_tensor(m, device=DEV))
    return out


def norm_stats(data):
    f = torch.cat([d[0].float()[:, d[3]] for d in list(data.values())[:400]], 1)
    return f.mean(1, keepdim=True), f.std(1, keepdim=True) + 1e-3


def lsd(mag, ref, lo=10, hi=109):
    """log-spectral distance (dB) on bins lo..hi (~300-3400 Hz) per frame."""
    a = 10 * torch.log10(mag[lo:hi].float() ** 2 + 1e-8)
    b = 10 * torch.log10(ref[lo:hi].float() ** 2 + 1e-8)
    return torch.sqrt(((a - b) ** 2).mean(0))


def train(a):
    sp, xa, xh = load(a)
    data = dataset(sp, xa, xh)
    tr = [k for k in data if k % HOLD]
    va = [k for k in data if not k % HOLD]
    mu, sd = norm_stats({k: data[k] for k in tr})
    net = Net().to(DEV)
    opt = torch.optim.AdamW(net.parameters(), 3e-4, weight_decay=1e-4)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, a.steps)
    rng = np.random.default_rng(0)
    L, B = 200, 48
    best, log = 1e9, []

    def evaluate():
        net.eval()
        d_in, d_out = [], []
        with torch.no_grad():
            for k in va:
                f, ma, mh, m = data[k]
                g = net(((f.float() - mu) / sd)[None])[0]
                d_in.append(lsd(ma, mh)[m])
                d_out.append(lsd(g * ma.float(), mh)[m])
        net.train()
        return float(torch.cat(d_in).median()), float(torch.cat(d_out).median())

    for step in tqdm(range(1, a.steps + 1), desc="train"):
        fs, mas, mhs, ms = [], [], [], []
        for k in rng.choice(tr, B):
            f, ma, mh, m = data[k]
            T = f.shape[1]
            t0 = int(rng.integers(0, max(1, T - L)))
            sl = slice(t0, t0 + L)
            seg = [f[:, sl], ma[:, sl], mh[:, sl], m[sl]]
            if seg[0].shape[1] < L:
                p = L - seg[0].shape[1]
                seg = [torch.nn.functional.pad(x.float(), (0, p)) for x in seg[:3]] + \
                      [torch.nn.functional.pad(seg[3], (0, p))]
            fs.append(seg[0].float())
            mas.append(seg[1].float())
            mhs.append(seg[2].float())
            ms.append(seg[3])
        f, ma, mh, m = torch.stack(fs), torch.stack(mas), torch.stack(mhs), torch.stack(ms)
        g = net((f - mu) / sd)
        # log-spectral L1 on covered frames (the LSD it is scored on): a compressed-magnitude L1 let the quiet bins,
        # where the mu-law grain lives, count for nothing and the net settled on gain 1
        err = (torch.log(g * ma + 1e-5) - torch.log(mh + 1e-5)).abs().mean(1)
        loss = (err * m).sum() / m.sum().clamp(min=1)
        opt.zero_grad()
        loss.backward()
        opt.step()
        sched.step()
        if step % 250 == 0 or step == a.steps:
            di, do = evaluate()
            log.append({"step": step, "loss": float(loss), "lsd_in": di, "lsd_out": do})
            tqdm.write(f"step {step}: loss {float(loss):.4f}  held-out LSD 0.3-3.4 kHz: AudioSR {di:.2f} dB -> {do:.2f} dB")
            if do < best:
                best = do
                torch.save({"net": net.state_dict(), "mu": mu, "sd": sd}, OUT / "dn.pt")
    (OUT / "dn_eval.json").write_text(json.dumps({"log": log, "train_recs": len(tr), "val_recs": len(va),
                                                  "best_lsd_out": best}, indent=1))
    print(f"best held-out LSD {best:.2f} dB; model -> {OUT / 'dn.pt'}")


def model():
    ck = torch.load(OUT / "dn.pt", map_location=DEV)
    net = Net().to(DEV)
    net.load_state_dict(ck["net"])
    net.eval()
    return net, ck["mu"], ck["sd"]


def denoise(net, mu, sd, x):
    """AudioSR record -> its low band cleaned (gain on 0-4 kHz bins, noisy phase), top band untouched."""
    X = stft(x.astype(np.float32))
    with torch.no_grad():
        g = net(((feats(X) - mu) / sd)[None])[0]
    G = torch.ones_like(X.real)
    G[:NB] = g
    y = istft(X * G, len(x))
    xa = x.astype(np.float64)
    return zconv(y, LP4) + (xa - zconv(xa, LP4))


def h9(net, mu, sd, a, h):
    """H8 where it holds the real take, the cleaned AudioSR low band elsewhere (20 ms crossfade on the H8 mask)."""
    dn = denoise(net, mu, sd, a)
    real = (np.abs(h.astype(np.int32) - a.astype(np.int32)) > 0).astype(float)
    c = np.clip(np.convolve(real, np.ones(320) / 320, mode="same") * 2, 0, 1)
    return h + (1 - c) * (dn - a.astype(np.float64)), dn


def demo(a):
    sp, xa, xh = load(a)
    net, mu, sd = model()
    DEMO.mkdir(parents=True, exist_ok=True)
    held = [i for i in range(len(sp)) if not i % HOLD and sp[i][2] - sp[i][1] > 16000 * 3]
    rng = np.random.default_rng(3)
    pick = sorted(rng.choice(held, size=min(10, len(held)), replace=False))
    gap = np.zeros(8000)
    cat = {"A_audiosr": [], "B_h8": [], "C_h9": [], "D_dn_only": []}
    rows = []
    for i in pick:
        nm, s, e = sp[i]
        x, h = xa[s:e], xh[s:e]
        y9, dn = h9(net, mu, sd, x, h)
        cov = float(np.mean(np.abs(h.astype(np.int32) - x.astype(np.int32)) > 0))
        for k, v in (("A_audiosr", x), ("B_h8", h), ("C_h9", y9), ("D_dn_only", dn)):
            v = np.clip(np.round(v), -32768, 32767).astype(np.int16)
            sf.write(DEMO / f"{nm}_{k}.wav", v, 16000)
            cat[k] += [v, gap.astype(np.int16)]
        rows.append({"rec": nm, "real_take_share": cov})
        print(f"{nm:14s} real take on {cov:4.0%} of samples")
    for k, v in cat.items():
        sf.write(DEMO / f"ALL_{k}.wav", np.concatenate(v), 16000)
    (DEMO / "demo.json").write_text(json.dumps(rows, indent=1))
    print("wrote", DEMO)


def full(a):
    sp, xa, xh = load(a)
    net, mu, sd = model()
    d0, _, _ = vdb(a.h8)
    dst = OUT / "tom16_h9.vdb"
    shutil.copyfile(a.h8, dst)
    with open(dst, "r+b") as f:
        for nm, s, e in tqdm(sp, desc="H9"):
            if e - s < NFFT:
                continue
            y, _ = h9(net, mu, sd, xa[s:e], xh[s:e])
            peak = np.abs(y).max()
            if peak > 32000:
                y *= 32000 / peak
            b = np.clip(np.round(y), -32768, 32767).astype("<i2").view(np.uint8) ^ 0xCE
            f.seek(d0 + 2 * s)
            f.write(b.tobytes())
    print(f"wrote {dst}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("mode", choices=("train", "demo", "full"))
    ap.add_argument("--asr", required=True, help="the AudioSR original tom16 vdb")
    ap.add_argument("--h8", required=True, help="the H8 build (deployed tom16.vdb)")
    ap.add_argument("--steps", type=int, default=4000)
    a = ap.parse_args()
    {"train": train, "demo": demo, "full": full}[a.mode](a)


if __name__ == "__main__":
    main()
