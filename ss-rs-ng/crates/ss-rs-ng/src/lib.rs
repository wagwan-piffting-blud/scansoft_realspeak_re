//! The engine behind the `ss-rs-ng` binary, for anything else that speaks
//! with it: the CLI in `main.rs`, and the desktop app in `gui/`.

use ss_rs_ng_host::vfs::Tree;
use ss_rs_ng_host::{sha256, Request};
use std::path::{Path, PathBuf};

pub use ss_rs_ng_eng::Pack;
pub use ss_rs_ng_host::vfs::Backend;
pub use ss_rs_ng_host::{wav, Engine, ENGINE_STACK};

pub mod bundle;
pub mod ttsvoice;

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

pub fn engine_name(pack: &Pack) -> &'static str {
    if pack.name == "ss" {
        "ScanSoft 2004"
    } else {
        "RealSpeak 2006"
    }
}

/// One voice of one pack.
pub struct Voice {
    pub name: &'static str,
    /// `rs` or `ss`, the pack's `name`.
    pub pack: &'static str,
    /// As the language's header names it, which is what the engine is sent.
    pub language: &'static str,
    /// The language as a person reads it.
    pub shown: &'static str,
    /// The Windows code page the voice's language reads its text in.
    pub codepage: u16,
    /// Its voicefont DLL, lower-case, relative to `speech`, as its header
    /// names it; empty for `components/voicefont/vf_<name>_full.dll`.
    pub vf: &'static str,
    /// The engine it is spoken by when that is not a translated one
    /// (`ScanSoft 4.0.0.6`); empty for the pack's.
    pub engine: &'static str,
}

const fn v(name: &'static str, pack: &'static str, language: &'static str, shown: &'static str) -> Voice {
    Voice { name, pack, language, shown, codepage: 1252, vf: "", engine: "" }
}

/// A tag's text in a vendor header (`<NAME>Kyoko</NAME>`).
fn tag(hdr: &str, t: &str) -> Option<String> {
    let open = format!("<{t}>");
    let s = hdr.find(&open)? + open.len();
    let e = hdr[s..].find('<')? + s;
    Some(hdr[s..e].trim().to_string())
}

/// Every voice an install's headers name: each `rssolov4/<lang>/*.hdr` of
/// type VOICEFONT, with its DLL, its language's name (`rssolo_<lang>.hdr`)
/// and code page (the `Windows-NNN` its transliterator's header names). A
/// voice the table has comes back as the table's when its DLL is where the
/// table expects it. Modules nothing translated are run by the interpreter.
pub fn header_voices(speech: &Path, pack: &'static Pack) -> Vec<&'static Voice> {
    let root = find_ci(speech, "rssolov4");
    let read = |p: PathBuf| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).ok();
    let common: Vec<String> = std::fs::read_dir(find_ci(&root, "common"))
        .map(|rd| rd.filter_map(|e| e.ok()).filter_map(|e| read(e.path())).collect())
        .unwrap_or_default();
    let mut out: Vec<&'static Voice> = Vec::new();
    let Ok(langs) = std::fs::read_dir(&root) else { return out };
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let engine = foreign_engine(speech).map(|v| leak(format!("{} {v}", engine_name(pack).split(' ').next().unwrap_or(""))));
    for dir in langs.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()) {
        let Ok(files) = std::fs::read_dir(&dir) else { continue };
        for f in files.filter_map(|e| e.ok()).map(|e| e.path()) {
            let fname = f.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if !fname.ends_with(".hdr") {
                continue;
            }
            let Some(hdr) = read(f.clone()) else { continue };
            if !tag(&hdr, "COMPTYPE").is_some_and(|t| t.eq_ignore_ascii_case("VOICEFONT")) {
                continue;
            }
            let (Some(name), Some(code), Some(comp)) = (tag(&hdr, "NAME"), tag(&hdr, "LANGUAGE"), tag(&hdr, "COMPONENT"))
            else {
                continue;
            };
            if out.iter().any(|v| v.name.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let vf = comp.replace('\\', "/").to_ascii_lowercase();
            let known = voices(pack).find(|v| v.name.eq_ignore_ascii_case(&name));
            if let Some(k) = known.filter(|k| voicefont(k) == vf && engine.is_none()) {
                out.push(k);
                continue;
            }
            if let Some(k) = known {
                out.push(Box::leak(Box::new(Voice { vf: leak(vf), engine: engine.unwrap_or(""), ..*k })));
                continue;
            }
            let lc = code.to_ascii_lowercase();
            let language = read(find_ci(&dir, &format!("rssolo_{lc}.hdr")))
                .and_then(|h| tag(&h, "NAME"))
                .unwrap_or_else(|| code.clone());
            let xlit = read(find_ci(&dir, &format!("rssolo_xlit_{lc}.hdr"))).and_then(|h| tag(&h, "COMPONENT"));
            let codepage = xlit
                .as_ref()
                .and_then(|comp| common.iter().find(|h| tag(h, "COMPONENT").as_deref() == Some(comp.as_str())))
                .and_then(|h| tag(h, "NAME"))
                .and_then(|n| n.rsplit('-').next().and_then(|d| d.trim().parse::<u16>().ok()))
                .or_else(|| xlit.as_ref().and_then(|c| c.trim_end_matches(".dll").rsplit('_').next()?.parse().ok()))
                .unwrap_or(1252);
            out.push(Box::leak(Box::new(Voice {
                name: leak(name),
                pack: pack.name,
                language: leak(language.clone()),
                shown: leak(language),
                codepage,
                vf: leak(vf),
                engine: engine.unwrap_or(""),
            })));
        }
    }
    out
}

