//! Unit-selection tracing for ss-rs-ng. The voice's voicefont, where unit
//! selection lives, runs in the interpreter with hooks where it scores a
//! half-phone slot's candidates, steps the Viterbi search and settles a
//! path. Every candidate is recorded with its unit, its target cost and that
//! cost's sub-costs, its path cost and best predecessor, and the join from
//! it; the path is traced back from them as the engine does.
//!
//! Each voicefont is its own build, so the hooks are per build (`BUILDS`),
//! found in Ghidra; see ssrs_re's notes/unit_trace.md.

pub mod corpus;
pub mod unitmap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use ss_rs_ng_host::{Guest, Probe};
use ss_rs_ng_xrt::{Cpu, Mem};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Where one voicefont build keeps its unit selection. Addresses are as
/// linked (ImageBase 0x10000000); offsets are into the search context, the
/// first argument of the candidate function.
pub struct Build {
    pub name: &'static str,
    pub sha256: &'static str,
    /// The search (`ctx`) → 1 when a path was found.
    pub viterbi: u32,
    /// `(ctx, slot, list)` → the number of candidates it put in `list`.
    pub cands: u32,
    /// `(units, backpointers, prev, prev_n, new, new_n, …)`: each new node's
    /// cost becomes its best path cost, through the predecessor it records.
    pub step: u32,
    /// ScanSoft passes the node lists to `cands` and `step` by reference.
    pub lists_by_ref: bool,
    /// ScanSoft's counts and backpointers are 16-bit, RealSpeak's 8-bit.
    pub wide: bool,
    pub node: Node,
    /// The target's feature bytes (`[0]` phone, `[1]` half `l`/`r`).
    pub ctx_feats: u32,
    /// The target struct the sub-costs take their weights from.
    pub ctx_target: u32,
    /// The unit feature table, `unit_rec` bytes a unit.
    pub ctx_units: u32,
    pub unit_rec: u32,
    /// The utterance record, whose `+0x1c` is the path the engine writes.
    pub ctx_info: u32,
    pub subs: &'static [Sub],
    pub f0: Option<F0>,
    /// ScanSoft's 50,000 join penalties (`FUN_10007f20`; see `penalty_term`).
    pub penalty: bool,
    pub inv: Inventory,
}

/// Where the search context keeps the whole unit inventory
/// (`US_BuildCandidateNodes`, and the triphone lookup RS `FUN_10018e00` /
/// SS `FUN_10015e50`).
pub struct Inventory {
    /// The position table, `rec` bytes a unit: dword 0 is the position in
    /// 0.1 ms ticks (bit 31: veto), and the length in ticks is
    /// `byte[len_hi] << 4 | byte[len_lo] >> 4`.
    pub table: u32,
    pub rec: u32,
    pub len_hi: u32,
    pub len_lo: u32,
    /// The triphone candidate lists, left half then right, 0x14 bytes each:
    /// key count, sorted u32 keys `((prev·131)+centre)·131+next` (phone byte
    /// − 0x23, 130 = any), first-entry offsets, entry total, unit lists.
    pub lists: u32,
}

/// RealSpeak's join F0 term (`FUN_1000b230`), the one term it adds even to a
/// contiguous join: on a vowel's left half, the predecessor's weight
/// (`+0x10`) times a penalty on the step from its end F0 (`+0x41`) to the
/// node's start F0 (`+0x40`), piecewise in the node's `+0x1e..+0x24`.
pub struct F0 {
    /// Phone byte → inventory index, and the inventory's C/V row.
    pub index: u32,
    pub cv: u32,
}

/// A search node: one candidate unit in one slot.
pub struct Node {
    pub stride: u32,
    pub unit: u32,
    /// The target cost, until the step makes it the path cost.
    pub cost: u32,
    /// Where the unit is in the voice's data, and its length: a join is free
    /// when one unit continues where the last ended (within 3).
    pub pos: u32,
    pub len: u32,
    /// Nonzero: never contiguous.
    pub veto: u32,
}

/// One target sub-cost as the scorer calls it: `f(target[t], (unit[u] >>
/// shift) & mask, target struct)`.
pub struct Sub {
    pub name: &'static str,
    pub f: u32,
    pub t: u8,
    pub u: u8,
    pub shift: u8,
    pub mask: u8,
}

const fn sub(name: &'static str, f: u32, t: u8, u: u8, shift: u8, mask: u8) -> Sub {
    Sub { name, f, t, u, shift, mask }
}

