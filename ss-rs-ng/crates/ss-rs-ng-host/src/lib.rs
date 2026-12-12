//! The host the translated engine runs on: guest memory laid out as the
//! oracle lays it out (`oracle/emu/emu.h`), the vendor DLLs mapped in as data,
//! the system imports, and the `rssoloapi` call sequence of
//! `oracle/emu/rs_oracle.c`. Vendor code runs as translated Rust, except a
//! module the build does not know, which is loaded at run time and run by
//! `interp`.

pub mod fmt;
pub mod heap;
pub mod interp;
pub mod pe;
pub mod sha256;
pub mod shims;
pub mod vfs;

use heap::Heap;
use ss_rs_ng_eng::Pack;
use ss_rs_ng_xrt::{Cpu, Host, Mem, EAX, ESP, THUNK_BASE};

use vfs::{Backend, FindEntry, VFile, Vfs, VIRTUAL_ROOT};

pub const STACK_TOP: u32 = 0xC080_0000;
pub const STACK_SIZE: u32 = 0x0070_0000;
pub const STACK_ESP0: u32 = STACK_TOP - 0x0020_0000;
pub const AUX_BASE: u32 = 0x6000_0000;
pub const TEB_BASE: u32 = 0x7ffd_e000;
pub const PEB_BASE: u32 = 0x7ffd_f000;
pub const MAP_ARENA: u32 = 0x6200_0000;
pub const MAP_ARENA_SIZE: u32 = 0x0d00_0000;
pub const MODULE_BASE0: u32 = 0x1000_0000;
pub const RET_SENTINEL: u32 = 0xdead_beef;
pub const OUTBUF_BYTES: u32 = 8192;
const THUNK_SPAN: u32 = 1024 * 16;
const HBASE: u32 = 0x00a0_0000;
const NHANDLES: usize = 512;
/// Where modules loaded at run time go, above every pack's.
pub const FOREIGN_BASE: u32 = 0x1200_0000;
/// The first host thunk index for an import only a foreign module has;
/// below it are the pack's imports and the output callback.
const FOREIGN_THUNK0: u32 = 512;

/// A module the build did not translate, loaded at run time.
pub struct Foreign {
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub exports: Vec<(String, u32)>,
    pub ordinals: Vec<(u16, u32)>,
}

pub enum Handle {
    Free,
    File(VFile, String),
    Sink,
    Map(String),
    Find(Vec<FindEntry>),
}

pub enum Stream {
    File(VFile),
    Sink,
}

pub struct View {
    pub path: String,
    pub off: u32,
    pub size: u32,
    pub va: u32,
}

/// Everything the oracle's host keeps outside guest memory.
pub struct Guest {
    pub pack: &'static Pack,
    pub heap: Heap,
    pub vfs: Vfs,
    loaded: Vec<bool>,
    shims: Vec<(shims::Shim, u32)>,
    handles: Vec<Handle>,
    pub views: Vec<View>,
    pub map_next: u32,
    pub streams: Vec<Option<Stream>>,
    pub stream_va: Vec<u32>,
    pub lasterr: u32,
    pub var_pctype: u32,
    var_mb_cur_max: u32,
    var_iob: u32,
    pub ctime_buf: u32,
    pub pcm: Vec<u8>,
    pub buf_va: u32,
    pub msgs: Vec<u32>,
    pub foreign: Vec<Foreign>,
    foreign_next: u32,
    /// The interpreter's decoded instructions.
    pub icache: interp::Cache,
    /// Stand-ins for imports only foreign modules have, from FOREIGN_THUNK0.
    extra: Vec<(&'static str, shims::Shim, u32)>,
    /// Pack modules to load as foreign all the same ($SSRSNG_INTERPRET), so
    /// the interpreter can be held to the translation.
    interpret: Vec<String>,
    /// A tracer's hooks on functions of foreign modules.
    pub probe: Option<Box<dyn Probe>>,
    /// Watched calls not yet returned, innermost last.
    pub watches: Vec<Watch>,
}

/// Hooks on functions of foreign (interpreted) modules. A module the pack
/// translated is foreign only when it is listed to be interpreted.
pub trait Probe {
    /// `stem` was just mapped at `base` (linked for `pref`), before its
    /// DllMain: the addresses, as loaded, whose calls to watch.
    fn loaded(&mut self, stem: &str, sha256: &str, base: u32, pref: u32) -> Vec<u32>;
    /// A watched function is entered with these first eight stack arguments.
    /// True watches its return too.
    fn enter(&mut self, _va: u32, _args: &[u32; 8], _m: &Mem) -> bool {
        true
    }
    /// It returned `eax`. Guest functions may be called through `g`; the
    /// registers are put back after.
    fn exit(&mut self, va: u32, args: &[u32; 8], eax: u32, g: &mut Guest, c: &mut Cpu, m: &mut Mem);
}

/// A watched call: where it returns to and the stack pointer after.
pub struct Watch {
    pub va: u32,
    pub ret: u32,
    pub esp: u32,
    pub args: [u32; 8],
}

impl Host for Guest {
    fn import(&mut self, k: u32, c: &mut Cpu, m: &mut Mem) {
        let (f, argb) = if (k as usize) < self.shims.len() {
            self.shims[k as usize]
        } else if k as usize == self.shims.len() {
            (shims::out_cb as shims::Shim, 0)
        } else if let Some(e) = k.checked_sub(FOREIGN_THUNK0).and_then(|i| self.extra.get(i as usize)) {
            (e.1, e.2)
        } else {
            panic!("host thunk {k} was never registered");
        };
        f(self, c, m);
        c.ret(m, argb);
    }

