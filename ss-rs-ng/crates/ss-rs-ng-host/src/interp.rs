//! The fallback for code the build did not translate: a module it does not
//! know (another voice, another language) is loaded at run time
//! (`Guest::load_foreign`) and its x86 is run here, one instruction at a
//! time. Each instruction does what `tools/x86xlate.py`'s `semantics()`
//! makes translated code do: the same `Cpu` methods with the same operands
//! in the same order, so a module renders the same bytes interpreted as it
//! would translated. Decoding follows the translator's `Insn`, which follows
//! `oracle/emu/cpu.c`; what the translator traps on traps here.
//!
//! Control leaves to translated code or a host thunk through the pack's
//! `enter`, as a translated `call` does, and comes back the same way: a
//! translated function, or this interpreter entered from one, returns when a
//! `ret` pops the return address its caller pushed.

use crate::Guest;
use ss_rs_ng_xrt::{self as xrt, Cpu, Mem, CF, DF, ESP, OF, ZF};

const SSE: &[u8] = &[
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x28, 0x29, 0x2A, 0x2B, 0x2C, 0x2D, 0x2E, 0x2F, 0x50, 0x51, 0x52,
    0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x5B, 0x5C, 0x5D, 0x5E, 0x5F, 0x60, 0x61, 0x62, 0x64, 0x65, 0x66,
    0x68, 0x69, 0x6A, 0x6C, 0x6D, 0x74, 0x75, 0x76, 0x6E, 0x6F, 0x70, 0x71, 0x72, 0x73, 0x7E, 0x7F, 0xD7, 0xC2, 0xC4,
    0xC5, 0xC6, 0xD1, 0xD2, 0xD3, 0xD4, 0xD6, 0xDA, 0xDB, 0xDE, 0xDF, 0xE1, 0xE2, 0xE6, 0xEA, 0xEB, 0xEE, 0xEF, 0xF1,
    0xF2, 0xF3, 0xF8, 0xF9, 0xFA, 0xFB, 0xFC, 0xFD, 0xFE,
];
const SEGSEL: [u32; 8] = [0x23, 0x1b, 0x23, 0x23, 0x3b, 0x63, 0, 0];

/// A memory operand's address with its parts resolved: base, index <<
/// scale, displacement, as `D::modrm` adds them (no segment prefix).
#[derive(Clone, Copy)]
struct Ea {
    base: u8,
    idx: u8,
    scale: u8,
    disp: u32,
}

const NOREG: u8 = 8;

impl Ea {
    #[inline(always)]
    fn at(&self, c: &Cpu) -> u32 {
        let mut a = self.disp;
        if self.base != NOREG {
            a = a.wrapping_add(c.r[self.base as usize]);
        }
        if self.idx != NOREG {
            a = a.wrapping_add(c.r[self.idx as usize] << self.scale);
        }
        a
    }
}

/// An operand decoded once: a 32-bit register or a memory address.
#[derive(Clone, Copy)]
enum Rm {
    Reg(u8),
    Mem(Ea),
}

impl Rm {
    #[inline(always)]
    fn rd(&self, c: &Cpu, m: &Mem) -> u32 {
        match self {
            Rm::Reg(r) => c.r[*r as usize],
            Rm::Mem(e) => m.r32(e.at(c)),
        }
    }
    /// Byte operands name al..bh as `D::rd` does.
    #[inline(always)]
    fn rd_sz(&self, c: &Cpu, m: &Mem, sz: u8) -> u32 {
        match self {
            Rm::Reg(r) => greg(c, *r as usize, sz as usize),
            Rm::Mem(e) => {
                let a = e.at(c);
                match sz {
                    1 => m.r8(a) as u32,
                    2 => m.r16(a) as u32,
                    _ => m.r32(a),
                }
            }
        }
    }
    #[inline(always)]
    fn wr_sz(&self, c: &mut Cpu, m: &mut Mem, sz: u8, v: u32) {
        match self {
            Rm::Reg(r) => sreg(c, *r as usize, sz as usize, v),
            Rm::Mem(e) => {
                let a = e.at(c);
                match sz {
                    1 => m.w8(a, v as u8),
                    2 => m.w16(a, v as u16),
                    _ => m.w32(a, v),
                }
            }
        }
    }
}

/// The hot forms, decoded once per address; `Slow` is everything else,
/// which `step` decodes every time. Each does what `step` does for it.
#[derive(Clone, Copy)]
enum Fast {
    Slow,
    /// `mov r32, r/m32` (load true) or `mov r/m32, r32`.
    Mov { reg: u8, rm: Rm, load: bool },
    /// ALU group `g` (7 = cmp) on r32 and r/m32; `to_reg` for the 02/03 forms.
    Alu { g: u8, reg: u8, rm: Rm, to_reg: bool },
    /// ALU group `g` on r/m32 and an immediate (81, 83).
    AluImm { g: u8, rm: Rm, imm: u32 },
    Test { reg: u8, rm: Rm },
    Lea { reg: u8, ea: Ea },
    MovImm { reg: u8, imm: u32 },
    IncDec { reg: u8, inc: bool },
    Push { reg: u8 },
    Pop { reg: u8 },
    PushImm { imm: u32 },
    /// movzx/movsx r32 from 8 or 16 bits.
    Movx { reg: u8, rm: Rm, sz: u8, signed: bool },
    Jcc { cc: u8, target: u32 },
    Jmp { target: u32 },
    Call { target: u32 },
    Ret { n: u32 },
    /// The 8- and 16-bit forms of `Mov`, `Alu`, `AluImm` and `Test`.
    MovS { sz: u8, reg: u8, rm: Rm, load: bool },
    AluS { sz: u8, g: u8, reg: u8, rm: Rm, to_reg: bool },
    AluImmS { sz: u8, g: u8, rm: Rm, imm: u32 },
    TestS { sz: u8, reg: u8, rm: Rm },
    /// C6/C7, B0-B7, and 16-bit B8-BF.
    MovRmImm { sz: u8, rm: Rm, imm: u32 },
    /// C0/C1/D0-D3; `cl` takes the count from cl.
    Shift { sz: u8, op: u8, rm: Rm, cnt: u8, cl: bool },
    /// FE/FF /0 and /1.
    IncDecRm { sz: u8, rm: Rm, inc: bool },
    /// 0F AF.
    Imul { sz: u8, reg: u8, rm: Rm },
    Cwd { sz: u8 },
}