/// RealSpeak Solo v4 2006 Tom: scorer `FUN_1000a7b0`, join `FUN_1000b230`.
/// The thirteen sub-costs in the order a left half adds them (a right half
/// adds the first two the other way round).
const RS_TOM: Build = Build {
    name: "RealSpeak 2006 Tom",
    sha256: "4d2a38fc5d20bb64a998648ca89afedd465f9f887c1dc2cef6bc7f7084ac0103",
    viterbi: 0x1000_4bf0,
    cands: 0x1000_4e00,
    step: 0x1000_4f10,
    lists_by_ref: false,
    wide: false,
    node: Node { stride: 0x48, unit: 0x18, cost: 0x14, pos: 0x00, len: 0x1c, veto: 0x38 },
    ctx_feats: 0x954,
    ctx_target: 0x95c,
    ctx_units: 0x40,
    unit_rec: 10,
    ctx_info: 0x04,
    subs: &[
        sub("t3", 0x1001_2530, 3, 3, 0, 0xff),
        sub("t4", 0x1001_25d0, 4, 5, 0, 0xff),
        sub("t5", 0x1001_2670, 5, 2, 0, 0xff),
        sub("t6", 0x1001_2710, 6, 6, 0, 0xff),
        sub("t9", 0x1001_2840, 9, 8, 0, 7),
        sub("t10", 0x1001_28c0, 10, 8, 3, 7),
        sub("t7", 0x1001_27b0, 7, 4, 0, 0xff),
        sub("t8", 0x1001_2800, 8, 0, 0, 0xff),
        sub("t12", 0x1001_29c0, 12, 7, 3, 7),
        sub("t13", 0x1001_2a40, 13, 7, 6, 1),
        sub("t14", 0x1001_2a60, 14, 1, 0, 0xff),
        sub("t15", 0x1001_2ae0, 15, 7, 0, 7),
        sub("t11", 0x1001_2940, 11, 9, 0, 7),
    ],
    f0: Some(F0 { index: 0x1002_4d18, cv: 0x1002_fd4c }),
    penalty: false,
    inv: Inventory { table: 0x3c, rec: 20, len_hi: 4, len_lo: 5, lists: 0x2c + 0x8c0 },
};

/// ScanSoft 2004 Tom: scorer `FUN_100073a0`, join `FUN_10007f20`.
const SS_TOM: Build = Build {
    name: "ScanSoft 2004 Tom",
    sha256: "ef3805f9d91e1199a3ccb3d0d6cc59d25f41c70f62096f154c873da7a073cfdc",
    viterbi: 0x1000_4610,
    cands: 0x1000_4820,
    step: 0x1000_4900,
    lists_by_ref: true,
    wide: true,
    node: Node { stride: 0x40, unit: 0x00, cost: 0x0c, pos: 0x04, len: 0x10, veto: 0x28 },
    ctx_feats: 0x12c,
    ctx_target: 0x134,
    ctx_units: 0x30,
    unit_rec: 8,
    ctx_info: 0x00,
    subs: &[
        sub("t3", 0x1000_f7e0, 3, 2, 0, 0xff),
        sub("t4", 0x1000_f840, 4, 4, 0, 0xff),
        sub("t5", 0x1000_f8a0, 5, 1, 0, 0xff),
        sub("t6", 0x1000_f900, 6, 5, 0, 0xff),
        sub("t8", 0x1000_f9b0, 8, 0, 0, 0xff),
        sub("t12", 0x1000_fb70, 12, 6, 6, 1),
        sub("t7", 0x1000_f960, 7, 3, 0, 0xff),
        sub("t9", 0x1000_f9f0, 9, 6, 0, 7),
        sub("t10", 0x1000_fa70, 10, 6, 3, 7),
        sub("t11", 0x1000_faf0, 11, 7, 0, 7),
    ],
    f0: None,
    penalty: true,
    inv: Inventory { table: 0x2c, rec: 16, len_hi: 0xb, len_lo: 0xc, lists: 0x1c + 0xd0 },
};

pub const BUILDS: &[Build] = &[RS_TOM, SS_TOM];