/// `name` in `pack`, from the table or, failing that, the headers of the
/// install at `speech`.
pub fn voice_in(speech: &Path, pack: &'static Pack, name: &str) -> Result<&'static Voice, String> {
    voice(pack, name).or_else(|e| {
        header_voices(speech, pack).into_iter().find(|v| v.name.eq_ignore_ascii_case(name)).ok_or(e)
    })
}

/// Text for a voice: UTF-8 (or, if it is not, bytes as they are) in the
/// voice's code page, `⎋` and `␛` as ESC. A character the code page cannot
/// hold becomes `?`.
pub fn encode(raw: &[u8], codepage: u16) -> Vec<u8> {
    use encoding_rs::*;
    let enc = match codepage {
        1252 => return cp1252(raw),
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        _ => return cp1252(raw),
    };
    let Ok(s) = std::str::from_utf8(raw) else { return raw.to_vec() };
    let mut out = Vec::with_capacity(raw.len());
    for ch in s.chars() {
        if ch == '\u{238B}' || ch == '\u{241B}' {
            out.push(0x1b);
            continue;
        }
        let mut b = [0u8; 4];
        let (bytes, _, bad) = enc.encode(ch.encode_utf8(&mut b));
        if bad {
            out.push(b'?');
        } else {
            out.extend_from_slice(&bytes);
        }
    }
    out
}

/// Every voice whose modules are translated, each pack's Tom first.
pub const VOICES: &[Voice] = &[
    v("Tom", "rs", "American English", "US English"),
    v("Samantha", "rs", "American English", "US English"),
    v("Jill", "rs", "American English", "US English"),
    v("Daniel", "rs", "British English", "UK English"),
    v("Emily", "rs", "British English", "UK English"),
    v("Karen", "rs", "Australian English", "Australian English"),
    v("Lee", "rs", "Australian English", "Australian English"),
    v("Isabel", "rs", "Spanish", "Castilian Spanish"),
    v("Paulina", "rs", "Mexican Spanish", "Mexican Spanish"),
    v("Tom", "ss", "American English", "US English"),
];

pub fn voices(pack: &Pack) -> impl Iterator<Item = &'static Voice> + '_ {
    VOICES.iter().filter(move |v| v.pack == pack.name)
}

/// `name` in `pack`, ignoring case.
pub fn voice(pack: &Pack, name: &str) -> Result<&'static Voice, String> {
    voices(pack).find(|v| v.name.eq_ignore_ascii_case(name)).ok_or_else(|| {
        let all: Vec<&str> = voices(pack).map(|v| v.name).collect();
        format!("{} has no voice {name}; it has {}", engine_name(pack), all.join(", "))
    })
}

/// The voice's voicefont DLL, relative to `speech`, lower-case.
pub fn voicefont(v: &Voice) -> String {
    if v.vf.is_empty() {
        format!("components/voicefont/vf_{}_full.dll", v.name.to_ascii_lowercase())
    } else {
        v.vf.to_string()
    }
}