/// The memory operand at `p` (after a ModRM byte `b`), and where it ends.
fn ea_at(m: &Mem, b: u8, mut p: u32) -> (Ea, u32) {
    let (md, rm) = (b >> 6, b & 7);
    let mut e = Ea { base: NOREG, idx: NOREG, scale: 0, disp: 0 };
    if rm == 4 {
        let sib = m.r8(p);
        p += 1;
        let (scale, idx, base) = (sib >> 6, (sib >> 3) & 7, sib & 7);
        if base == 5 && md == 0 {
            e.disp = m.r32(p);
            p += 4;
        } else {
            e.base = base;
        }
        if idx != 4 {
            e.idx = idx;
            e.scale = scale;
        }
    } else if rm == 5 && md == 0 {
        e.disp = m.r32(p);
        p += 4;
    } else {
        e.base = rm;
    }
    if md == 1 {
        e.disp = e.disp.wrapping_add(m.r8(p) as i8 as i32 as u32);
        p += 1;
    } else if md == 2 {
        e.disp = e.disp.wrapping_add(m.r32(p));
        p += 4;
    }
    (e, p)
}

/// The r/m operand after a ModRM byte at `p`: (reg field, operand, end).
fn rm_at(m: &Mem, p: u32) -> (u8, Rm, u32) {
    let b = m.r8(p);
    let reg = (b >> 3) & 7;
    if b >> 6 == 3 {
        return (reg, Rm::Reg(b & 7), p + 1);
    }
    let (e, end) = ea_at(m, b, p + 1);
    (reg, Rm::Mem(e), end)
}

/// The forms that take any operand size, `sz` being 2 after a 66 prefix and
/// 4 otherwise. 32-bit results use the 32-bit variants.
fn decode_sized(m: &Mem, op: u8, p: u32, sz: u8) -> Option<(Fast, u32)> {
    let immz = |at: u32| if sz == 2 { (m.r16(at) as u32, at + 2) } else { (m.r32(at), at + 4) };
    let simm8 = |at: u32| m.r8(at) as i8 as i32 as u32;
    Some(match op {
        _ if op < 0x40 && (op & 7) <= 3 => {
            let s = if op & 1 == 0 { 1 } else { sz };
            let (reg, rm, end) = rm_at(m, p);
            let (g, to_reg) = (op >> 3, op & 2 != 0);
            if s == 4 {
                (Fast::Alu { g, reg, rm, to_reg }, end)
            } else {
                (Fast::AluS { sz: s, g, reg, rm, to_reg }, end)
            }
        }
        _ if op < 0x40 && (op & 7) <= 5 => {
            let g = op >> 3;
            let (s, imm, end) = if op & 7 == 4 {
                (1, m.r8(p) as u32, p + 1)
            } else {
                let (v, e) = immz(p);
                (sz, v, e)
            };
            if s == 4 {
                (Fast::AluImm { g, rm: Rm::Reg(0), imm }, end)
            } else {
                (Fast::AluImmS { sz: s, g, rm: Rm::Reg(0), imm }, end)
            }
        }
        0x80 | 0x81 | 0x83 => {
            let (g, rm, end) = rm_at(m, p);
            let (s, imm, end) = match op {
                0x80 => (1, m.r8(end) as u32, end + 1),
                0x81 => {
                    let (v, e) = immz(end);
                    (sz, v, e)
                }
                _ => (sz, simm8(end), end + 1),
            };
            if s == 4 {
                (Fast::AluImm { g, rm, imm }, end)
            } else {
                (Fast::AluImmS { sz: s, g, rm, imm }, end)
            }
        }
        0x84 | 0x85 => {
            let s = if op == 0x84 { 1 } else { sz };
            let (reg, rm, end) = rm_at(m, p);
            if s == 4 {
                (Fast::Test { reg, rm }, end)
            } else {
                (Fast::TestS { sz: s, reg, rm }, end)
            }
        }
        0x88..=0x8B => {
            let s = if op & 1 == 0 { 1 } else { sz };
            let (reg, rm, end) = rm_at(m, p);
            let load = op & 2 != 0;
            if s == 4 {
                (Fast::Mov { reg, rm, load }, end)
            } else {
                (Fast::MovS { sz: s, reg, rm, load }, end)
            }
        }
        0x99 => (Fast::Cwd { sz }, p),
        0xB0..=0xB7 => (Fast::MovRmImm { sz: 1, rm: Rm::Reg(op - 0xB0), imm: m.r8(p) as u32 }, p + 1),
        0xB8..=0xBF if sz == 2 => (Fast::MovRmImm { sz: 2, rm: Rm::Reg(op - 0xB8), imm: m.r16(p) as u32 }, p + 2),
        0xC6 | 0xC7 => {
            let (_, rm, end) = rm_at(m, p);
            let (s, imm, end) = if op == 0xC6 {
                (1, m.r8(end) as u32, end + 1)
            } else {
                let (v, e) = immz(end);
                (sz, v, e)
            };
            (Fast::MovRmImm { sz: s, rm, imm }, end)
        }
        0xC0 | 0xC1 | 0xD0..=0xD3 => {
            let s = if matches!(op, 0xC0 | 0xD0 | 0xD2) { 1 } else { sz };
            let (g, rm, end) = rm_at(m, p);
            let (cnt, cl, end) = match op {
                0xC0 | 0xC1 => (m.r8(end), false, end + 1),
                0xD0 | 0xD1 => (1, false, end),
                _ => (0, true, end),
            };
            (Fast::Shift { sz: s, op: g, rm, cnt, cl }, end)
        }
        0xFE | 0xFF => {
            let s = if op == 0xFE { 1 } else { sz };
            let (g, rm, end) = rm_at(m, p);
            if g > 1 {
                return None;
            }
            (Fast::IncDecRm { sz: s, rm, inc: g == 0 }, end)
        }
        0x0F if m.r8(p) == 0xAF => {
            let (reg, rm, end) = rm_at(m, p + 1);
            (Fast::Imul { sz, reg, rm }, end)
        }
        _ => return None,
    })
}