/// The engine's "no path" cost.
pub const UNREACHABLE: u32 = 4_000_000_000;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Cand {
    pub unit: u32,
    pub pos: u32,
    pub len: u32,
    pub target: u32,
    /// `Build::subs`, in that order.
    pub sub: Vec<u32>,
    /// The best path cost ending here (the target cost, in a phrase's first
    /// slot); `UNREACHABLE` when no predecessor can join it.
    pub acc: Option<u32>,
    /// That path's predecessor: its index in the previous slot.
    pub pred: Option<u16>,
    /// What joining from it cost: path cost − target − its path cost.
    pub join: Option<i64>,
    /// The F0 term inside `join` ([`F0`]); None where the engine has none.
    #[serde(default)]
    pub f0: Option<u32>,
    /// ScanSoft's 50,000 penalty inside `join`; None where the engine has none.
    #[serde(default)]
    pub penalty: Option<u32>,
    /// It continues the predecessor's recording.
    pub contiguous: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Slot {
    /// The engine's half-phone index: phone `slot / 2`, right half when odd.
    pub slot: i32,
    /// The L&H+ symbol the engine's phonetic input takes (see [`PHONES`]).
    pub phone: String,
    #[serde(default)]
    pub ipa: Option<String>,
    /// The engine's own phone byte, `0x..`.
    #[serde(default)]
    pub code: String,
    pub half: String,
    pub cands: Vec<Cand>,
    pub chosen: Option<usize>,
    /// The unit the engine wrote for this slot, to check the traceback by.
    pub engine_unit: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Phrase {
    pub idx: usize,
    pub found: bool,
    pub slots: Vec<Slot>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Trace {
    pub id: String,
    pub when: u64,
    pub text: String,
    pub voice: String,
    pub engine: String,
    pub build: String,
    pub subcosts: Vec<String>,
    pub seconds: f64,
    pub phrases: Vec<Phrase>,
    pub notes: Vec<String>,
}

/// One unit of the voice's inventory ([`Inventory`]).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct InvUnit {
    pub unit: u32,
    pub code: u8,
    pub half: char,
    /// In 0.1 ms ticks.
    pub pos: u32,
    pub len: u32,
    pub veto: bool,
    /// The triphone keys whose list holds the unit, as (prev, next) phone
    /// bytes; [`ANY_PHONE`] where the key leaves that side open.
    #[serde(default)]
    pub keys: Vec<(u8, u8)>,
    /// The unit's whole position-table record, as stored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw: Vec<u8>,
}

/// A triphone key's side that matches any phone.
pub const ANY_PHONE: u8 = 0xff;

#[derive(Default)]
struct Rec {
    build: Option<&'static Build>,
    phrases: Vec<Phrase>,
    open: Option<(Phrase, u32)>,
    notes: Vec<String>,
    /// The voicefont's sha256 when no build matched it.
    unknown: Option<String>,
    inventory: Option<Result<Vec<InvUnit>, String>>,
}

struct Recorder {
    vf: String,
    base: u32,
    pref: u32,
    out: Rc<RefCell<Rec>>,
    want_inventory: bool,
}

/// Every unit the triphone lists name, with its phone and half from the list
/// it is in, and its position and length from the position table.
fn read_inventory(b: &Build, ctx: u32, m: &Mem) -> Result<Vec<InvUnit>, String> {
    let inv = &b.inv;
    let mut phone: Vec<Option<(u8, char)>> = Vec::new();
    let mut ukeys: Vec<Vec<(u8, u8)>> = Vec::new();
    let side = |v: u32| if v >= 130 { ANY_PHONE } else { v as u8 + 0x23 };
    for (h, half) in [(0u32, 'l'), (1, 'r')] {
        let s = ctx + inv.lists + h * 0x14;
        let (count, keys, offs, total, lists) = (m.r32(s), m.r32(s + 4), m.r32(s + 8), m.r32(s + 12), m.r32(s + 16));
        if count == 0 || count > 1 << 22 || total > 1 << 24 {
            return Err(format!("half {half}: implausible list header (count {count}, total {total})"));
        }
        for i in 0..count {
            let key = m.r32(keys + 4 * i);
            let centre = ((key / 131) % 131) as u8;
            if centre >= 130 {
                return Err(format!("half {half}: key {i} has no centre phone"));
            }
            let code = centre + 0x23;
            let pn = (side(key / (131 * 131)), side(key % 131));
            let a = m.r32(offs + 4 * i);
            let e = if i + 1 == count { total } else { m.r32(offs + 4 * (i + 1)) };
            for j in a..e {
                let u = m.r32(lists + 4 * j) as usize;
                if u >= phone.len() {
                    phone.resize(u + 1, None);
                    ukeys.resize(u + 1, Vec::new());
                }
                if !ukeys[u].contains(&pn) {
                    ukeys[u].push(pn);
                }
                match phone[u] {
                    None => phone[u] = Some((code, half)),
                    Some(p) if p == (code, half) => {}
                    Some((c0, h0)) => {
                        return Err(format!("unit {u} listed as {c0:#04x} {h0} and {code:#04x} {half}"));
                    }
                }
            }
        }
    }
    let table = m.r32(ctx + inv.table);
    let mut out = Vec::with_capacity(phone.len());
    for (u, p) in phone.iter().enumerate() {
        let Some((code, half)) = *p else { continue };
        let rec = table + u as u32 * inv.rec;
        let w = m.r32(rec);
        let len = (m.r8(rec + inv.len_hi) as u32) << 4 | (m.r8(rec + inv.len_lo) as u32) >> 4;
        let raw = (0..inv.rec).map(|i| m.r8(rec + i)).collect();
        out.push(InvUnit { unit: u as u32, code, half, pos: w & 0x7fff_ffff, len, veto: w >> 31 != 0,
                           keys: std::mem::take(&mut ukeys[u]), raw });
    }
    Ok(out)
}

impl Recorder {
    fn at(&self, va: u32) -> u32 {
        self.base.wrapping_add(va.wrapping_sub(self.pref))
    }

    /// [`F0`] for joining `pnode` to `node`, as the join function adds it.
    /// The step calls no join function when either side is a pause.
    fn f0_term(&self, f: &F0, pnode: u32, node: u32, m: &Mem) -> u32 {
        if m.r8(pnode + 0x3c) == b'#' || m.r8(node + 0x3c) == b'#' {
            return 0;
        }
        let class = m.r8(self.at(f.cv) + m.r8(self.at(f.index) + m.r8(node + 0x3c) as u32) as u32);
        let (end, start) = (m.r8(pnode + 0x41), m.r8(node + 0x40));
        if class != b'V' || m.r8(node + 0x3d) != b'l' || end == 0xff || start == 0xff {
            return 0;
        }
        let t = |o: u32| m.r16(node + o) as i16 as i32;
        let (t1e, t20, t22, t24) = (t(0x1e), t(0x20), t(0x22), t(0x24));
        let d = start as i32 - end as i32;
        let pen = if d >= t24 {
            1000
        } else if d >= t22 {
            ((d - t22) * 100) as u32 / (t24 - t22) as u32
        } else if d >= t20 {
            0
        } else if d >= t1e {
            ((t20 - d) * 100) as u32 / (t20 - t1e) as u32
        } else {
            1000
        };
        m.r32(pnode + 0x10).wrapping_mul(pen)
    }

    fn build(&self) -> Option<&'static Build> {
        self.out.borrow().build
    }

    fn on_cands(&mut self, b: &'static Build, args: &[u32; 8], eax: u32, g: &mut Guest, c: &mut Cpu, m: &mut Mem) {
        let ctx = args[0];
        if self.want_inventory && self.out.borrow().inventory.is_none() {
            let inv = read_inventory(b, ctx, m);
            self.out.borrow_mut().inventory = Some(inv);
        }
        let slot = args[1] as u16 as i16 as i32;
        let list = if b.lists_by_ref { m.r32(args[2]) } else { args[2] };
        let n = if b.wide { (eax as u16 as i16).max(0) as u32 } else { eax & 0xff };
        let feats = m.r32(ctx + b.ctx_feats);
        let target = m.r32(ctx + b.ctx_target);
        let units = m.r32(ctx + b.ctx_units);
        let mut cands = Vec::with_capacity(n as usize);
        for i in 0..n {
            let node = list + i * b.node.stride;
            let unit = m.r32(node + b.node.unit);
            let rec = units.wrapping_add(unit.wrapping_mul(b.unit_rec));
            let mut sub = Vec::with_capacity(b.subs.len());
            for s in b.subs {
                let t = m.r8(feats + s.t as u32) as u32;
                let u = ((m.r8(rec + s.u as u32) >> s.shift) & s.mask) as u32;
                sub.push(g.call_nested_args(c, m, self.at(s.f), &[t, u, target]));
            }
            cands.push(Cand {
                unit,
                pos: m.r32(node + b.node.pos) & 0x7fff_ffff,
                len: m.r16(node + b.node.len) as u32,
                target: m.r32(node + b.node.cost),
                sub,
                acc: None,
                pred: None,
                join: None,
                f0: None,
                penalty: None,
                contiguous: None,
            });
        }
        let b = m.r8(feats);
        let (phone, ipa) = phone_name(b);
        let s = Slot {
            slot,
            phone,
            ipa,
            code: format!("0x{b:02x}"),
            half: (m.r8(feats + 1) as char).to_string(),
            cands,
            chosen: None,
            engine_unit: None,
        };
        let mut r = self.out.borrow_mut();
        match r.open.as_mut() {
            Some((ph, _)) => ph.slots.push(s),
            None => r.notes.push(format!("slot {slot} scored outside a search")),
        }
    }

    fn on_step(&mut self, b: &'static Build, args: &[u32; 8], m: &mut Mem) {
        let (prev, prev_n, new, new_n) = if b.lists_by_ref {
            (m.r32(args[2]), args[3] as u16 as i16 as u32, m.r32(args[4]), args[5] as u16 as i16 as u32)
        } else {
            (args[2], args[3] & 0xff, args[4], args[5] & 0xff)
        };
        let bp = args[1];
        let nd = &b.node;
        let mut r = self.out.borrow_mut();
        let mut note = None;
        if let Some((ph, _)) = r.open.as_mut() {
            if let Some(s) = ph.slots.last_mut() {
                if s.cands.len() as u32 != new_n {
                    note = Some(format!("slot {}: {} candidates scored, {} stepped", s.slot, s.cands.len(), new_n));
                }
                for (i, cand) in s.cands.iter_mut().enumerate().take(new_n as usize) {
                    let node = new + i as u32 * nd.stride;
                    let acc = m.r32(node + nd.cost);
                    let p = if b.wide { m.r16(bp + 2 * i as u32) as u32 } else { m.r8(bp + i as u32) as u32 };
                    cand.acc = Some(acc);
                    if p >= prev_n || acc >= UNREACHABLE {
                        continue;
                    }
                    let pnode = prev + p * nd.stride;
                    let pacc = m.r32(pnode + nd.cost);
                    cand.pred = Some(p as u16);
                    cand.join = Some(acc as i64 - cand.target as i64 - pacc as i64);
                    let gap = (m.r16(pnode + nd.len) as u32)
                        .wrapping_sub(m.r32(node + nd.pos))
                        .wrapping_add(m.r32(pnode + nd.pos)) as i32;
                    let contiguous = m.r32(pnode + nd.veto) == 0 && gap.unsigned_abs() <= 3;
                    cand.contiguous = Some(contiguous);
                    cand.f0 = b.f0.as_ref().map(|f| self.f0_term(f, pnode, node, m));
                    cand.penalty = b.penalty.then(|| penalty_term(pnode, node, contiguous, m));
                }
            }
        }
        if let Some(n) = note {
            r.notes.push(n);
        }
    }

    fn on_viterbi(&mut self, b: &'static Build, eax: u32, m: &mut Mem) {
        let mut r = self.out.borrow_mut();
        let Some((mut ph, ctx)) = r.open.take() else { return };
        ph.found = eax & 0xff != 0;
        if let Some(last) = ph.slots.last() {
            let cost = |c: &Cand| c.acc.unwrap_or(c.target);
            let mut k = None;
            for (i, c) in last.cands.iter().enumerate() {
                if k.is_none_or(|j: usize| cost(c) < cost(&last.cands[j])) {
                    k = Some(i);
                }
            }
            for s in ph.slots.iter_mut().rev() {
                let Some(i) = k else { break };
                if i >= s.cands.len() {
                    break;
                }
                s.chosen = Some(i);
                k = s.cands[i].pred.map(|p| p as usize);
            }
        }
        let path = m.r32(m.r32(ctx + b.ctx_info) + 0x1c);
        for s in ph.slots.iter_mut() {
            if path != 0 && s.slot >= 0 {
                s.engine_unit = Some(m.r32(path + 4 * s.slot as u32));
            }
        }
        r.phrases.push(ph);
    }
}

impl Probe for Recorder {
    fn loaded(&mut self, stem: &str, sha256: &str, base: u32, pref: u32) -> Vec<u32> {
        if stem != self.vf {
            return Vec::new();
        }
        let Some(b) = BUILDS.iter().find(|b| b.sha256 == sha256) else {
            self.out.borrow_mut().unknown = Some(sha256.to_string());
            return Vec::new();
        };
        self.base = base;
        self.pref = pref;
        self.out.borrow_mut().build = Some(b);
        vec![self.at(b.viterbi), self.at(b.cands), self.at(b.step)]
    }

    fn enter(&mut self, va: u32, args: &[u32; 8], _m: &Mem) -> bool {
        if let Some(b) = self.build() {
            if va == self.at(b.viterbi) {
                let mut r = self.out.borrow_mut();
                let idx = r.phrases.len();
                r.open = Some((Phrase { idx, found: false, slots: Vec::new() }, args[0]));
            }
        }
        true
    }

    fn exit(&mut self, va: u32, args: &[u32; 8], eax: u32, g: &mut Guest, c: &mut Cpu, m: &mut Mem) {
        let Some(b) = self.build() else { return };
        if va == self.at(b.cands) {
            self.on_cands(b, args, eax, g, c, m);
        } else if va == self.at(b.step) {
            self.on_step(b, args, m);
        } else if va == self.at(b.viterbi) {
            self.on_viterbi(b, eax, m);
        }
    }
}

/// ScanSoft's 50,000 join penalty, as `FUN_10007f20` adds it. Leaving a right
/// half whose `+0x14` is 1: on any join, into a node whose `+0x38` is 0 and
/// that is not a pause. Otherwise, on a join that is not contiguous: when the
/// predecessor's `+0x3c` and `+0x38` are both set. None between a pause's two
/// halves, where the step calls no join.
fn penalty_term(pnode: u32, node: u32, contiguous: bool, m: &Mem) -> u32 {
    let (pph, phalf) = (m.r8(pnode + 0x2c), m.r8(pnode + 0x2d));
    let (ph, half) = (m.r8(node + 0x2c), m.r8(node + 0x2d));
    if (pph, phalf, ph, half) == (b'#', b'l', b'#', b'r') {
        return 0;
    }
    if m.r8(pnode + 0x14) == 1 && phalf == b'r' {
        if m.r32(node + 0x38) == 0 && ph != b'#' {
            50_000
        } else {
            0
        }
    } else if !contiguous && m.r32(pnode + 0x3c) != 0 && m.r32(pnode + 0x38) != 0 {
        50_000
    } else {
        0
    }
}

/// Both Toms' phone bytes: the 46 of the voicefont's inventory
/// (RealSpeak `0x1002fc5c`, ScanSoft `0x100be8e0` in `vf_tom_full.dll`),
/// with the L&H+ symbol the engine's phonetic input turns into each and its
/// IPA. Each was checked by tracing that symbol's phonetic input, or words
/// that produce it. Syllabic n and l have no input symbol and are named
/// in X-SAMPA; `q` is in the inventory but never came out of the US English
/// front end.
pub const PHONES: [(u8, &str, Option<&str>); 46] = [
    (b'#', "#", None),
    (b'p', "p", Some("p")), (b'b', "b", Some("b")), (b't', "t", Some("t")), (b'd', "d", Some("d")),
    (b'k', "k", Some("k")), (b'g', "g", Some("ɡ")), (b'C', "t&S", Some("tʃ")), (b'G', "d&Z", Some("dʒ")),
    (b'f', "f", Some("f")), (b'v', "v", Some("v")), (b'T', "T", Some("θ")), (b'D', "D", Some("ð")),
    (b's', "s", Some("s")), (b'z', "z", Some("z")), (b'S', "S", Some("ʃ")), (b'Z', "Z", Some("ʒ")),
    (b'h', "h", Some("h")), (b'm', "m", Some("m")), (b'n', "n", Some("n")), (b'N', "nK", Some("ŋ")),
    (b'l', "l", Some("l")), (b'r', "R+", Some("ɹ")), (b'j', "j", Some("j")), (b'w', "w", Some("w")),
    (b'R', "r6", Some("ɾ")), (b'L', "l=", Some("l̩")), (0xa4, "n=", Some("n̩")), (b'q', "q", None),
    (b'i', "i", Some("i")), (b'I', "I", Some("ɪ")), (b'E', "E", Some("ɛ")), (0x91, "@", Some("æ")),
    (b'a', "A", Some("ɑ")), (b'A', "O", Some("ɔ")), (b'^', "^", Some("ʌ")), (b'U', "U", Some("ʊ")),
    (b'u', "u", Some("u")), (b'e', "E0R+", Some("ɝ")), (b'$', "$", Some("ə")), (0x8b, "i0", Some("ɨ")),
    (b'J', "e&I", Some("eɪ")), (b'Y', "a&I", Some("aɪ")), (b'y', "O&I", Some("ɔɪ")), (b'O', "o&U", Some("oʊ")),
    (b'@', "a&U", Some("aʊ")),
];

/// An engine phone byte's name and IPA; a byte [`PHONES`] lacks is itself
/// when printable.
pub fn phone_name(b: u8) -> (String, Option<String>) {
    match PHONES.iter().find(|p| p.0 == b) {
        Some(&(_, name, ipa)) => (name.to_string(), ipa.map(str::to_string)),
        None if b.is_ascii_graphic() => ((b as char).to_string(), None),
        None => (format!("\\x{b:02x}"), None),
    }
}

/// What to trace.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Options {
    pub text: String,
    /// A voice name (Tom by default) or a voice's folder.
    pub voice: Option<String>,
    /// `realspeak` or `scansoft`.
    pub engine: Option<String>,
    pub speech: Option<PathBuf>,
    #[serde(default)]
    pub voices: Vec<PathBuf>,
    pub volume: Option<u32>,
    pub speed: Option<u32>,
}

