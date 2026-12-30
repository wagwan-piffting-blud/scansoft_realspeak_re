//! The voice's whole coded audio, decoded by the engine's own unit reader.
//!
//! `synth_155mrf22` reads a unit with `FUN_10005b60(obj, pos, len)` (decoder
//! reset, 6 frames of lookback, the 40-sample codec delay) and then
//! `FUN_10005c30(obj, &n, out)` (up to `n` samples). Both run here, in the
//! interpreter, once per segment of the data: a segment starts where a run of
//! contiguous units starts and ends where the next run starts, so every
//! sample of the output is the sample the engine reads at that position.
//! Positions are the engine's: 0.1 ms ticks converted as `FUN_10003550` does.

use crate::{InvUnit, Options};
use ss_rs_ng_host::{Guest, Probe};
use ss_rs_ng_xrt::{Cpu, Mem};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

const SYNTH: &str = "synth_155mrf22";
const SYNTH_SHA: &str = "d12c7c0097daba3b400fde534bc72c2d40385cfe0c6738cfd2272f6e4233a7bb";
const READ_OPEN: u32 = 0x1000_5b60;
const READ_PCM: u32 = 0x1000_5c30;
const LINKED: u32 = 0x1000_0000;
pub const RATE: u32 = 22_050;
const FRAME: u32 = 320;
/// `FUN_100060f0` keeps a unit's frame count in 16 bits.
const MAX_FRAMES: u32 = 60_000;
const PULL: u32 = 16_384;
/// The 300-tick spacer the data puts after each run of units.
const SPACER_TICKS: u32 = 300;

/// `mul_q31_round(x, c, 31)`, `FUN_100035e0`.
fn q31(x: u32, c: u32) -> i32 {
    let (xl, xh) = ((x & 0xffff) as i64, (x as i32 >> 16) as i64);
    let (cl, ch) = ((c & 0xffff) as i64, (c as i32 >> 16) as i64);
    let a = ((1i64 << 14) + ((cl * xl + 0x8000) >> 16) + cl * xh + xl * ch) as i32;
    (a >> 15).wrapping_add(((xh * ch) as i32) << 1)
}

/// 0.1 ms ticks to samples at 22,050 Hz, as `FUN_10003550`.
pub fn ticks_to_samples(t: u32) -> u32 {
    if t as i32 <= 0 {
        return 0;
    }
    (q31(t, 0x1a3d_70a4) as u32).wrapping_add(t.wrapping_mul(2))
}

/// Segments `(start, len)` in samples covering the data from 0 to the end of
/// the last run: one per run of contiguous units, each to the next run's
/// start, split where a run would pass the reader's frame limit.
pub fn segments(units: &[InvUnit]) -> Vec<(u32, u32)> {
    let mut v: Vec<(u32, u32)> = units.iter().filter(|u| u.len > 0).map(|u| (u.pos, u.pos + u.len)).collect();
    v.sort_unstable();
    let mut starts: Vec<u32> = Vec::new();
    let mut end = 0u32;
    for &(a, b) in &v {
        if starts.is_empty() || a > end {
            starts.push(a);
        }
        end = end.max(b);
    }
    let mut cuts: Vec<u32> = starts.iter().map(|&t| ticks_to_samples(t)).collect();
    if cuts.first().is_some_and(|&s| s > 0) {
        cuts.insert(0, 0);
    }
    cuts.push(ticks_to_samples(end) + ticks_to_samples(SPACER_TICKS));
    cuts.dedup();
    let mut segs = Vec::with_capacity(cuts.len());
    for w in cuts.windows(2) {
        let (mut s, e) = (w[0], w[1]);
        while e - s > MAX_FRAMES * FRAME {
            segs.push((s, MAX_FRAMES * FRAME));
            s += MAX_FRAMES * FRAME;
        }
        segs.push((s, e - s));
    }
    segs
}