    fn foreign(&mut self, c: &mut Cpu, m: &mut Mem, pc: u32) {
        if !self.is_foreign(pc) {
            ss_rs_ng_xrt::no_code(pc);
        }
        interp::run(self, c, m, pc);
    }

    fn indirect(&mut self, c: &mut Cpu, m: &mut Mem, pc: u32) {
        let enter = self.pack.enter;
        enter(c, m, self, pc);
    }
}

impl Guest {
    fn new(pack: &'static Pack, backend: Backend, heap: Heap) -> Guest {
        let shims = pack.imports.iter().map(|(_, n)| shims::lookup(n)).collect();
        let mut handles = Vec::with_capacity(NHANDLES);
        handles.resize_with(NHANDLES, || Handle::Free);
        Guest {
            pack,
            heap,
            vfs: Vfs::new(backend),
            loaded: vec![false; pack.modules.len()],
            shims,
            handles,
            views: Vec::new(),
            map_next: 0,
            streams: (0..64).map(|_| None).collect(),
            stream_va: vec![0; 64],
            lasterr: 0,
            var_pctype: 0,
            var_mb_cur_max: 0,
            var_iob: 0,
            ctime_buf: 0,
            pcm: Vec::new(),
            buf_va: 0,
            msgs: vec![0; 0x200],
            foreign: Vec::new(),
            foreign_next: FOREIGN_BASE,
            icache: interp::Cache::default(),
            extra: Vec::new(),
            interpret: std::env::var("SSRSNG_INTERPRET")
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
            probe: None,
            watches: Vec::new(),
        }
    }

    pub fn is_foreign(&self, pc: u32) -> bool {
        self.foreign.iter().any(|f| pc >= f.base && pc - f.base < f.size)
    }

    pub fn h_new(&mut self, h: Handle) -> u32 {
        for i in 1..NHANDLES {
            if matches!(self.handles[i], Handle::Free) {
                self.handles[i] = h;
                return HBASE + 4 * i as u32;
            }
        }
        0
    }

    fn slot(h: u32) -> Option<usize> {
        if h < HBASE || h >= HBASE + 4 * NHANDLES as u32 || h & 3 != 0 {
            None
        } else {
            Some(((h - HBASE) / 4) as usize)
        }
    }

    pub fn h_get(&self, h: u32) -> Option<&Handle> {
        Self::slot(h).map(|i| &self.handles[i]).filter(|x| !matches!(x, Handle::Free))
    }

    pub fn h_get_mut(&mut self, h: u32) -> Option<&mut Handle> {
        Self::slot(h).map(|i| &mut self.handles[i]).filter(|x| !matches!(x, Handle::Free))
    }

    pub fn h_close(&mut self, h: u32) {
        if let Some(i) = Self::slot(h) {
            self.handles[i] = Handle::Free;
        }
    }