/// Synthesize `o.text` with unit selection traced; also the audio, 16-bit
/// mono, and its sample rate. Runs on the calling thread, which needs
/// `ss_rs_ng::ENGINE_STACK` (`trace` does that).
pub fn run(o: &Options) -> Result<(Trace, Vec<u8>, u32), String> {
    run_with(o, false).map(|(t, pcm, rate, _)| (t, pcm, rate))
}

/// The voice's whole unit inventory ([`InvUnit`], by unit) and its build's
/// name, read from the search context while `o.text` is synthesized. Needs
/// `ss_rs_ng::ENGINE_STACK` (`units` does that).
pub fn read_units(o: &Options) -> Result<(String, Vec<InvUnit>), String> {
    let (t, _, _, inv) = run_with(o, true)?;
    match inv {
        Some(r) => r.map(|v| (t.build, v)),
        None => Err("the voicefont scored no slot, so there was no search context to read".into()),
    }
}

/// `read_units` on a thread with the engine's stack.
pub fn units(o: Options) -> Result<(String, Vec<InvUnit>), String> {
    ss_rs_ng::on_engine_stack(move || read_units(&o)).and_then(|r| r)
}

type Inv = Option<Result<Vec<InvUnit>, String>>;

fn run_with(o: &Options, want_inventory: bool) -> Result<(Trace, Vec<u8>, u32, Inv), String> {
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
    let vf = ss_rs_ng::voicefont(voice);
    let stem = vf.rsplit('/').next().unwrap_or(&vf).trim_end_matches(".dll").to_string();
    let out = Rc::new(RefCell::new(Rec::default()));
    let probe = Recorder { vf: stem.clone(), base: 0, pref: 0, out: out.clone(), want_inventory };
    let mut eng = ss_rs_ng::open_with(pack, be, voice, &[stem.clone()], Some(Box::new(probe)))?;
    let text = ss_rs_ng::encode(o.text.as_bytes(), voice.codepage);
    let vol = ss_rs_ng::engine_volume(o.volume.unwrap_or(ss_rs_ng::DEFAULT_VOLUME));
    let pre = ss_rs_ng::prefix(vol, o.speed);
    let pcm = eng.say(&[pre.as_slice(), text.trim_ascii()].concat())?;
    let rate = eng.rate;
    drop(eng);
    let rec = std::mem::take(&mut *out.borrow_mut());
    let Some(b) = rec.build else {
        return Err(match rec.unknown {
            Some(sha) => format!(
                "{}: its voicefont {stem}.dll is a build the tracer has no hooks for (sha256 {sha}); \
                 it knows {}",
                ss_rs_ng::display_name(pack, voice),
                BUILDS.iter().map(|b| b.name).collect::<Vec<_>>().join(", ")
            ),
            None => format!("{stem}.dll was never loaded"),
        });
    };
    let mut notes = rec.notes;
    let mismatched: usize = rec
        .phrases
        .iter()
        .flat_map(|p| &p.slots)
        .filter(|s| matches!((s.chosen, s.engine_unit), (Some(i), Some(u)) if s.cands[i].unit != u))
        .count();
    if mismatched > 0 {
        notes.push(format!(
            "{mismatched} slot(s) where the traced-back unit is not the one the engine wrote (a phrase's last slot can hold a boundary value)"
        ));
    }
    let trace = Trace {
        id: new_id(&o.text),
        when: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        text: o.text.clone(),
        voice: voice.name.to_string(),
        engine: ss_rs_ng::voice_engine(pack, voice).to_string(),
        build: b.name.to_string(),
        subcosts: b.subs.iter().map(|s| s.name.to_string()).collect(),
        seconds: pcm.len() as f64 / 2.0 / rate as f64,
        phrases: rec.phrases,
        notes,
    };
    Ok((trace, pcm, rate, rec.inventory))
}