/// Whether `backend` holds `v`'s files, judged by its voicefont DLL.
pub fn has_voice(backend: &Backend, v: &Voice) -> bool {
    let vf = voicefont(v);
    match backend {
        Backend::Disk(dir) => find_ci(dir, &vf).is_file(),
        Backend::BuiltIn(tree) => tree.iter().any(|e| e.0 == vf),
        Backend::Overlay(tree, files) => files.iter().any(|f| f.0 == vf) || tree.iter().any(|e| e.0 == vf),
    }
}

/// A voice found on disk, and the files that speak it.
pub struct Found {
    pub pack: &'static Pack,
    pub voice: &'static Voice,
    pub backend: Backend,
    /// The folder it was found in.
    pub from: PathBuf,
}

/// Folders that hold voices, most specific first: `$SSRSNG_VOICES` (a path
/// list), `voices` beside this program, the user's own voices folder, then
/// the vendor installs. Only folders that exist.
pub fn voice_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    roots.extend(bundle::speech_dirs());
    if let Some(v) = std::env::var_os("SSRSNG_VOICES") {
        roots.extend(std::env::split_paths(&v));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        roots.push(dir.join("voices"));
    }
    if let Some(d) = user_voices() {
        roots.push(d);
    }
    if cfg!(windows) {
        for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(p) = std::env::var_os(var) {
                let p = Path::new(&p);
                roots.push(p.join(r"ScanSoft\RealSpeakSolov4\speech"));
                roots.push(p.join(r"ScanSoft\RealSpeak Solo v4\speech"));
                roots.push(p.join(r"NextUp-ScanSoft\speech"));
            }
        }
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    for r in roots {
        let c = r.canonicalize().unwrap_or_else(|_| r.clone());
        if r.is_dir() && !seen.contains(&c) {
            seen.push(c);
        }
    }
    seen
}

/// The user's own voices folder, whether or not it exists yet:
/// `%APPDATA%\ss-rs-ng\voices`, `~/Library/Application Support/ss-rs-ng/voices`,
/// or `$XDG_DATA_HOME/ss-rs-ng/voices` (`~/.local/share/...`).
pub fn user_voices() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join("ss-rs-ng").join("voices"))
}

/// The files under `dir` that a voice can need, by lower-case name: every
/// name on a translated voice's list. Bounded by depth and by the number of
/// folders looked into, not by what else the folder holds.
fn index(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut wanted: Vec<&str> = Vec::new();
    for v in VOICES {
        for rel in ss_rs_ng_voice::list(v.pack, &v.name.to_ascii_lowercase()).unwrap_or(&[]) {
            wanted.push(rel.rsplit('/').next().unwrap_or(rel));
        }
    }
    wanted.push("rssoloapi.dll");
    wanted.sort_unstable();
    wanted.dedup();
    let mut out = Vec::new();
    let mut todo = vec![(dir.to_path_buf(), 0)];
    let mut dirs = 0;
    while let Some((d, depth)) = todo.pop() {
        dirs += 1;
        if dirs > 200_000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            if p.is_dir() {
                if depth < 8 {
                    todo.push((p, depth + 1));
                }
                continue;
            }
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if wanted.binary_search(&name.as_str()).is_ok() {
                out.push((name, p));
            }
        }
    }
    out
}

/// The `speech` folders of the installs among `files`: where a
/// `components/common/rssoloapi.dll` is.
fn installs(files: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let named = |p: Option<&Path>, n: &str| p.and_then(Path::file_name).is_some_and(|f| f.eq_ignore_ascii_case(n));
    let mut out: Vec<PathBuf> = Vec::new();
    for (name, p) in files {
        let common = p.parent();
        let components = common.and_then(Path::parent);
        if name == "rssoloapi.dll" && named(common, "common") && named(components, "components") {
            if let Some(speech) = components.and_then(Path::parent) {
                if !out.iter().any(|o| o == speech) {
                    out.push(speech.to_path_buf());
                }
            }
        }
    }
    out
}

/// The installs under `dir`, each with its pack or why it has none.
pub fn installs_in(dir: &Path) -> Vec<(PathBuf, Result<&'static Pack, String>)> {
    installs(&index(dir))
        .into_iter()
        .map(|s| {
            let p = detect(&s);
            (s, p)
        })
        .collect()
}