    pub fn stream_of(&self, va: u32) -> Option<usize> {
        (0..self.streams.len()).find(|&i| self.stream_va[i] == va && self.streams[i].is_some())
    }

    /// `call_nested_args`: a call into the guest from the host, with the CPU
    /// saved around it, as the oracle makes every API call and DllMain.
    pub fn call_nested_args(&mut self, c: &mut Cpu, m: &mut Mem, f: u32, args: &[u32]) -> u32 {
        let save = c.clone();
        if c.r[ESP] == 0 {
            c.r[ESP] = STACK_ESP0;
        }
        c.r[ESP] = c.r[ESP].wrapping_sub(64);
        for &a in args.iter().rev() {
            c.push32(m, a);
        }
        c.push32(m, RET_SENTINEL);
        (self.pack.enter)(c, m, self, f);
        if c.ret_to != RET_SENTINEL {
            panic!("guest call 0x{f:08x} returned to 0x{:08x}", c.ret_to);
        }
        let eax = c.r[EAX];
        *c = save;
        eax
    }

    /// `call_nested` (the `_initterm` form): no argument area, no arguments.
    pub fn call_nested(&mut self, c: &mut Cpu, m: &mut Mem, f: u32) {
        let save = c.clone();
        c.push32(m, RET_SENTINEL);
        (self.pack.enter)(c, m, self, f);
        if c.ret_to != RET_SENTINEL {
            panic!("initterm call 0x{f:08x} returned to 0x{:08x}", c.ret_to);
        }
        *c = save;
    }

    /// `mod_load`: map a module by its file name, load what it imports,
    /// bind its IAT, run its DllMain. Returns its handle, the base it is
    /// mapped at. A module the pack does not have is loaded as foreign.
    pub fn mod_load(&mut self, c: &mut Cpu, m: &mut Mem, name: &str) -> Option<u32> {
        let file_name = name.rsplit(['\\', '/']).next().unwrap_or(name).to_ascii_lowercase();
        let stem = file_name.strip_suffix(".dll").unwrap_or(&file_name).to_string();
        if let Some(f) = self.foreign.iter().find(|f| f.name == stem) {
            return Some(f.base);
        }
        let k = match self.pack.modules.iter().position(|x| x.name == stem) {
            Some(k) if !self.interpret.contains(&stem) => k,
            _ => return self.load_foreign(c, m, name, &stem),
        };
        if self.loaded[k] {
            return Some(self.pack.modules[k].base);
        }
        let md = &self.pack.modules[k];
        let guest_path = format!("{VIRTUAL_ROOT}\\{}", md.file.replace('/', "\\"));
        let file = match self.vfs.read_range(&guest_path, 0, None) {
            Some(f) => f,
            None => {
                eprintln!("[modules] cannot read {}", md.file);
                return None;
            }
        };
        let sum = sha256::hex(&file);
        // A voice's or language's DLL of another build is loaded only by
        // name, so it can run interpreted; the engine's own are linked to the
        // translated code and must be the build it was made from.
        let leaf = ["vf_", "g2p_", "stdpp_", "empp_", "synth_", "xlit_"].iter().any(|p| stem.starts_with(p));
        if sum != md.sha256 && leaf {
            return self.load_foreign(c, m, &guest_path, &stem);
        }
        if sum != md.sha256 {
            panic!(
                "{} is not the file this build was translated from (sha256 {sum}, want {})",
                md.file, md.sha256
            );
        }
        self.loaded[k] = true;
        let img = pe::map(m, &file, md.base).unwrap_or_else(|e| panic!("{}: {e}", md.file));
        for &(_, v) in md.iat {
            if let Some(dep) = self.pack.modules.iter().position(|x| v >= x.base && v < x.base + x.size) {
                if !self.loaded[dep] {
                    let f = self.pack.modules[dep].file;
                    let dep_name = f.rsplit('/').next().unwrap();
                    self.mod_load(c, m, dep_name)?;
                }
            }
        }
        for &(slot, v) in md.iat {
            let mut val = v;
            if (THUNK_BASE..THUNK_BASE + THUNK_SPAN).contains(&v) {
                match self.pack.imports[((v - THUNK_BASE) / 16) as usize].1 {
                    "_pctype" => val = self.var_pctype,
                    "__mb_cur_max" => val = self.var_mb_cur_max,
                    "_iob" => val = self.var_iob,
                    _ => {}
                }
            }
            m.w32(slot, val);
        }
        if img.entry_rva != 0 {
            let ok = self.call_nested_args(c, m, md.base + img.entry_rva, &[md.base, 1, 0]);
            if ok == 0 {
                eprintln!("[modules] DllMain({}) returned FALSE", md.name);
            }
        }
        Some(md.base)
    }