/// `run` on a thread with the engine's stack.
pub fn trace(o: Options) -> Result<(Trace, Vec<u8>, u32), String> {
    ss_rs_ng::on_engine_stack(move || run(&o)).and_then(|r| r)
}

fn new_id(text: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write(text.as_bytes());
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.write_u32(std::process::id());
    format!("{:08x}", h.finish() as u32)
}

// ---------------------------------------------------------------- storage

/// `$SSRSNG_TRACE_CACHE`, or `~/.cache/ss-rs-ng-trace` (`%LOCALAPPDATA%` on
/// Windows): every client's traces, by id.
pub fn cache_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("SSRSNG_TRACE_CACHE") {
        return PathBuf::from(d);
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("ss-rs-ng-trace")
}

pub fn save(t: &Trace) -> Result<PathBuf, String> {
    let dir = cache_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let p = dir.join(format!("{}.json", t.id));
    let s = serde_json::to_string(t).map_err(|e| e.to_string())?;
    std::fs::write(&p, s).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(p)
}

pub fn load(id: &str) -> Result<Trace, String> {
    let p = cache_dir().join(format!("{id}.json"));
    let s = std::fs::read_to_string(&p).map_err(|_| format!("no trace '{id}' (traces live in {})", cache_dir().display()))?;
    serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display()))
}