#[derive(Default)]
pub struct Decoded {
    pub pcm: Vec<i16>,
    pub segments: usize,
    /// Segments the reader returned fewer samples for than asked (the tail
    /// is silence).
    pub short: Vec<(u32, u32, u32)>,
    pub error: Option<String>,
    pub done: bool,
}

struct Reader {
    base: u32,
    segs: Vec<(u32, u32)>,
    out: Rc<RefCell<Decoded>>,
    progress: bool,
}

impl Reader {
    fn at(&self, va: u32) -> u32 {
        self.base.wrapping_add(va - LINKED)
    }

    fn read_all(&mut self, obj: u32, g: &mut Guest, c: &mut Cpu, m: &mut Mem) -> Result<(), String> {
        let buf = g.heap.alloc(m, 2 * PULL, true);
        let np = g.heap.alloc(m, 4, true);
        let (open, pull) = (self.at(READ_OPEN), self.at(READ_PCM));
        let total: u64 = self.segs.iter().map(|s| s.1 as u64).sum();
        let first = self.segs.first().map_or(0, |s| s.0) as usize;
        let mut out = self.out.borrow_mut();
        out.pcm.reserve(total as usize);
        let t0 = Instant::now();
        for (i, &(s, l)) in self.segs.iter().enumerate() {
            if first + out.pcm.len() != s as usize {
                return Err(format!("segment {i} starts at {s}, after {} samples", first + out.pcm.len()));
            }
            // the last segment's spacer can run past the end of the data: the reader maps whole frames, so it is
            // shortened a frame at a time until the reader takes it (the rest stays silence)
            let mut want = l;
            let mut rc = g.call_nested_args(c, m, open, &[obj, s, want]);
            while rc >= 0x8000_0000 && i + 1 == self.segs.len() && want > FRAME {
                want -= FRAME;
                rc = g.call_nested_args(c, m, open, &[obj, s, want]);
            }
            if rc >= 0x8000_0000 {
                return Err(format!("segment {i} ({s}, {l}): the reader refused it ({rc:#010x})"));
            }
            let mut got = 0u32;
            while got < want {
                m.w32(np, PULL.min(want - got));
                let rc = g.call_nested_args(c, m, pull, &[obj, np, buf]);
                let n = m.r32(np).min(PULL);
                if rc >= 0x8000_0000 {
                    return Err(format!("segment {i} ({s}, {l}): decode failed at +{got} ({rc:#010x})"));
                }
                if n == 0 {
                    break;
                }
                let b = m.read(buf, 2 * n as usize);
                out.pcm.extend(b.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])));
                got += n;
            }
            if got < l {
                out.short.push((s, l, got));
                out.pcm.resize((s + l) as usize - first, 0);
            }
            out.segments = i + 1;
            if self.progress && (i + 1) % 2000 == 0 {
                let secs = t0.elapsed().as_secs_f64();
                let done = out.pcm.len() as f64 / RATE as f64;
                eprintln!(
                    "  {} / {} segments, {:.0} s of audio in {:.0} s ({:.1}x real time)",
                    i + 1,
                    self.segs.len(),
                    done,
                    secs,
                    done / secs.max(1e-9)
                );
            }
        }
        Ok(())
    }
}

impl Probe for Reader {
    fn loaded(&mut self, stem: &str, sha256: &str, base: u32, pref: u32) -> Vec<u32> {
        if stem != SYNTH {
            return Vec::new();
        }
        if sha256 != SYNTH_SHA || pref != LINKED {
            self.out.borrow_mut().error = Some(format!("{SYNTH}.dll is not the build this reader knows (sha256 {sha256})"));
            return Vec::new();
        }
        self.base = base;
        vec![self.at(READ_OPEN)]
    }