/// The translated voices whose files are all among `files`, each spoken by
/// the engine files built in with the voice's own laid over them; files the
/// build does not carry come from `files` too. Only a voicefont DLL that is
/// the one translated counts, and each file is taken from as near it as
/// there is one.
fn translated(files: &[&(String, PathBuf)], from: &Path) -> Vec<Found> {
    let shared = |a: &Path, b: &Path| a.components().zip(b.components()).take_while(|(x, y)| x == y).count();
    let mut out = Vec::new();
    for pack in [&ss_rs_ng_eng::rs::PACK, &ss_rs_ng_eng::ss::PACK] {
        let tree = built_in(pack);
        for v in voices(pack) {
            let lower = v.name.to_ascii_lowercase();
            let module = format!("vf_{lower}_full");
            let Some(want) = pack.modules.iter().find(|m| m.name == module).map(|m| m.sha256) else { continue };
            let dll = format!("{module}.dll");
            let vf = files
                .iter()
                .filter(|f| f.0 == dll)
                .map(|f| &f.1)
                .find(|p| std::fs::read(p).is_ok_and(|b| sha256::hex(&b) == want));
            let Some(vf) = vf else { continue };
            let Some(list) = ss_rs_ng_voice::list(pack.name, &lower) else { continue };
            let mut laid = Vec::new();
            let mut complete = true;
            for rel in list.iter().filter(|rel| !tree.iter().any(|e| e.0 == **rel)) {
                let name = rel.rsplit('/').next().unwrap_or(rel);
                match files.iter().filter(|f| f.0 == name).max_by_key(|f| shared(&f.1, vf)) {
                    Some(f) => laid.push((rel.to_string(), f.1.clone())),
                    None => {
                        complete = false;
                        break;
                    }
                }
            }
            if complete {
                out.push(Found { pack, voice: v, backend: Backend::Overlay(tree, laid), from: from.to_path_buf() });
            }
        }
    }
    out
}

/// The voices under `dir`: any number of installs, voices' own folders, or
/// both, at any depth. A translated voice runs on the engine built in;
/// any other voice in an install, or one whose DLL is another build, runs
/// from that install. Each pack's voice of a name is listed once.
pub fn voices_in(dir: &Path) -> Vec<Found> {
    let files = index(dir);
    let speeches = installs(&files);
    let mut out: Vec<Found> = Vec::new();
    let add = |out: &mut Vec<Found>, f: Found| {
        if !out.iter().any(|o| o.pack.name == f.pack.name && o.voice.name.eq_ignore_ascii_case(f.voice.name)) {
            out.push(f);
        }
    };
    for speech in &speeches {
        let mine: Vec<&(String, PathBuf)> = files.iter().filter(|f| f.1.starts_with(speech)).collect();
        for f in translated(&mine, dir) {
            add(&mut out, f);
        }
        if let Ok(pack) = detect(speech) {
            for v in header_voices(speech, pack) {
                if has_voice(&Backend::Disk(speech.clone()), v) {
                    add(&mut out, Found { pack, voice: v, backend: Backend::Disk(speech.clone()), from: dir.to_path_buf() });
                }
            }
        }
    }
    let loose: Vec<&(String, PathBuf)> = files.iter().filter(|f| !speeches.iter().any(|s| f.1.starts_with(s))).collect();
    for f in translated(&loose, dir) {
        add(&mut out, f);
    }
    out
}

/// What a voice folder must hold for `v`, besides what this build carries:
/// the file names, for messages.
pub fn needs(pack: &Pack, v: &Voice) -> Vec<&'static str> {
    let tree = built_in(pack);
    ss_rs_ng_voice::list(pack.name, &v.name.to_ascii_lowercase())
        .unwrap_or(&[])
        .iter()
        .filter(|rel| !tree.iter().any(|e| e.0 == **rel))
        .map(|rel| rel.rsplit('/').next().unwrap_or(rel))
        .collect()
}