/// The most recent traces, newest first.
pub fn list(limit: usize) -> Vec<Value> {
    let mut all: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(cache_dir())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .collect()
        })
        .unwrap_or_default();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.iter()
        .take(limit)
        .filter_map(|(_, p)| serde_json::from_str::<Trace>(&std::fs::read_to_string(p).ok()?).ok())
        .map(|t| {
            json!({"id": t.id, "when": t.when, "voice": t.voice, "engine": t.engine,
                   "slots": t.phrases.iter().map(|p| p.slots.len()).sum::<usize>(), "text": clip(&t.text, 120)})
        })
        .collect()
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

// ---------------------------------------------------------------- views

/// Every slot of a trace in order: (row k, phrase, slot).
pub fn slots(t: &Trace) -> impl Iterator<Item = (usize, &Phrase, &Slot)> {
    t.phrases.iter().flat_map(|p| p.slots.iter().map(move |s| (p, s))).enumerate().map(|(k, (p, s))| (k, p, s))
}

fn rank_by_target(s: &Slot, i: usize) -> usize {
    1 + s.cands.iter().filter(|c| c.target < s.cands[i].target).count()
}

/// One row per slot: the unit chosen and why it was cheap.
pub fn row(k: usize, p: &Phrase, s: &Slot) -> Value {
    let mut r = json!({"k": k, "phrase": p.idx, "slot": s.slot, "phone": s.phone, "ipa": s.ipa, "code": s.code, "half": s.half, "cands": s.cands.len()});
    if let Some(i) = s.chosen {
        let c = &s.cands[i];
        r["unit"] = json!(c.unit);
        r["pos"] = json!(c.pos);
        r["len"] = json!(c.len);
        r["target"] = json!(c.target);
        r["target_rank"] = json!(rank_by_target(s, i));
        r["join"] = json!(c.join);
        r["f0"] = json!(c.f0);
        r["penalty"] = json!(c.penalty);
        r["contiguous"] = json!(c.contiguous);
        r["path_cost"] = json!(c.acc.unwrap_or(c.target));
    }
    r
}