    /// Where a DLL is: `name` itself when it is a path, else a component
    /// folder that holds it.
    fn locate(&self, name: &str) -> Option<String> {
        if name.contains(['\\', '/']) {
            return self.vfs.exists(name).then(|| name.to_string());
        }
        ["common", "pp", "g2p", "voicefont", "synthesizer", "xlit", "conv", "data"]
            .iter()
            .map(|d| format!("{VIRTUAL_ROOT}\\components\\{d}\\{name}"))
            .find(|p| self.vfs.exists(p))
    }

    /// A module the build did not translate: mapped above the pack's, its
    /// imports bound to the pack's exports, other foreign modules, or host
    /// stand-ins, and its code run by `interp`. Refused, with the reason on
    /// standard error, when it imports something there is no stand-in for:
    /// running on with a missing import would only render wrong audio.
    fn load_foreign(&mut self, c: &mut Cpu, m: &mut Mem, name: &str, stem: &str) -> Option<u32> {
        let path = match self.locate(name) {
            Some(p) => p,
            None => {
                eprintln!("[modules] {name}: not found");
                return None;
            }
        };
        let file = self.vfs.read_range(&path, 0, None)?;
        let base = self.foreign_next;
        let img = match pe::map(m, &file, base) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("[modules] {name}: {e}");
                return None;
            }
        };
        self.foreign_next = (base + img.size + 0xffff) & !0xffff;
        if let Some(mut p) = self.probe.take() {
            let pcs = p.loaded(stem, &sha256::hex(&file), base, img.pref);
            self.icache.watch(&pcs);
            self.probe = Some(p);
        }
        let (exports, ordinals) = pe::exports(m, base);
        self.foreign.push(Foreign { name: stem.to_string(), base, size: img.size, exports, ordinals });
        for imp in pe::imports(m, base) {
            match self.bind(c, m, &imp) {
                Ok(v) => m.w32(imp.slot, v),
                Err(e) => {
                    eprintln!("[modules] {stem}: {e}");
                    return None;
                }
            }
        }
        if img.entry_rva != 0 {
            let ok = self.call_nested_args(c, m, base + img.entry_rva, &[base, 1, 0]);
            if ok == 0 {
                eprintln!("[modules] DllMain({stem}) returned FALSE");
            }
        }
        Some(base)
    }

    /// The value for one import slot of a foreign module.
    fn bind(&mut self, c: &mut Cpu, m: &mut Mem, imp: &pe::Import) -> Result<u32, String> {
        let dstem = imp.dll.strip_suffix(".dll").unwrap_or(&imp.dll).to_string();
        let what = || imp.name.clone().unwrap_or_else(|| format!("#{}", imp.ordinal));
        let guest = self.pack.modules.iter().any(|x| x.name == dstem)
            || self.foreign.iter().any(|f| f.name == dstem)
            || self.locate(&imp.dll).is_some();
        if guest {
            let h = self.mod_load(c, m, &imp.dll).ok_or_else(|| format!("cannot load {}", imp.dll))?;
            return self
                .export_of(h, imp.name.as_deref(), imp.ordinal)
                .ok_or_else(|| format!("{} has no export {}", imp.dll, what()));
        }
        let name = imp.name.as_deref().ok_or_else(|| format!("imports {}!{} by ordinal", imp.dll, what()))?;
        match name {
            "_pctype" => return Ok(self.var_pctype),
            "__mb_cur_max" => return Ok(self.var_mb_cur_max),
            "_iob" => return Ok(self.var_iob),
            _ => {}
        }
        if let Some(k) = self.pack.imports.iter().position(|e| e.1 == name) {
            return Ok(THUNK_BASE + 16 * k as u32);
        }
        if let Some(i) = self.extra.iter().position(|e| e.0 == name) {
            return Ok(THUNK_BASE + 16 * (FOREIGN_THUNK0 + i as u32));
        }
        let (f, argb) = shims::known(name)
            .ok_or_else(|| format!("imports {}!{name}, which ss-rs-ng has no stand-in for", imp.dll))?;
        self.extra.push((Box::leak(name.to_string().into_boxed_str()), f, argb));
        Ok(THUNK_BASE + 16 * (FOREIGN_THUNK0 + self.extra.len() as u32 - 1))
    }

    /// The address `name` (or, without one, `ordinal`) has in the module
    /// whose handle is `h`.
    pub fn export_of(&self, h: u32, name: Option<&str>, ordinal: u16) -> Option<u32> {
        if let Some(md) = self.pack.modules.iter().find(|x| x.base == h && !self.interpret.iter().any(|n| n == x.name)) {
            return match name {
                Some(n) => md.exports.iter().find(|e| e.0 == n).map(|e| e.1),
                None => md.ordinals.iter().find(|o| o.0 == ordinal).map(|o| o.1),
            };
        }
        let f = self.foreign.iter().find(|f| f.base == h)?;
        match name {
            Some(n) => f.exports.iter().find(|e| e.0 == n).map(|e| e.1),
            None => f.ordinals.iter().find(|o| o.0 == ordinal).map(|o| o.1),
        }
    }

    fn gstrdup(&mut self, m: &mut Mem, s: &[u8]) -> u32 {
        let va = self.heap.alloc(m, s.len() as u32 + 1, true);
        let mut b = s.to_vec();
        b.push(0);
        m.write(va, &b);
        va
    }
}

