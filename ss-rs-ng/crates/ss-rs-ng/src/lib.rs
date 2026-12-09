//! The engine behind the `ss-rs-ng` binary, for anything else that speaks
//! with it: the CLI in `main.rs`, and the desktop app in `gui/`.

use ss_rs_ng_host::vfs::Tree;
use ss_rs_ng_host::{sha256, Request};
use std::path::{Path, PathBuf};

pub use ss_rs_ng_eng::Pack;
pub use ss_rs_ng_host::vfs::Backend;
pub use ss_rs_ng_host::{wav, Engine, ENGINE_STACK};

/// The packs by their `--version` names, RealSpeak first.
pub const PACKS: [&str; 2] = ["realspeak", "scansoft"];

pub fn pack_named(name: &str) -> Result<(&'static Pack, Tree), String> {
    match name {
        "realspeak" | "rs" => Ok((&ss_rs_ng_eng::rs::PACK, ss_rs_ng_voice::RS)),
        "scansoft" | "ss" => Ok((&ss_rs_ng_eng::ss::PACK, ss_rs_ng_voice::SS)),
        _ => Err(format!("--version {name}: scansoft or realspeak")),
    }
}

/// `realspeak` or `scansoft`.
pub fn version_name(pack: &Pack) -> &'static str {
    if pack.name == "ss" {
        "scansoft"
    } else {
        "realspeak"
    }
}

pub fn display_name(pack: &Pack) -> &'static str {
    if pack.name == "ss" {
        "ScanSoft 2004 Tom"
    } else {
        "RealSpeak 2006 Tom"
    }
}

/// What the installed SAPI voice sends, so output matches it.
pub fn default_volume(pack: &Pack) -> u32 {
    if pack.name == "ss" {
        60
    } else {
        100
    }
}

/// The engine's own speaking rate: `ESC\rate=50\` renders the same bytes as
/// no rate at all.
pub const DEFAULT_SPEED: u32 = 50;

pub fn built_in(pack: &Pack) -> Tree {
    if pack.name == "ss" {
        ss_rs_ng_voice::SS
    } else {
        ss_rs_ng_voice::RS
    }
}

pub fn built_in_bytes(t: Tree) -> usize {
    ss_rs_ng_voice::bytes(t)
}

/// `rel` under `root`, matched one component at a time ignoring case; the
/// exact path where nothing matches.
fn find_ci(root: &Path, rel: &str) -> PathBuf {
    let mut p = root.to_path_buf();
    for comp in rel.split('/') {
        let exact = p.join(comp);
        p = if exact.exists() {
            exact
        } else {
            std::fs::read_dir(&p)
                .ok()
                .and_then(|rd| {
                    rd.filter_map(|e| e.ok())
                        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(comp))
                        .map(|e| e.path())
                })
                .unwrap_or(exact)
        };
    }
    p
}

const VOICEFONT: &str = "components/voicefont/vf_tom_full.dll";

/// The `speech` directory in `dir`: `dir` itself, or its `speech` folder
/// when `dir` is the install above it.
pub fn find_speech(dir: &Path) -> Option<PathBuf> {
    if find_ci(dir, VOICEFONT).is_file() {
        return Some(dir.to_path_buf());
    }
    let s = find_ci(dir, "speech");
    find_ci(&s, VOICEFONT).is_file().then_some(s)
}

/// The pack an install is, from its voicefont DLL: each translated pack
/// knows the SHA-256 of the `vf_tom_full.dll` it was made from.
pub fn detect(speech: &Path) -> Result<&'static Pack, String> {
    let p = find_ci(speech, VOICEFONT);
    let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e} (is --speech the `speech` directory?)", p.display()))?;
    let sum = sha256::hex(&bytes);
    for pack in [&ss_rs_ng_eng::rs::PACK, &ss_rs_ng_eng::ss::PACK] {
        if pack.modules.iter().any(|m| m.name == "vf_tom_full" && m.sha256 == sum) {
            return Ok(pack);
        }
    }
    Err(format!("{}: unknown voicefont (sha256 {sum}); only ScanSoft 2004 and RealSpeak 2006 Tom are translated", p.display()))
}

/// Where the voice files come from: `speech` when given (its pack detected
/// unless `pack` names one), else what is built in. The third value says
/// which, for messages.
pub fn backend(speech: Option<&Path>, pack: Option<&str>) -> Result<(&'static Pack, Backend, &'static str), String> {
    if let Some(dir) = speech {
        let p = match pack {
            Some(n) => pack_named(n)?.0,
            None => detect(dir)?,
        };
        return Ok((p, Backend::Disk(dir.to_path_buf()), "voice files from --speech"));
    }
    let name = match pack {
        Some(n) => n.to_string(),
        None if !ss_rs_ng_voice::RS.is_empty() => "realspeak".into(),
        None if !ss_rs_ng_voice::SS.is_empty() => "scansoft".into(),
        None => return Err("this build carries no voice; pass --speech <install>\\speech".into()),
    };
    let (p, tree) = pack_named(&name)?;
    if tree.is_empty() {
        return Err(format!("this build does not carry {name}; pass --speech <install>\\speech"));
    }
    Ok((p, Backend::BuiltIn(tree), "built-in voice files"))
}

/// UTF-8 to Windows-1252; text that is not UTF-8 is taken as Latin-1.
/// `⎋` (U+238B) and `␛` (U+241B) become ESC, so control sequences can be
/// typed. Any other character 1252 cannot hold becomes `?`.
pub fn cp1252(raw: &[u8]) -> Vec<u8> {
    const HIGH: [u16; 32] = [
        0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0, 0x017D, 0,
        0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
    ];
    let s = match std::str::from_utf8(raw) {
        Ok(s) => s,
        Err(_) => return raw.to_vec(),
    };
    s.chars()
        .map(|ch| {
            let u = ch as u32;
            if u < 0x80 || (0xA0..0x100).contains(&u) {
                u as u8
            } else if u == 0x238B || u == 0x241B {
                0x1B
            } else {
                HIGH.iter().position(|&h| h as u32 == u && h != 0).map_or(b'?', |k| 0x80 + k as u8)
            }
        })
        .collect()
}

/// The characters of `text` that [`cp1252`] turns into `?`, each once.
pub fn unencodable(text: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for ch in text.chars() {
        let mut b = [0u8; 4];
        if cp1252(ch.encode_utf8(&mut b).as_bytes()) == b"?" && ch != '?' && !out.contains(&ch) {
            out.push(ch);
        }
    }
    out
}

/// The control sequences sent ahead of the text: the volume always, the rate
/// when one is asked for.
pub fn prefix(pack: &Pack, volume: Option<u32>, speed: Option<u32>) -> Vec<u8> {
    let vol = volume.unwrap_or(default_volume(pack)).min(100);
    let mut p = format!("\x1b\\vol={vol}\\").into_bytes();
    if let Some(s) = speed {
        p.extend_from_slice(format!("\x1b\\rate={s}\\").as_bytes());
    }
    p
}

/// Open the engine as the CLI does. On a thread with [`ENGINE_STACK`].
pub fn open(pack: &'static Pack, backend: Backend) -> Result<Engine, String> {
    Engine::open(
        pack,
        backend,
        &Request {
            voice: "Tom",
            text: b"",
            product: "RealSpeak Solo v4.0",
            khz: 22,
            extra: &[],
        },
    )
}

/// Run `f` on a thread with [`ENGINE_STACK`]: deep guest recursion is Rust
/// recursion.
pub fn on_engine_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    std::thread::Builder::new()
        .stack_size(ENGINE_STACK)
        .spawn(f)
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "engine thread panicked".to_string())
}