/// The instruction at `va` as a `Fast` form, and where it ends.
fn decode_fast(m: &Mem, va: u32) -> (Fast, u32) {
    let op = m.r8(va);
    let p = va + 1;
    let slow = (Fast::Slow, va);
    if op == 0x66 {
        return decode_sized(m, m.r8(p), p + 1, 2).unwrap_or(slow);
    }
    if let Some(f) = decode_sized(m, op, p, 4) {
        return f;
    }
    match op {
        0x8D => match rm_at(m, p) {
            (reg, Rm::Mem(ea), end) => (Fast::Lea { reg, ea }, end),
            _ => slow,
        },
        0xB8..=0xBF => (Fast::MovImm { reg: op - 0xB8, imm: m.r32(p) }, p + 4),
        0x40..=0x4F => (Fast::IncDec { reg: op & 7, inc: op < 0x48 }, p),
        0x50..=0x57 => (Fast::Push { reg: op - 0x50 }, p),
        0x58..=0x5F => (Fast::Pop { reg: op - 0x58 }, p),
        0x68 => (Fast::PushImm { imm: m.r32(p) }, p + 4),
        0x6A => (Fast::PushImm { imm: m.r8(p) as i8 as i32 as u32 }, p + 1),
        0x70..=0x7F => {
            let end = p + 1;
            (Fast::Jcc { cc: op - 0x70, target: end.wrapping_add(m.r8(p) as i8 as i32 as u32) }, end)
        }
        0xEB => {
            let end = p + 1;
            (Fast::Jmp { target: end.wrapping_add(m.r8(p) as i8 as i32 as u32) }, end)
        }
        0xE9 => (Fast::Jmp { target: (p + 4).wrapping_add(m.r32(p)) }, p + 4),
        0xE8 => {
            let end = p + 4;
            let target = end.wrapping_add(m.r32(p));
            if target == end {
                slow
            } else {
                (Fast::Call { target }, end)
            }
        }
        0xC3 => (Fast::Ret { n: 0 }, p),
        0xC2 => (Fast::Ret { n: m.r16(p) as u32 }, p + 2),
        0x0F => {
            let o = m.r8(p);
            match o {
                0x80..=0x8F => {
                    let end = p + 5;
                    (Fast::Jcc { cc: o - 0x80, target: end.wrapping_add(m.r32(p + 1)) }, end)
                }
                0xB6 | 0xB7 | 0xBE | 0xBF => {
                    let (reg, rm, end) = rm_at(m, p + 1);
                    let sz = if matches!(o, 0xB6 | 0xBE) { 1 } else { 2 };
                    (Fast::Movx { reg, rm, sz, signed: o >= 0xBE }, end)
                }
                _ => slow,
            }
        }
        _ => slow,
    }
}

/// `Cpu::shift` for 32-bit shl, shr and sar, inline; the rotates go to it.
#[inline(always)]
fn shift32(c: &mut Cpu, op: u8, v: u32, cnt: u32) -> u32 {
    let cnt = cnt & 31;
    if cnt == 0 {
        return v;
    }
    let (res, cf, of) = match op {
        4 | 6 => {
            let r = v << cnt;
            let cf = (v >> (32 - cnt)) & 1 != 0;
            (r, cf, cf ^ (r >> 31 != 0))
        }
        5 => (v >> cnt, (v >> (cnt - 1)) & 1 != 0, v >> 31 != 0),
        7 => {
            let sv = v as i32;
            ((sv >> cnt) as u32, (sv >> (cnt - 1)) & 1 != 0, false)
        }
        _ => return c.shift(op as u32, v, cnt, 4),
    };
    c.set_szp(res, 4);
    c.setf(CF, cf);
    c.setf(OF, of);
    res
}