/// `name` as a voice: a folder holding exactly one voice, or a voice's name,
/// built in, or else from the first of `extra` and then [`voice_roots`]
/// that holds it. `pack` (`realspeak`/`scansoft`) narrows the search; a
/// bare Tom is RealSpeak's.
pub fn find_voice(name: &str, pack: Option<&str>, extra: &[PathBuf]) -> Result<Found, String> {
    let want = match pack {
        Some(n) => Some(pack_named(n)?.0.name),
        None => None,
    };
    let fits = |f: &Found| want.is_none_or(|w| f.pack.name == w);
    let p = Path::new(name);
    if p.is_dir() {
        let mut found: Vec<Found> = voices_in(p).into_iter().filter(fits).collect();
        return match found.len() {
            1 => Ok(found.remove(0)),
            0 => Err(format!("{name}: no voice whose files are all there")),
            _ => Err(format!(
                "{name} holds {}: name one with --voice and give the folder with --voices",
                found.iter().map(|f| f.voice.name).collect::<Vec<_>>().join(", ")
            )),
        };
    }
    let packs: Vec<&'static Pack> = match want {
        Some(_) => vec![pack_named(pack.unwrap())?.0],
        None => vec![&ss_rs_ng_eng::rs::PACK, &ss_rs_ng_eng::ss::PACK],
    };
    let mut known = false;
    for pk in &packs {
        if let Ok(v) = voice(pk, name) {
            known = true;
            let be = Backend::BuiltIn(built_in(pk));
            if has_voice(&be, v) {
                return Ok(Found { pack: pk, voice: v, backend: be, from: PathBuf::new() });
            }
        }
    }
    let roots: Vec<PathBuf> = extra.iter().cloned().chain(voice_roots()).collect();
    for r in &roots {
        if let Some(f) = voices_in(r).into_iter().find(|f| fits(f) && f.voice.name.eq_ignore_ascii_case(name)) {
            return Ok(f);
        }
    }
    if !known {
        let all: Vec<&str> = VOICES.iter().map(|v| v.name).collect();
        return Err(format!(
            "no voice {name}: there are {}, and any other in an install given with --voices or --speech",
            all.join(", ")
        ));
    }
    let (pk, v) = packs.iter().find_map(|pk| voice(pk, name).ok().map(|v| (*pk, v))).unwrap();
    // A voice folder only lays its own files over the built-in engine.
    if !built_in(pk).iter().any(|e| e.0.to_ascii_lowercase().ends_with("rssoloapi.dll")) {
        let eng = engine_name(pk);
        return Err(format!(
            "{} is not built in, and neither is the {eng} engine: point --speech at a {eng} \
             install's speech folder, or give the install with --voices",
            v.name
        ));
    }
    let place = user_voices().map(|d| format!(" (or {})", d.display())).unwrap_or_default();
    Err(format!(
        "{} is not built in and was not found: put {} in a folder and give it with --voices{place}, \
         or point --speech at the install",
        v.name,
        needs(pk, v).join(", ")
    ))
}

/// "RealSpeak 2006 Isabel (Castilian Spanish)".
pub fn display_name(pack: &Pack, v: &Voice) -> String {
    format!("{} {} ({})", voice_engine(pack, v), v.name, v.shown)
}

/// The engine `v` is spoken by: the pack's, or the install's own build.
pub fn voice_engine(pack: &Pack, v: &Voice) -> &'static str {
    if v.engine.is_empty() {
        engine_name(pack)
    } else {
        v.engine
    }
}

/// SAPI's volume, 0–100, which `--volume` and the GUI take.
pub const DEFAULT_VOLUME: u32 = 100;

/// The engine's `\vol=` for SAPI volume `v`: v × 77/128, as the patched
/// NextUp SAPI DLL sends it, so 100 → 60. At the engine's own 100 most
/// RealSpeak voices clip on nearly every line; at 60 none do.
pub fn engine_volume(v: u32) -> u32 {
    v.min(100) * 77 >> 7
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

/// Every install has it, whichever voices it holds, and it is a different
/// build in each pack.
const API: &str = "components/common/rssoloapi.dll";

/// The `speech` directory in `dir`: `dir` itself, or its `speech` folder
/// when `dir` is the install above it.
pub fn find_speech(dir: &Path) -> Option<PathBuf> {
    if find_ci(dir, API).is_file() {
        return Some(dir.to_path_buf());
    }
    let s = find_ci(dir, "speech");
    find_ci(&s, API).is_file().then_some(s)
}

/// The pack an install is, from its `rssoloapi.dll`: each translated pack
/// knows the SHA-256 of the one it was made from. Another build is told by
/// its version (4.0.2.x is RealSpeak 2006's line, older ScanSoft's), and
/// runs wholly in the interpreter.
pub fn detect(speech: &Path) -> Result<&'static Pack, String> {
    let p = find_ci(speech, API);
    let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e} (is --speech the `speech` directory?)", p.display()))?;
    if let Some(pack) = translated_pack(&bytes) {
        return Ok(pack);
    }
    if !bytes.starts_with(b"MZ") {
        return Err(format!("{}: not a DLL", p.display()));
    }
    let v = file_version(&bytes).unwrap_or_default();
    Ok(if v.len() == 4 && v[2] >= 2 { &ss_rs_ng_eng::rs::PACK } else { &ss_rs_ng_eng::ss::PACK })
}