/// A trace's header and rows `offset..offset+limit`.
pub fn summary(t: &Trace, offset: usize, limit: usize) -> Value {
    let total: usize = t.phrases.iter().map(|p| p.slots.len()).sum();
    let rows: Vec<Value> = slots(t).skip(offset).take(limit).map(|(k, p, s)| row(k, p, s)).collect();
    let chosen: Vec<&Cand> = slots(t).filter_map(|(_, _, s)| s.chosen.map(|i| &s.cands[i])).collect();
    let contiguous = chosen.iter().filter(|c| c.contiguous == Some(true)).count();
    let mut v = json!({
        "id": t.id, "voice": t.voice, "engine": t.engine, "build": t.build, "text": clip(&t.text, 400),
        "seconds": (t.seconds * 1000.0).round() / 1000.0, "phrases": t.phrases.len(), "slots": total,
        "contiguous_joins": contiguous,
        "target_cost": chosen.iter().map(|c| c.target as u64).sum::<u64>(),
        "join_cost": chosen.iter().filter_map(|c| c.join).sum::<i64>(),
        "subcosts": t.subcosts,
        "rows": rows,
    });
    if offset + limit < total {
        v["more"] = json!(total - offset - limit);
    }
    if !t.notes.is_empty() {
        v["notes"] = json!(t.notes);
    }
    v
}