/// Run a decoded form: what `step` does for the same bytes.
#[inline(always)]
fn exec_fast(c: &mut Cpu, m: &mut Mem, f: Fast, va: u32, next: u32) -> Flow {
    match f {
        Fast::Slow => return step(c, m, va),
        Fast::Mov { reg, rm, load } => {
            if load {
                let v = rm.rd(c, m);
                c.r[reg as usize] = v;
            } else {
                let v = c.r[reg as usize];
                match rm {
                    Rm::Reg(r) => c.r[r as usize] = v,
                    Rm::Mem(e) => {
                        let a = e.at(c);
                        m.w32(a, v);
                    }
                }
            }
        }
        Fast::Alu { g, reg, rm, to_reg } => {
            let (a, b) = if to_reg { (c.r[reg as usize], rm.rd(c, m)) } else { (rm.rd(c, m), c.r[reg as usize]) };
            if g == 7 {
                c.sub(a, b, 4);
            } else {
                let v = c.alu(g as u32, a, b, 4);
                if to_reg {
                    c.r[reg as usize] = v;
                } else {
                    match rm {
                        Rm::Reg(r) => c.r[r as usize] = v,
                        Rm::Mem(e) => {
                            let ad = e.at(c);
                            m.w32(ad, v);
                        }
                    }
                }
            }
        }
        Fast::AluImm { g, rm, imm } => {
            let a = rm.rd(c, m);
            if g == 7 {
                c.sub(a, imm, 4);
            } else {
                let v = c.alu(g as u32, a, imm, 4);
                match rm {
                    Rm::Reg(r) => c.r[r as usize] = v,
                    Rm::Mem(e) => {
                        let ad = e.at(c);
                        m.w32(ad, v);
                    }
                }
            }
        }
        Fast::Test { reg, rm } => {
            let v = rm.rd(c, m) & c.r[reg as usize];
            c.logic(v, 4);
        }
        Fast::Lea { reg, ea } => c.r[reg as usize] = ea.at(c),
        Fast::MovImm { reg, imm } => c.r[reg as usize] = imm,
        Fast::IncDec { reg, inc } => {
            let a = c.r[reg as usize];
            c.r[reg as usize] = if inc { c.inc(a, 4) } else { c.dec(a, 4) };
        }
        Fast::Push { reg } => {
            let v = c.r[reg as usize];
            c.push32(m, v);
        }
        Fast::Pop { reg } => {
            let v = c.pop32(m);
            c.r[reg as usize] = v;
        }
        Fast::PushImm { imm } => c.push32(m, imm),
        Fast::Movx { reg, rm, sz, signed } => {
            let src = rm.rd_sz(c, m, sz);
            c.r[reg as usize] = match (signed, sz) {
                (true, 1) => src as u8 as i8 as i32 as u32,
                (true, _) => src as u16 as i16 as i32 as u32,
                _ => src,
            };
        }
        Fast::Jcc { cc, target } => return if c.cond(cc as u32) { Flow::Jump(target) } else { Flow::Next(next) },
        Fast::Jmp { target } => return Flow::Jump(target),
        Fast::Call { target } => {
            c.push32(m, next);
            return Flow::Call(target, next, va);
        }
        Fast::Ret { n } => return Flow::Ret(n),
        Fast::MovS { sz, reg, rm, load } => {
            if load {
                let v = rm.rd_sz(c, m, sz);
                sreg(c, reg as usize, sz as usize, v);
            } else {
                let v = greg(c, reg as usize, sz as usize);
                rm.wr_sz(c, m, sz, v);
            }
        }
        Fast::AluS { sz, g, reg, rm, to_reg } => {
            let s = sz as usize;
            let (a, b) = if to_reg {
                (greg(c, reg as usize, s), rm.rd_sz(c, m, sz))
            } else {
                (rm.rd_sz(c, m, sz), greg(c, reg as usize, s))
            };
            if g == 7 {
                c.sub(a, b, s);
            } else {
                let v = c.alu(g as u32, a, b, s);
                if to_reg {
                    sreg(c, reg as usize, s, v);
                } else {
                    rm.wr_sz(c, m, sz, v);
                }
            }
        }
        Fast::AluImmS { sz, g, rm, imm } => {
            let a = rm.rd_sz(c, m, sz);
            if g == 7 {
                c.sub(a, imm, sz as usize);
            } else {
                let v = c.alu(g as u32, a, imm, sz as usize);
                rm.wr_sz(c, m, sz, v);
            }
        }
        Fast::TestS { sz, reg, rm } => {
            let v = rm.rd_sz(c, m, sz) & greg(c, reg as usize, sz as usize);
            c.logic(v, sz as usize);
        }
        Fast::MovRmImm { sz, rm, imm } => rm.wr_sz(c, m, sz, imm),
        Fast::Shift { sz, op, rm, cnt, cl } => {
            let v = rm.rd_sz(c, m, sz);
            let n = if cl { c.r[1] & 0xff } else { cnt as u32 };
            let v = if sz == 4 { shift32(c, op, v, n) } else { c.shift(op as u32, v, n, sz as usize) };
            rm.wr_sz(c, m, sz, v);
        }
        Fast::IncDecRm { sz, rm, inc } => {
            let a = rm.rd_sz(c, m, sz);
            let v = if inc { c.inc(a, sz as usize) } else { c.dec(a, sz as usize) };
            rm.wr_sz(c, m, sz, v);
        }
        Fast::Imul { sz, reg, rm } => {
            let a = greg(c, reg as usize, sz as usize);
            let b = rm.rd_sz(c, m, sz);
            let v = c.imul(a, b);
            sreg(c, reg as usize, sz as usize, v);
        }
        Fast::Cwd { sz } => c.cwd(sz as usize),
    }
    Flow::Next(next)
}

const NONE: u32 = u32::MAX;

/// One decoded instruction. `succ` and `taken` remember the entries last
/// reached by falling through and by branching, call or ret; a link is used
/// only when that entry's address is the one wanted.
#[derive(Clone, Copy)]
struct Entry {
    f: Fast,
    va: u32,
    next: u32,
    succ: u32,
    taken: u32,
    /// A function a probe watches starts here.
    probe: bool,
}

/// Decoded forms by address, for the foreign modules' code.
#[derive(Default)]
pub struct Cache {
    map: std::collections::HashMap<u32, u32, std::hash::BuildHasherDefault<PcHash>>,
    ents: Vec<Entry>,
    probes: std::collections::HashSet<u32, std::hash::BuildHasherDefault<PcHash>>,
}

impl Cache {
    fn at(&mut self, m: &Mem, pc: u32) -> u32 {
        if let Some(&i) = self.map.get(&pc) {
            return i;
        }
        let (f, next) = decode_fast(m, pc);
        let i = self.ents.len() as u32;
        let probe = self.probes.contains(&pc);
        self.ents.push(Entry { f, va: pc, next, succ: NONE, taken: NONE, probe });
        self.map.insert(pc, i);
        i
    }

    /// Watch calls to these addresses (`Probe`).
    pub fn watch(&mut self, pcs: &[u32]) {
        for &pc in pcs {
            self.probes.insert(pc);
            if let Some(&i) = self.map.get(&pc) {
                self.ents[i as usize].probe = true;
            }
        }
    }

    #[inline(always)]
    fn linked(&self, link: u32, pc: u32) -> bool {
        link != NONE && self.ents[link as usize].va == pc
    }

    #[inline(always)]
    fn follow_succ(&mut self, m: &Mem, from: u32, pc: u32) -> u32 {
        let l = self.ents[from as usize].succ;
        if self.linked(l, pc) {
            return l;
        }
        let i = self.at(m, pc);
        self.ents[from as usize].succ = i;
        i
    }

    #[inline(always)]
    fn follow_taken(&mut self, m: &Mem, from: u32, pc: u32) -> u32 {
        let l = self.ents[from as usize].taken;
        if self.linked(l, pc) {
            return l;
        }
        let i = self.at(m, pc);
        self.ents[from as usize].taken = i;
        i
    }
}

/// Addresses are their own hash, spread a little.
#[derive(Default)]
pub struct PcHash(u64);