/// The C locale `_ctype` table and the data imports, as `build_data_vars`.
fn build_data_vars(g: &mut Guest, m: &mut Mem) {
    let tab = g.heap.alloc(m, 2 * 257 + 16, true);
    for ch in 0..256u32 {
        let mut f: u16 = 0;
        if ch < 0x80 {
            let b = ch as u8;
            if b.is_ascii_uppercase() {
                f |= 0x101;
            }
            if b.is_ascii_lowercase() {
                f |= 0x102;
            }
            if b.is_ascii_digit() {
                f |= 0x4;
            }
            if b == b' ' || (9..=13).contains(&b) {
                f |= 0x8;
            }
            if b.is_ascii_punctuation() {
                f |= 0x10;
            }
            if b < 0x20 || b == 0x7f {
                f |= 0x20;
            }
            if b == b' ' {
                f |= 0x40;
            }
            if b.is_ascii_hexdigit() {
                f |= 0x80;
            }
        }
        if ch == 9 {
            f |= 0x40;
        }
        m.w16(tab + 2 + 2 * ch, f);
    }
    g.var_pctype = g.heap.alloc(m, 4, true);
    m.w32(g.var_pctype, tab + 2);
    g.var_mb_cur_max = g.heap.alloc(m, 4, true);
    m.w32(g.var_mb_cur_max, 1);
    g.var_iob = g.heap.alloc(m, 0x60, true);
}

/// Parameters for one rendering, as `rs_oracle.exe`'s command line.
pub struct Request<'a> {
    /// As the language's header names it: `American English`, `Spanish`, …
    pub language: &'a str,
    pub voice: &'a str,
    pub text: &'a [u8],
    pub product: &'a str,
    pub khz: u32,
    pub extra: &'a [(u32, u16)],
}

pub struct Output {
    pub pcm: Vec<u8>,
    pub rate: u32,
    pub msgs: Vec<(u32, u32)>,
}

/// A running engine: one `rssoloapi` instance, opened as `rs_oracle.exe`
/// opens it, then any number of utterances. Deep guest recursion is Rust
/// recursion, so open and use it on a thread with a large stack
/// ([`ENGINE_STACK`]).
pub struct Engine {
    m: Mem,
    c: Cpu,
    g: Guest,
    h: (u32, u32),
    set_text: u32,
    process: u32,
    pub rate: u32,
}

pub const ENGINE_STACK: usize = 512 << 20;