/// One slot in full: its candidates, cheapest path first, with each one's
/// sub-costs, predecessor and join.
pub fn slot_detail(t: &Trace, k: usize, top: usize) -> Result<Value, String> {
    let all: Vec<(usize, &Phrase, &Slot)> = slots(t).collect();
    let &(_, p, s) = all.get(k).ok_or_else(|| format!("trace {} has {} slots; k is 0..{}", t.id, all.len(), all.len()))?;
    let prev = if k > 0 && all[k - 1].1.idx == p.idx { Some(all[k - 1].2) } else { None };
    let mut order: Vec<usize> = (0..s.cands.len()).collect();
    order.sort_by_key(|&i| (s.cands[i].acc.unwrap_or(s.cands[i].target), i));
    let mut shown: Vec<usize> = order.iter().copied().take(top).collect();
    if let Some(ch) = s.chosen {
        if !shown.contains(&ch) {
            shown.push(ch);
        }
    }
    let cands: Vec<Value> = shown
        .iter()
        .map(|&i| {
            let c = &s.cands[i];
            let subs: serde_json::Map<String, Value> =
                t.subcosts.iter().zip(&c.sub).filter(|(_, v)| **v != 0).map(|(n, v)| (n.clone(), json!(v))).collect();
            let other = c.target as i64 - c.sub.iter().map(|&v| v as i64).sum::<i64>();
            let mut v = json!({
                "i": i, "unit": c.unit, "pos": c.pos, "len": c.len, "target": c.target,
                "target_rank": rank_by_target(s, i), "sub": subs, "path_cost": c.acc.unwrap_or(c.target),
                "pred": c.pred, "join": c.join, "f0": c.f0, "penalty": c.penalty, "contiguous": c.contiguous,
            });
            if other != 0 {
                v["sub_other"] = json!(other);
            }
            if let (Some(pp), Some(ps)) = (c.pred, prev) {
                v["pred_unit"] = json!(ps.cands.get(pp as usize).map(|x| x.unit));
                v["pred_chosen"] = json!(ps.chosen == Some(pp as usize));
            }
            if s.chosen == Some(i) {
                v["chosen"] = json!(true);
            }
            v
        })
        .collect();
    Ok(json!({
        "id": t.id, "k": k, "phrase": p.idx, "slot": s.slot, "phone": s.phone, "ipa": s.ipa, "code": s.code, "half": s.half,
        "cands": s.cands.len(), "chosen": s.chosen, "engine_unit": s.engine_unit,
        "note": "costs are the engine's integers (1.0 = 100,000); target = sum of sub-costs; join = path cost - target - predecessor's path cost",
        "candidates": cands,
    }))
}

/// Where two traces part: per slot, the units each chose and their costs.
pub fn diff(a: &Trace, b: &Trace, limit: usize) -> Value {
    let sa: Vec<(usize, &Phrase, &Slot)> = slots(a).collect();
    let sb: Vec<(usize, &Phrase, &Slot)> = slots(b).collect();
    let chosen = |s: &Slot| s.chosen.map(|i| s.cands[i].clone());
    let mut rows = Vec::new();
    let mut differing = 0;
    let mut first = None;
    for k in 0..sa.len().max(sb.len()) {
        let (x, y) = (sa.get(k).map(|t| t.2), sb.get(k).map(|t| t.2));
        let (cx, cy) = (x.and_then(chosen), y.and_then(chosen));
        let same = matches!((&cx, &cy), (Some(p), Some(q)) if p.unit == q.unit);
        if same {
            continue;
        }
        differing += 1;
        first.get_or_insert(k);
        if rows.len() < limit {
            let side = |s: Option<&Slot>, c: &Option<Cand>| match (s, c) {
                (Some(s), Some(c)) => json!({"phone": s.phone, "ipa": s.ipa, "code": s.code, "half": s.half, "unit": c.unit, "target": c.target,
                                             "join": c.join, "f0": c.f0, "penalty": c.penalty, "contiguous": c.contiguous, "cands": s.cands.len(),
                                             "has_other_unit": false}),
                (Some(s), None) => json!({"phone": s.phone, "ipa": s.ipa, "code": s.code, "half": s.half, "unit": null}),
                _ => Value::Null,
            };
            let mut ra = side(x, &cx);
            let mut rb = side(y, &cy);
            // Whether the other run's unit was even a candidate here.
            if let (Some(xs), Some(c)) = (x, &cy) {
                ra["has_other_unit"] = json!(xs.cands.iter().any(|q| q.unit == c.unit));
            }
            if let (Some(ys), Some(c)) = (y, &cx) {
                rb["has_other_unit"] = json!(ys.cands.iter().any(|q| q.unit == c.unit));
            }
            rows.push(json!({"k": k, "a": ra, "b": rb}));
        }
    }
    let mut v = json!({
        "a": {"id": a.id, "voice": a.voice, "engine": a.engine, "slots": sa.len(), "text": clip(&a.text, 200)},
        "b": {"id": b.id, "voice": b.voice, "engine": b.engine, "slots": sb.len(), "text": clip(&b.text, 200)},
        "same_text": a.text == b.text, "differing": differing, "first": first, "rows": rows,
    });
    if differing > limit {
        v["more"] = json!(differing - limit);
    }
    v
}
