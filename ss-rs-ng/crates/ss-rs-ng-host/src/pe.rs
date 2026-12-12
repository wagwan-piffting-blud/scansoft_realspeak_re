//! Mapping a vendor DLL into guest memory as data, as `modules.c`'s
//! `map_image` does: headers, sections, base relocations to the translated
//! base, and the new ImageBase written back. Nothing in the file is run.

use ss_rs_ng_xrt::Mem;

pub struct Image {
    pub size: u32,
    pub entry_rva: u32,
    /// The ImageBase the file was linked for.
    pub pref: u32,
}

fn f16(b: &[u8], o: usize) -> u32 {
    b[o] as u32 | (b[o + 1] as u32) << 8
}

fn f32(b: &[u8], o: usize) -> u32 {
    f16(b, o) | f16(b, o + 2) << 16
}

pub fn map(m: &mut Mem, file: &[u8], base: u32) -> Result<Image, String> {
    if file.len() < 0x40 || f16(file, 0) != 0x5A4D {
        return Err("not an MZ file".into());
    }
    let lfanew = f32(file, 0x3c) as usize;
    if f32(file, lfanew) != 0x0000_4550 {
        return Err("no PE header".into());
    }
    let coff = lfanew + 4;
    let nsec = f16(file, coff + 2) as usize;
    let optsz = f16(file, coff + 16) as usize;
    let opt = coff + 20;
    if f16(file, opt) != 0x10b {
        return Err("not PE32".into());
    }
    let pref = f32(file, opt + 28);
    let size = f32(file, opt + 56);
    let entry_rva = f32(file, opt + 16);
    let reloc_rva = f32(file, opt + 96 + 5 * 8);
    let reloc_sz = f32(file, opt + 96 + 5 * 8 + 4);
    let span = (size + 0xfff) & !0xfff;
    m.zeroed(base, span);
    let hdr = (f32(file, opt + 60) as usize).min(file.len());
    m.write(base, &file[..hdr]);
    let sectab = opt + optsz;
    for i in 0..nsec {
        let s = sectab + i * 40;
        let vsize = f32(file, s + 8);
        let vaddr = f32(file, s + 12);
        let rawsz = f32(file, s + 16);
        let rawptr = f32(file, s + 20);
        let mut n = rawsz.min(vsize);
        if vsize == 0 {
            n = rawsz;
        }
        if (rawptr as u64 + n as u64) <= file.len() as u64 && vaddr as u64 + n as u64 <= size as u64 {
            m.write(base + vaddr, &file[rawptr as usize..(rawptr + n) as usize]);
        }
    }
    let delta = base.wrapping_sub(pref);
    if delta != 0 && reloc_rva != 0 && reloc_sz != 0 {
        let mut p = reloc_rva;
        let end = reloc_rva + reloc_sz;
        while p < end {
            let page = m.r32(base + p);
            let blk = m.r32(base + p + 4);
            if blk < 8 {
                break;
            }
            for k in 0..(blk - 8) / 2 {
                let e = m.r16(base + p + 8 + k * 2);
                if e >> 12 == 3 {
                    let a = base + page + (e & 0xfff) as u32;
                    let v = m.r32(a).wrapping_add(delta);
                    m.w32(a, v);
                }
            }
            p += blk;
        }
    }
    m.w32(base + lfanew as u32 + 52, base);
    Ok(Image { size, entry_rva, pref })
}

/// A data directory of the image mapped at `base`: (VA, size), or None
/// when it is empty.
fn data_dir(m: &Mem, base: u32, k: u32) -> Option<(u32, u32)> {
    let opt = base + m.r32(base + 0x3c) + 24;
    let (rva, size) = (m.r32(opt + 96 + 8 * k), m.r32(opt + 96 + 8 * k + 4));
    (rva != 0 && size != 0).then_some((base + rva, size))
}

fn cstr(m: &Mem, va: u32) -> String {
    let mut s = Vec::new();
    for k in 0..256 {
        let b = m.r8(va + k);
        if b == 0 {
            break;
        }
        s.push(b);
    }
    String::from_utf8_lossy(&s).into_owned()
}

/// The named and the ordinal exports of the image mapped at `base`, as VAs.
pub fn exports(m: &Mem, base: u32) -> (Vec<(String, u32)>, Vec<(u16, u32)>) {
    let (mut named, mut ordinals) = (Vec::new(), Vec::new());
    let Some((dir, _)) = data_dir(m, base, 0) else { return (named, ordinals) };
    let ord_base = m.r32(dir + 16);
    let (nfun, nname) = (m.r32(dir + 20), m.r32(dir + 24));
    let (funs, names, ords) = (base + m.r32(dir + 28), base + m.r32(dir + 32), base + m.r32(dir + 36));
    for k in 0..nfun.min(0x10000) {
        let rva = m.r32(funs + 4 * k);
        if rva != 0 {
            ordinals.push(((ord_base + k) as u16, base + rva));
        }
    }
    for k in 0..nname.min(0x10000) {
        let name = cstr(m, base + m.r32(names + 4 * k));
        let idx = m.r16(ords + 2 * k) as u32;
        let rva = m.r32(funs + 4 * idx);
        if rva != 0 {
            named.push((name, base + rva));
        }
    }
    (named, ordinals)
}

/// One import of a mapped image: its IAT slot, the DLL (lower-case), and
/// the name or, for an import by ordinal, None and the ordinal.
pub struct Import {
    pub slot: u32,
    pub dll: String,
    pub name: Option<String>,
    pub ordinal: u16,
}

pub fn imports(m: &Mem, base: u32) -> Vec<Import> {
    let mut out = Vec::new();
    let Some((dir, size)) = data_dir(m, base, 1) else { return out };
    let mut d = dir;
    while d + 20 <= dir + size.max(20) {
        let (oft, name, ft) = (m.r32(d), m.r32(d + 12), m.r32(d + 16));
        if name == 0 && ft == 0 {
            break;
        }
        let dll = cstr(m, base + name).to_ascii_lowercase();
        let lookup = if oft != 0 { oft } else { ft };
        for k in 0..0x4000 {
            let e = m.r32(base + lookup + 4 * k);
            if e == 0 {
                break;
            }
            let slot = base + ft + 4 * k;
            if e & 0x8000_0000 != 0 {
                out.push(Import { slot, dll: dll.clone(), name: None, ordinal: e as u16 });
            } else {
                out.push(Import { slot, dll: dll.clone(), name: Some(cstr(m, base + e + 2)), ordinal: 0 });
            }
        }
        d += 20;
    }
    out
}