impl std::hash::Hasher for PcHash {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("PcHash hashes u32 addresses only")
    }
    fn write_u32(&mut self, v: u32) {
        self.0 = (v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// What an instruction leaves to the loop.
enum Flow {
    Next(u32),
    /// A taken branch or a jump, direct or indirect.
    Jump(u32),
    /// A call: the return address is pushed already. (target, return, call)
    Call(u32, u32, u32),
    /// `ret n`, not yet popped.
    Ret(u32),
    Trap(String),
}

/// One instruction being decoded, and its operand.
struct D {
    p: u32,
    opsz: usize,
    rep: bool,
    repne: bool,
    seg: Option<u32>,
    mem: bool,
    reg: usize,
    rm: usize,
    modrm: u8,
    ea: u32,
}

impl D {
    fn b(&mut self, m: &Mem) -> u8 {
        let v = m.r8(self.p);
        self.p += 1;
        v
    }
    fn imm8(&mut self, m: &Mem) -> u32 {
        self.b(m) as u32
    }
    fn simm8(&mut self, m: &Mem) -> u32 {
        self.b(m) as i8 as i32 as u32
    }
    fn imm16(&mut self, m: &Mem) -> u32 {
        let v = m.r16(self.p) as u32;
        self.p += 2;
        v
    }
    fn imm32(&mut self, m: &Mem) -> u32 {
        let v = m.r32(self.p);
        self.p += 4;
        v
    }
    fn immz(&mut self, m: &Mem) -> u32 {
        if self.opsz == 2 {
            self.imm16(m)
        } else {
            self.imm32(m)
        }
    }
    fn rel32(&mut self, m: &Mem) -> u32 {
        let d = self.imm32(m);
        self.p.wrapping_add(d)
    }

    /// The ModRM operand, its address computed from the registers as they
    /// are now, as the translator's `let ea = ...;` first line does.
    fn modrm(&mut self, c: &Cpu, m: &Mem) {
        let b = self.b(m);
        let md = b >> 6;
        self.reg = ((b >> 3) & 7) as usize;
        self.rm = (b & 7) as usize;
        self.modrm = b;
        if md == 3 {
            self.mem = false;
            return;
        }
        self.mem = true;
        let mut ea: u32;
        if self.rm == 4 {
            let sib = self.b(m);
            let (scale, idx, base) = (sib >> 6, ((sib >> 3) & 7) as usize, (sib & 7) as usize);
            if base == 5 && md == 0 {
                ea = self.imm32(m);
            } else {
                ea = c.r[base];
            }
            if idx != 4 {
                ea = ea.wrapping_add(c.r[idx] << scale);
            }
        } else if self.rm == 5 && md == 0 {
            ea = self.imm32(m);
        } else {
            ea = c.r[self.rm];
        }
        if md == 1 {
            ea = ea.wrapping_add(self.simm8(m));
        } else if md == 2 {
            ea = ea.wrapping_add(self.imm32(m));
        }
        if let Some(s) = self.seg {
            ea = ea.wrapping_add(s);
        }
        self.ea = ea;
    }

    fn rd(&self, c: &Cpu, m: &Mem, sz: usize) -> u32 {
        if self.mem {
            match sz {
                1 => m.r8(self.ea) as u32,
                2 => m.r16(self.ea) as u32,
                _ => m.r32(self.ea),
            }
        } else {
            greg(c, self.rm, sz)
        }
    }

    fn wr(&self, c: &mut Cpu, m: &mut Mem, sz: usize, v: u32) {
        if self.mem {
            match sz {
                1 => m.w8(self.ea, v as u8),
                2 => m.w16(self.ea, v as u16),
                _ => m.w32(self.ea, v),
            }
        } else {
            sreg(c, self.rm, sz, v);
        }
    }
}

fn greg(c: &Cpu, r: usize, sz: usize) -> u32 {
    if sz == 4 {
        c.r[r]
    } else {
        c.getreg(r, sz)
    }
}

fn sreg(c: &mut Cpu, r: usize, sz: usize, v: u32) {
    if sz == 4 {
        c.r[r] = v;
    } else {
        c.setreg(r, sz, v);
    }
}

fn unsupported(what: String) -> Flow {
    Flow::Trap(what)
}

/// Decode and run the instruction at `va`.
fn step(c: &mut Cpu, m: &mut Mem, va: u32) -> Flow {
    let mut d = D { p: va, opsz: 4, rep: false, repne: false, seg: None, mem: false, reg: 0, rm: 0, modrm: 0, ea: 0 };
    loop {
        match m.r8(d.p) {
            0x66 => d.opsz = 2,
            0xF2 => d.repne = true,
            0xF3 => d.rep = true,
            0x64 => d.seg = Some(c.fs_base),
            0x65 => d.seg = Some(c.gs_base),
            0x67 | 0xF0 | 0x2E | 0x36 | 0x3E | 0x26 => {}
            _ => break,
        }
        d.p += 1;
        if d.p - va > 14 {
            return unsupported("prefix run".into());
        }
    }
    let op = d.b(m);
    if op == 0x0F {
        let o = d.b(m);
        return step_0f(c, m, d, o);
    }
    let sz = d.opsz;
    if op < 0x40 && (op & 7) <= 5 && !matches!(op, 0x26 | 0x2E | 0x36 | 0x3E) {
        let (g, form) = ((op >> 3) as u32, op & 7);
        let (a, b, s, to_reg);
        if form <= 3 {
            d.modrm(c, m);
            s = if form == 0 || form == 2 { 1 } else { sz };
            if form <= 1 {
                a = d.rd(c, m, s);
                b = greg(c, d.reg, s);
                to_reg = None;
            } else {
                a = greg(c, d.reg, s);
                b = d.rd(c, m, s);
                to_reg = Some(d.reg);
            }
        } else {
            s = if form == 4 { 1 } else { sz };
            let v = if form == 4 { d.imm8(m) } else { d.immz(m) };
            a = greg(c, 0, s);
            b = v;
            to_reg = Some(0);
        }
        if g == 7 {
            c.sub(a, b, s);
        } else {
            let v = c.alu(g, a, b, s);
            match to_reg {
                Some(r) => sreg(c, r, s, v),
                None => d.wr(c, m, s, v),
            }
        }
        return Flow::Next(d.p);
    }
    match op {
        0x40..=0x4F => {
            let r = (op & 7) as usize;
            let a = greg(c, r, sz);
            let v = if op < 0x48 { c.inc(a, sz) } else { c.dec(a, sz) };
            sreg(c, r, sz, v);
        }
        0x50..=0x57 => {
            let v = c.r[(op - 0x50) as usize];
            c.push32(m, v);
        }
        0x58..=0x5F => {
            let v = c.pop32(m);
            c.r[(op - 0x58) as usize] = v;
        }
        0x68 => {
            let v = d.imm32(m);
            c.push32(m, v);
        }
        0x6A => {
            let v = d.simm8(m);
            c.push32(m, v);
        }
        0x69 | 0x6B => {
            d.modrm(c, m);
            let b = if op == 0x6B {
                d.simm8(m)
            } else if sz == 2 {
                d.imm16(m) as u16 as i16 as i32 as u32
            } else {
                d.imm32(m)
            };
            let a = d.rd(c, m, sz);
            let v = c.imul(a, b);
            sreg(c, d.reg, sz, v);
        }
        0x70..=0x7F => {
            let t = d.simm8(m);
            let t = d.p.wrapping_add(t);
            return if c.cond((op - 0x70) as u32) { Flow::Jump(t) } else { Flow::Next(d.p) };
        }
        0x80 | 0x81 | 0x83 => {
            d.modrm(c, m);
            let s = if op == 0x80 { 1 } else { sz };
            let b = match op {
                0x80 => d.imm8(m),
                0x81 => d.immz(m),
                _ => d.simm8(m),
            };
            let a = d.rd(c, m, s);
            if d.reg == 7 {
                c.sub(a, b, s);
            } else {
                let v = c.alu(d.reg as u32, a, b, s);
                d.wr(c, m, s, v);
            }
        }
        0x84 | 0x85 => {
            d.modrm(c, m);
            let s = if op == 0x84 { 1 } else { sz };
            let v = d.rd(c, m, s) & greg(c, d.reg, s);
            c.logic(v, s);
        }
        0x86 | 0x87 => {
            d.modrm(c, m);
            let s = if op == 0x86 { 1 } else { sz };
            let a = d.rd(c, m, s);
            let b = greg(c, d.reg, s);
            d.wr(c, m, s, b);
            sreg(c, d.reg, s, a);
        }
        0x88 | 0x89 => {
            d.modrm(c, m);
            let s = if op == 0x88 { 1 } else { sz };
            let v = greg(c, d.reg, s);
            d.wr(c, m, s, v);
        }
        0x8A | 0x8B => {
            d.modrm(c, m);
            let s = if op == 0x8A { 1 } else { sz };
            let v = d.rd(c, m, s);
            sreg(c, d.reg, s, v);
        }
        0x8D => {
            d.modrm(c, m);
            let v = if d.mem { d.ea } else { 0 };
            sreg(c, d.reg, sz, v);
        }
        0x8C => {
            d.modrm(c, m);
            d.wr(c, m, 2, SEGSEL[d.reg]);
        }
        0x8E => {
            d.modrm(c, m);
            if d.mem {
                let _ = m.r16(d.ea);
            }
        }
        0x8F => {
            d.modrm(c, m);
            let v = c.pop32(m);
            d.wr(c, m, sz, v);
        }
        0x90 | 0x9B => {}
        0x91..=0x97 => c.r.swap(0, (op - 0x90) as usize),
        0x98 => c.cbw(sz),
        0x99 => c.cwd(sz),
        0xA0..=0xA3 => {
            let mut ea = d.imm32(m);
            if let Some(s) = d.seg {
                ea = ea.wrapping_add(s);
            }
            match op {
                0xA0 => sreg(c, 0, 1, m.r8(ea) as u32),
                0xA1 => {
                    let v = if sz == 2 { m.r16(ea) as u32 } else { m.r32(ea) };
                    sreg(c, 0, sz, v);
                }
                0xA2 => m.w8(ea, c.r[0] as u8),
                _ => {
                    if sz == 2 {
                        m.w16(ea, c.r[0] as u16);
                    } else {
                        m.w32(ea, c.r[0]);
                    }
                }
            }
        }
        0xA8 | 0xA9 => {
            let s = if op == 0xA8 { 1 } else { sz };
            let v = if op == 0xA8 { d.imm8(m) } else { d.immz(m) };
            let v = greg(c, 0, s) & v;
            c.logic(v, s);
        }
        0xA4..=0xAF => {
            let s = if op % 2 == 0 { 1 } else { sz };
            let anyrep = d.rep || d.repne;
            match op {
                0xA4 | 0xA5 => c.movs(m, s, anyrep),
                0xAA | 0xAB => c.stos(m, s, anyrep),
                0xAC | 0xAD => c.lods(m, s, anyrep),
                0xAE | 0xAF => c.scas(m, s, d.rep, d.repne),
                _ => c.cmps(m, s, d.rep, d.repne),
            }
        }
        0xB0..=0xB7 => {
            let v = d.imm8(m);
            sreg(c, (op - 0xB0) as usize, 1, v);
        }
        0xB8..=0xBF => {
            let v = d.immz(m);
            sreg(c, (op - 0xB8) as usize, sz, v);
        }
        0xC0 | 0xC1 | 0xD0..=0xD3 => {
            d.modrm(c, m);
            let s = if matches!(op, 0xC0 | 0xD0 | 0xD2) { 1 } else { sz };
            let v = d.rd(c, m, s);
            let cnt = match op {
                0xC0 | 0xC1 => d.imm8(m),
                0xD0 | 0xD1 => 1,
                _ => c.r[1] & 0xff,
            };
            let v = c.shift(d.reg as u32, v, cnt, s);
            d.wr(c, m, s, v);
        }
        0xC2 => return Flow::Ret(d.imm16(m)),
        0xC3 => return Flow::Ret(0),
        0xC6 | 0xC7 => {
            d.modrm(c, m);
            let s = if op == 0xC6 { 1 } else { sz };
            let v = if op == 0xC6 { d.imm8(m) } else { d.immz(m) };
            d.wr(c, m, s, v);
        }
        0xC9 => {
            c.r[4] = c.r[5];
            c.r[5] = c.pop32(m);
        }
        0xCC => return unsupported("int3".into()),
        0xE8 => {
            let t = d.rel32(m);
            c.push32(m, d.p);
            return if t == d.p { Flow::Next(d.p) } else { Flow::Call(t, d.p, va) };
        }
        0xE9 => return Flow::Jump(d.rel32(m)),
        0xEB => {
            let t = d.simm8(m);
            return Flow::Jump(d.p.wrapping_add(t));
        }
        0xE3 => {
            let t = d.simm8(m);
            let t = d.p.wrapping_add(t);
            let cc = if sz == 2 { (c.r[1] & 0xffff) == 0 } else { c.r[1] == 0 };
            return if cc { Flow::Jump(t) } else { Flow::Next(d.p) };
        }
        0xE0..=0xE2 => {
            let t = d.simm8(m);
            let t = d.p.wrapping_add(t);
            c.r[1] = c.r[1].wrapping_sub(1);
            let cc = match op {
                0xE2 => c.r[1] != 0,
                0xE1 => c.r[1] != 0 && c.flag(ZF),
                _ => c.r[1] != 0 && !c.flag(ZF),
            };
            return if cc { Flow::Jump(t) } else { Flow::Next(d.p) };
        }
        0xF6 | 0xF7 => {
            d.modrm(c, m);
            let s = if op == 0xF6 { 1 } else { sz };
            let a = d.rd(c, m, s);
            match d.reg {
                0 | 1 => {
                    let v = if op == 0xF6 { d.imm8(m) } else { d.immz(m) };
                    c.logic(a & v, s);
                }
                2 => d.wr(c, m, s, !a),
                3 => {
                    let v = c.neg(a, s);
                    d.wr(c, m, s, v);
                }
                4 => c.mul1(a, s),
                5 => c.imul1(a, s),
                6 => {
                    if !c.div1(a, s) {
                        return Flow::Trap("div0".into());
                    }
                }
                _ => {
                    if !c.idiv1(a, s) {
                        return Flow::Trap("idiv0".into());
                    }
                }
            }
        }
        0xF5 => {
            let f = c.flag(CF);
            c.setf(CF, !f);
        }
        0xF8 | 0xF9 => c.setf(CF, op == 0xF9),
        0xFC | 0xFD => c.setf(DF, op == 0xFD),
        0xFE => {
            d.modrm(c, m);
            let a = d.rd(c, m, 1);
            let v = if d.reg == 0 { c.inc(a, 1) } else { c.dec(a, 1) };
            d.wr(c, m, 1, v);
        }
        0xFF => {
            d.modrm(c, m);
            match d.reg {
                0 | 1 => {
                    let a = d.rd(c, m, sz);
                    let v = if d.reg == 0 { c.inc(a, sz) } else { c.dec(a, sz) };
                    d.wr(c, m, sz, v);
                }
                2 | 3 => {
                    let t = d.rd(c, m, sz);
                    c.push32(m, d.p);
                    return Flow::Call(t, d.p, va);
                }
                4 | 5 => return Flow::Jump(d.rd(c, m, sz)),
                6 => {
                    let v = d.rd(c, m, sz);
                    c.push32(m, v);
                }
                _ => {}
            }
        }
        0xD7 => {
            let mut ea = c.r[3].wrapping_add(c.r[0] & 0xff);
            if let Some(s) = d.seg {
                ea = ea.wrapping_add(s);
            }
            sreg(c, 0, 1, m.r8(ea) as u32);
        }
        0x9C => {
            let v = c.eflags;
            c.push32(m, v);
        }
        0x9D => {
            let v = c.pop32(m);
            c.popf_value(v);
        }
        0x9E => c.sahf(),
        0x9F => c.lahf(),
        0x60 => {
            let sp = c.r[4];
            for r in [0, 1, 2, 3] {
                let v = c.r[r];
                c.push32(m, v);
            }
            c.push32(m, sp);
            for r in [5, 6, 7] {
                let v = c.r[r];
                c.push32(m, v);
            }
        }
        0x61 => {
            c.r[7] = c.pop32(m);
            c.r[6] = c.pop32(m);
            c.r[5] = c.pop32(m);
            c.pop32(m);
            c.r[3] = c.pop32(m);
            c.r[2] = c.pop32(m);
            c.r[1] = c.pop32(m);
            c.r[0] = c.pop32(m);
        }
        0xD8..=0xDF => {
            d.modrm(c, m);
            let ok = if d.mem { c.x87_mem(m, op, d.reg as u8, d.ea) } else { c.x87_reg(op, d.modrm) };
            if !ok {
                return Flow::Trap("x87".into());
            }
        }
        _ => return unsupported(format!("opcode {op:02x}")),
    }
    Flow::Next(d.p)
}

fn step_0f(c: &mut Cpu, m: &mut Mem, mut d: D, o: u8) -> Flow {
    let sz = d.opsz;
    if SSE.contains(&o) {
        return unsupported(format!("sse 0f {o:02x}"));
    }
    match o {
        0x80..=0x8F => {
            let t = if sz == 2 { d.imm16(m) as u16 as i16 as i32 as u32 } else { d.imm32(m) };
            let t = d.p.wrapping_add(t);
            return if c.cond((o - 0x80) as u32) { Flow::Jump(t) } else { Flow::Next(d.p) };
        }
        0x90..=0x9F => {
            d.modrm(c, m);
            let v = c.cond((o - 0x90) as u32) as u32;
            d.wr(c, m, 1, v);
        }
        0x40..=0x4F => {
            d.modrm(c, m);
            let v = d.rd(c, m, sz);
            if c.cond((o - 0x40) as u32) {
                sreg(c, d.reg, sz, v);
            }
        }
        0xB6 | 0xB7 | 0xBE | 0xBF => {
            d.modrm(c, m);
            let src = d.rd(c, m, if matches!(o, 0xB6 | 0xBE) { 1 } else { 2 });
            let v = match o {
                0xBE => src as u8 as i8 as i32 as u32,
                0xBF => src as u16 as i16 as i32 as u32,
                _ => src,
            };
            sreg(c, d.reg, sz, v);
        }
        0xAF => {
            d.modrm(c, m);
            let a = greg(c, d.reg, sz);
            let b = d.rd(c, m, sz);
            let v = c.imul(a, b);
            sreg(c, d.reg, sz, v);
        }
        0xA2 => c.cpuid(),
        0x31 => {
            c.r[0] = 0;
            c.r[2] = 0;
        }
        0xA3 | 0xAB | 0xB3 | 0xBB => {
            d.modrm(c, m);
            let sel = match o {
                0xA3 => 4,
                0xAB => 5,
                0xB3 => 6,
                _ => 7,
            };
            if d.mem {
                let off = greg(c, d.reg, sz);
                c.bt_mem(m, sel, d.ea, off, sz);
            } else {
                let bit = greg(c, d.reg, sz);
                let v = d.rd(c, m, sz);
                let nv = c.bt(sel, v, bit, sz);
                if sel != 4 {
                    d.wr(c, m, sz, nv);
                }
            }
        }
        0xBA => {
            d.modrm(c, m);
            let imm = d.imm8(m);
            let v = d.rd(c, m, sz);
            let nv = c.bt(d.reg as u32, v, imm, sz);
            if matches!(d.reg, 5..=7) {
                d.wr(c, m, sz, nv);
            }
        }
        0xBC | 0xBD => {
            d.modrm(c, m);
            let v = d.rd(c, m, sz);
            let k = if o == 0xBC { c.bsf(v) } else { c.bsr(v) };
            if let Some(k) = k {
                sreg(c, d.reg, sz, k);
            }
        }
        0xA4 | 0xA5 | 0xAC | 0xAD => {
            d.modrm(c, m);
            let cnt = if matches!(o, 0xA4 | 0xAC) { d.imm8(m) } else { c.r[1] & 0xff };
            let dv = d.rd(c, m, sz);
            let s = greg(c, d.reg, sz);
            let v = if matches!(o, 0xA4 | 0xA5) { c.shld(dv, s, cnt, sz) } else { c.shrd(dv, s, cnt, sz) };
            d.wr(c, m, sz, v);
        }
        0xC0 | 0xC1 => {
            d.modrm(c, m);
            let s = if o == 0xC0 { 1 } else { sz };
            let a = d.rd(c, m, s);
            let b = greg(c, d.reg, s);
            let v = c.add(a, b, s);
            sreg(c, d.reg, s, a);
            d.wr(c, m, s, v);
        }
        0xB0 | 0xB1 => {
            d.modrm(c, m);
            let s = if o == 0xB0 { 1 } else { sz };
            let a = d.rd(c, m, s);
            let acc = greg(c, 0, s);
            c.sub(acc, a, s);
            if acc == a {
                let v = greg(c, d.reg, s);
                d.wr(c, m, s, v);
            } else {
                sreg(c, 0, s, a);
            }
        }
        0xC8..=0xCF => {
            let r = (o - 0xC8) as usize;
            c.r[r] = c.r[r].swap_bytes();
        }
        0x1F | 0x18..=0x1E | 0xAE => d.modrm(c, m),
        0x77 => {}
        _ => return unsupported(format!("0f {o:02x}")),
    }
    Flow::Next(d.p)
}

/// A watched function's first instruction is about to run: its return
/// address and arguments are on the stack.
fn probe_enter(g: &mut Guest, c: &Cpu, m: &Mem, va: u32) {
    let Some(mut p) = g.probe.take() else { return };
    let esp = c.r[ESP];
    let mut args = [0u32; 8];
    for (k, a) in args.iter_mut().enumerate() {
        *a = m.r32(esp.wrapping_add(4 + 4 * k as u32));
    }
    if p.enter(va, &args, m) {
        g.watches.push(crate::Watch { va, ret: m.r32(esp), esp: esp.wrapping_add(4), args });
    }
    g.probe = Some(p);
}

/// After a `ret`: if it ends the innermost watched call, tell the probe.
fn probe_exit(g: &mut Guest, c: &mut Cpu, m: &mut Mem) {
    let Some(w) = g.watches.last() else { return };
    if c.ret_to != w.ret || c.r[ESP] < w.esp {
        return;
    }
    let w = g.watches.pop().unwrap();
    let Some(mut p) = g.probe.take() else { return };
    let save = c.clone();
    let eax = c.r[xrt::EAX];
    p.exit(w.va, &w.args, eax, g, c, m);
    *c = save;
    g.probe = Some(p);
}

/// Run the foreign code at `entry`, entered as a call: its return address is
/// on the stack already. Returns when that frame returns, with `ret_to` set
/// as a translated `ret` sets it.
pub fn run(g: &mut Guest, c: &mut Cpu, m: &mut Mem, entry: u32) {
    let top = c.r[ESP];
    let enter = g.pack.enter;
    let mut i = g.icache.at(m, entry);
    loop {
        let e = g.icache.ents[i as usize];
        if e.probe {
            probe_enter(g, c, m, e.va);
        }
        match exec_fast(c, m, e.f, e.va, e.next) {
            Flow::Next(n) => i = g.icache.follow_succ(m, i, n),
            Flow::Jump(t) => {
                if g.icache.linked(e.taken, t) {
                    i = e.taken;
                    continue;
                }
                if g.is_foreign(t) {
                    i = g.icache.follow_taken(m, i, t);
                    continue;
                }
                // A tail transfer: whatever runs there returns for the frame
                // on top of the stack, which may be the one this run began.
                enter(c, m, g, t);
                if c.r[ESP] > top {
                    return;
                }
                let pc = c.ret_to;
                if !g.is_foreign(pc) {
                    xrt::trap("returned into code that is not foreign", pc);
                }
                i = g.icache.at(m, pc);
            }
            Flow::Call(t, ret, at) => {
                if g.icache.linked(e.taken, t) {
                    i = e.taken;
                    continue;
                }
                if g.is_foreign(t) {
                    i = g.icache.follow_taken(m, i, t);
                    continue;
                }
                enter(c, m, g, t);
                xrt::check_ret(c, ret, at);
                i = g.icache.follow_succ(m, i, ret);
            }
            Flow::Ret(n) => {
                c.ret(m, n);
                if !g.watches.is_empty() {
                    probe_exit(g, c, m);
                }
                if c.r[ESP] > top {
                    return;
                }
                let pc = c.ret_to;
                if g.icache.linked(e.taken, pc) {
                    i = e.taken;
                    continue;
                }
                if !g.is_foreign(pc) {
                    xrt::trap("returned into code that is not foreign", pc);
                }
                i = g.icache.follow_taken(m, i, pc);
            }
            Flow::Trap(why) => xrt::trap(&why, e.va),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift32_matches_cpu_shift() {
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..2_000_000 {
            let r = rnd();
            let v = r as u32;
            let cnt = (r >> 32) as u32 & 0xff;
            let op = 4 + ((r >> 40) as u8 & 3);
            let flags = (rnd() as u32 & 0x8d5) | 2;
            let (mut a, mut b) = (Cpu::default(), Cpu::default());
            a.eflags = flags;
            b.eflags = flags;
            let ra = shift32(&mut a, op, v, cnt);
            let rb = b.shift(op as u32, v, cnt, 4);
            assert_eq!((ra, a.eflags), (rb, b.eflags), "op {op} v {v:#x} cnt {cnt}");
        }
    }
}