fn translated_pack(api: &[u8]) -> Option<&'static Pack> {
    let sum = sha256::hex(api);
    [&ss_rs_ng_eng::rs::PACK, &ss_rs_ng_eng::ss::PACK]
        .into_iter()
        .find(|pack| pack.modules.iter().any(|m| m.name == "rssoloapi" && m.sha256 == sum))
}

/// The engine at `speech` when it is a build nothing was translated from:
/// its version, `4.0.0.6`.
pub fn foreign_engine(speech: &Path) -> Option<String> {
    let bytes = std::fs::read(find_ci(speech, API)).ok()?;
    if translated_pack(&bytes).is_some() {
        return None;
    }
    let v = file_version(&bytes).map(|v| v.iter().map(u32::to_string).collect::<Vec<_>>().join("."));
    Some(v.unwrap_or_else(|| "of unknown version".into()))
}

/// A PE file's `FileVersion` string from its version resource, as numbers
/// (`4, 0, 0, 6` and `4.00.03` alike).
fn file_version(pe: &[u8]) -> Option<Vec<u32>> {
    let key: Vec<u8> = "FileVersion\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut i = pe.windows(key.len()).position(|w| w == key.as_slice())? + key.len();
    while i + 1 < pe.len() && pe[i] == 0 && pe[i + 1] == 0 {
        i += 2;
    }
    let mut s = String::new();
    while i + 1 < pe.len() {
        let u = u16::from_le_bytes([pe[i], pe[i + 1]]);
        if u == 0 {
            break;
        }
        s.push(char::from_u32(u as u32)?);
        i += 2;
    }
    let v: Vec<u32> = s.split([',', '.']).map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    (!v.is_empty()).then_some(v)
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

/// The characters of `text` that [`encode`] turns into `?` in `codepage`,
/// each once.
pub fn unencodable(text: &str, codepage: u16) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for ch in text.chars() {
        let mut b = [0u8; 4];
        if encode(ch.encode_utf8(&mut b).as_bytes(), codepage) == b"?" && ch != '?' && !out.contains(&ch) {
            out.push(ch);
        }
    }
    out
}

/// The control sequences sent ahead of the text: the engine's volume `vol`
/// (see [`engine_volume`]) always, the rate when one is asked for.
pub fn prefix(vol: u32, speed: Option<u32>) -> Vec<u8> {
    let mut p = format!("\x1b\\vol={}\\", vol.min(100)).into_bytes();
    if let Some(s) = speed {
        p.extend_from_slice(format!("\x1b\\rate={s}\\").as_bytes());
    }
    p
}

/// Open the engine with `v`, as the CLI does. On a thread with
/// [`ENGINE_STACK`].
pub fn open(pack: &'static Pack, backend: Backend, v: &Voice) -> Result<Engine, String> {
    open_with(pack, backend, v, &[], None)
}

/// `open`, with pack modules to interpret all the same and a probe on the
/// interpreted modules' functions: the tracer's way in.
pub fn open_with(
    pack: &'static Pack,
    backend: Backend,
    v: &Voice,
    interpret: &[String],
    probe: Option<Box<dyn ss_rs_ng_host::Probe>>,
) -> Result<Engine, String> {
    if !has_voice(&backend, v) {
        return Err(match &backend {
            Backend::Disk(d) => format!("{} has no {} ({} is not there)", d.display(), v.name, voicefont(v)),
            Backend::BuiltIn(_) | Backend::Overlay(..) => {
                format!("{} is not built in; give its folder with --voices, or --speech <install>\\speech", v.name)
            }
        });
    }
    Engine::open_with(
        pack,
        backend,
        &Request {
            language: v.language,
            voice: v.name,
            text: b"",
            product: "RealSpeak Solo v4.0",
            khz: 22,
            extra: &[],
        },
        interpret,
        probe,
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