    fn exit(&mut self, va: u32, args: &[u32; 8], _eax: u32, g: &mut Guest, c: &mut Cpu, m: &mut Mem) {
        if va != self.at(READ_OPEN) || self.out.borrow().done {
            return;
        }
        let r = self.read_all(args[0], g, c, m);
        // Put the engine's own unit back, so its synthesis goes on as before.
        g.call_nested_args(c, m, va, &[args[0], args[1], args[2]]);
        let mut out = self.out.borrow_mut();
        out.done = true;
        if let Err(e) = r {
            out.error = Some(e);
        }
    }
}

/// Decode `segs` (samples) of the voice's data with the engine's reader.
/// `o.text` is synthesized to get the reader open; its audio is dropped.
pub fn decode(o: &Options, segs: Vec<(u32, u32)>, progress: bool) -> Result<Decoded, String> {
    let name = o.voice.clone().unwrap_or_else(|| "Tom".into());
    let (pack, voice, be) = match &o.speech {
        Some(dir) => {
            let (pack, be, _) = ss_rs_ng::backend(Some(dir), o.engine.as_deref())?;
            (pack, ss_rs_ng::voice_in(dir, pack, &name)?, be)
        }
        None => {
            let f = ss_rs_ng::find_voice(&name, o.engine.as_deref(), &o.voices)?;
            (f.pack, f.voice, f.backend)
        }
    };
    let out = Rc::new(RefCell::new(Decoded::default()));
    let probe = Reader { base: 0, segs, out: out.clone(), progress };
    let mut eng = ss_rs_ng::open_with(pack, be, voice, &[SYNTH.to_string()], Some(Box::new(probe)))?;
    let text = ss_rs_ng::encode(o.text.as_bytes(), voice.codepage);
    let pre = ss_rs_ng::prefix(ss_rs_ng::engine_volume(ss_rs_ng::DEFAULT_VOLUME), None);
    eng.say(&[pre.as_slice(), text.trim_ascii()].concat())?;
    drop(eng);
    let d = std::mem::take(&mut *out.borrow_mut());
    if let Some(e) = d.error {
        return Err(e);
    }
    if !d.done {
        return Err(format!("{SYNTH} never read a unit, so nothing was decoded"));
    }
    Ok(d)
}

/// `decode` on a thread with the engine's stack.
pub fn decode_on_stack(o: Options, segs: Vec<(u32, u32)>, progress: bool) -> Result<Decoded, String> {
    ss_rs_ng::on_engine_stack(move || decode(&o, segs, progress)).and_then(|r| r)
}

/// `decode` split over `jobs` engines, each on a contiguous share of the
/// segments; the shares are joined in order.
pub fn decode_parallel(o: &Options, segs: Vec<(u32, u32)>, jobs: usize) -> Result<Decoded, String> {
    let jobs = jobs.clamp(1, segs.len().max(1));
    let per = segs.len().div_ceil(jobs);
    let handles: Vec<_> = segs
        .chunks(per)
        .enumerate()
        .map(|(i, part)| {
            let (o, part) = (o.clone(), part.to_vec());
            std::thread::spawn(move || decode_on_stack(o, part, i == 0))
        })
        .collect();
    let mut all = Decoded::default();
    for h in handles {
        let d = h.join().map_err(|_| "a decoding thread panicked".to_string())??;
        all.pcm.extend_from_slice(&d.pcm);
        all.segments += d.segments;
        all.short.extend(d.short);
    }
    all.done = true;
    Ok(all)
}

/// 16-bit mono WAV bytes' header for `n` samples at `rate`.
pub fn wav_header(n: usize, rate: u32) -> Vec<u8> {
    let data = (n * 2) as u32;
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&(rate * 2).to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks() {
        assert_eq!(ticks_to_samples(0), 0);
        assert_eq!(ticks_to_samples(1000), 2205);
        assert_eq!(ticks_to_samples(300), 662);
        for t in [1u32, 7, 123, 4567, 1_000_003, 150_000_000] {
            let want = (t as f64 * 2.205).round() as i64;
            assert!((ticks_to_samples(t) as i64 - want).abs() <= 1, "{t}");
        }
    }
}