impl Engine {
    pub fn open(pack: &'static Pack, backend: Backend, req: &Request) -> Result<Engine, String> {
        Engine::open_with(pack, backend, req, &[], None)
    }

    /// `open`, with pack modules to interpret all the same and a probe on
    /// functions of interpreted modules (a tracer's).
    pub fn open_with(
        pack: &'static Pack,
        backend: Backend,
        req: &Request,
        interpret: &[String],
        probe: Option<Box<dyn Probe>>,
    ) -> Result<Engine, String> {
        let mut m = Mem::new();
        let mut c = Cpu::default();
        // win32_init
        let heap = Heap::init(&mut m);
        let mut g = Guest::new(pack, backend, heap);
        g.interpret.extend(interpret.iter().map(|s| s.to_ascii_lowercase()));
        g.probe = probe;
        m.zeroed(AUX_BASE, 0x1000);
        // mod_env_init
        m.zeroed(STACK_TOP - STACK_SIZE, STACK_SIZE);
        m.zeroed(THUNK_BASE, THUNK_SPAN);
        m.zeroed(TEB_BASE, 0x1000);
        m.zeroed(PEB_BASE, 0x1000);
        m.w32(TEB_BASE, 0xffff_ffff);
        m.w32(TEB_BASE + 0x04, STACK_TOP);
        m.w32(TEB_BASE + 0x08, STACK_TOP - STACK_SIZE);
        m.w32(TEB_BASE + 0x18, TEB_BASE);
        m.w32(TEB_BASE + 0x20, 0x1000);
        m.w32(TEB_BASE + 0x24, 0x2000);
        m.w32(TEB_BASE + 0x30, PEB_BASE);
        m.w32(PEB_BASE + 0x08, MODULE_BASE0);
        c.fs_base = TEB_BASE;
        c.r[ESP] = STACK_ESP0;
        build_data_vars(&mut g, &mut m);

        let api = format!("{VIRTUAL_ROOT}\\components\\common\\rssoloapi.dll");
        let k = pack.modules.iter().position(|x| x.name == "rssoloapi").ok_or("the pack has no rssoloapi")?;
        // An engine of a build nothing was translated from runs wholly in the
        // interpreter: none of its modules can be linked to translated code.
        let api_sum = g.vfs.read_range(&api, 0, None).map(|f| sha256::hex(&f));
        if api_sum.as_deref() != Some(pack.modules[k].sha256) {
            g.interpret = pack.modules.iter().map(|x| x.name.to_string()).collect();
        }
        let h = g.mod_load(&mut c, &mut m, &api).ok_or("cannot load rssoloapi.dll")?;
        let names = [
            "ssft_ttsInitialize",
            "ssft_ttsOpen",
            "ssft_ttsSetParamList",
            "ssft_ttsSetOutDevice",
            "ssft_ttsSetText",
            "ssft_ttsProcess",
        ];
        let mut ex = [0u32; 6];
        for (slot, n) in ex.iter_mut().zip(names) {
            *slot = g.export_of(h, Some(n), 0).ok_or(format!("rssoloapi.dll has no export {n}"))?;
        }
        let [init, open, set_params, set_out, set_text, process] = ex;

        let hcls = g.heap.alloc(&mut m, 8, true);
        let hinst = g.heap.alloc(&mut m, 8, true);
        let sp = g.gstrdup(&mut m, VIRTUAL_ROOT.as_bytes());
        let mut r = g.call_nested_args(&mut c, &mut m, init, &[sp, hcls]);
        if r != 0 {
            // The 2005 NextUp build looks for `<path>\speech` itself.
            let parent = &VIRTUAL_ROOT[..VIRTUAL_ROOT.rfind('\\').unwrap_or(0)];
            let pp = g.gstrdup(&mut m, parent.as_bytes());
            r = g.call_nested_args(&mut c, &mut m, init, &[pp, hcls]);
        }
        if r != 0 {
            return Err(format!("ssft_ttsInitialize -> {r:08x}"));
        }
        let prod = g.gstrdup(&mut m, req.product.as_bytes());
        let (c0, c1) = (m.r32(hcls), m.r32(hcls + 4));
        let r = g.call_nested_args(&mut c, &mut m, open, &[c0, c1, prod, hinst, 0]);
        if r != 0 {
            return Err(format!("ssft_ttsOpen -> {r:08x}"));
        }
        let (h0, h1) = (m.r32(hinst), m.r32(hinst + 4));

        let params = g.heap.alloc(&mut m, 16 * 0x84, true);
        m.w32(params, 0x40);
        let mut l = req.language.as_bytes()[..req.language.len().min(127)].to_vec();
        l.push(0);
        m.write(params + 4, &l);
        m.w32(params + 0x84, 0x80);
        let mut v = req.voice.as_bytes().to_vec();
        v.push(0);
        m.write(params + 0x84 + 4, &v);
        m.w32(params + 2 * 0x84, 0x01);
        m.w16(params + 2 * 0x84 + 4, req.khz as u16);
        let mut np = 3u32;
        for &(id, val) in req.extra.iter().take(13) {
            m.w32(params + np * 0x84, id);
            m.w16(params + np * 0x84 + 4, val);
            np += 1;
        }
        let r = g.call_nested_args(&mut c, &mut m, set_params, &[h0, h1, params, np]);
        if r != 0 {
            return Err(format!("ssft_ttsSetParamList -> {r:08x}"));
        }

        g.buf_va = g.heap.alloc(&mut m, OUTBUF_BYTES, true);
        let dev = g.heap.alloc(&mut m, 8, true);
        m.w32(dev, 0);
        m.w32(dev + 4, THUNK_BASE + 16 * pack.imports.len() as u32);
        let r = g.call_nested_args(&mut c, &mut m, set_out, &[h0, h1, dev]);
        if r != 0 {
            return Err(format!("ssft_ttsSetOutDevice -> {r:08x}"));
        }
        let rate = match req.khz {
            22 => 22050,
            11 => 11025,
            k => k * 1000,
        };
        Ok(Engine {
            set_text,
            process,
            m,
            c,
            g,
            h: (h0, h1),
            rate,
        })
    }

    /// One utterance: `ssft_ttsSetText`, then `ssft_ttsProcess`, which is
    /// synchronous. Returns its 16-bit mono PCM.
    pub fn say(&mut self, text: &[u8]) -> Result<Vec<u8>, String> {
        let (m, c, g) = (&mut self.m, &mut self.c, &mut self.g);
        let trec = g.heap.alloc(m, 12, true);
        let tva = g.heap.alloc(m, text.len() as u32 + 1, true);
        let mut t = text.to_vec();
        t.push(0);
        m.write(tva, &t);
        m.w32(trec, 0);
        m.w32(trec + 4, text.len() as u32);
        m.w32(trec + 8, tva);
        g.pcm.clear();
        let r = g.call_nested_args(c, m, self.set_text, &[self.h.0, self.h.1, trec]);
        if r != 0 {
            return Err(format!("ssft_ttsSetText -> {r:08x}"));
        }
        let r = g.call_nested_args(c, m, self.process, &[self.h.0, self.h.1, 0]);
        if r != 0 {
            return Err(format!("ssft_ttsProcess -> {r:08x}"));
        }
        g.heap.free(m, tva);
        g.heap.free(m, trec);
        Ok(std::mem::take(&mut g.pcm))
    }

    /// Every file the engine has opened or searched for, relative to the
    /// speech directory: `open <path>` and `find <pattern>`.
    pub fn file_log(&self) -> Vec<String> {
        self.g.vfs.log.borrow().clone()
    }

    pub fn msgs(&self) -> Vec<(u32, u32)> {
        self.g.msgs.iter().enumerate().filter(|x| *x.1 != 0).map(|(k, n)| (k as u32, *n)).collect()
    }
}

/// One request from a fresh engine, exactly as one `rs_oracle.exe` run.
pub fn render(pack: &'static Pack, backend: Backend, req: &Request) -> Result<Output, String> {
    let mut e = Engine::open(pack, backend, req)?;
    let pcm = e.say(req.text)?;
    Ok(Output { pcm, rate: e.rate, msgs: e.msgs() })
}

pub fn wav(pcm: &[u8], rate: u32) -> Vec<u8> {
    let mut w = Vec::with_capacity(44 + pcm.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    w.extend_from_slice(pcm);
    w
}
