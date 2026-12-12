//! `--ttsvoice`: how the system speech front ends (a SAPI 5 engine DLL, a
//! macOS speech synthesis extension, a speech-dispatcher module) drive
//! ss-rs-ng. The contract is ttsbuild's `ttsvoice/PROTOCOL.md`; the CLI's and
//! the GUI's `main` both start with [`run_if_asked`].
//!
//! Every voice there is gets an id: built-in and discovered alike, in the
//! order [`system_voices`] lists them. Volume is a gain on the samples, the
//! engine's `\vol=` staying at its default, since `\vol=` is not linear; rate
//! is the engine's `\rate=`; pitch is ignored, as the engine drops `\pitch=`.

use crate::{Backend, Engine, Found, Voice};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// The CLI's name, and the GUI's `productName`.
const ENGINE: &str = "ss-rs-ng";
const PRODUCT: &str = "ss-rs-ng";
const VENDOR: &str = "wagwan-piffting-blud";

/// What [`crate::open`] opens the engine at (`khz: 22`).
pub const SAMPLE_RATE: u32 = 22050;

/// The engine's `\rate=` for the protocol's rate -10..=10 (speed × 3^(r/10)).
/// Measured on both Toms, the engine's speed is (s + 50)/100 up to 50 and
/// 1 + 0.03 (s − 50) above: 0.51× at 1, 2.51× at 100. Each entry is the
/// nearest in log speed; past 0.51× and 2.51× it can go no further.
const SPEEDS: [u32; 21] = [1, 1, 1, 1, 2, 8, 15, 22, 31, 40, 50, 54, 58, 63, 68, 74, 81, 88, 97, 100, 100];

/// The engine's `\rate=` for the protocol's rate; the CLI's --rate too.
pub fn speed_for(rate: i32) -> u32 {
    SPEEDS[(rate.clamp(-10, 10) + 10) as usize]
}

/// The largest `A` frame, and the most text one `serve` request may carry.
const FRAME: usize = 64 << 10;
const MAX_TEXT: usize = 64 << 20;

const USAGE: &str = "\
usage: ss-rs-ng --ttsvoice voices [--voices <dir>]...
       ss-rs-ng --ttsvoice speak --voice <id> [--rate R] [--pitch P] [--volume V] [--wav] [--voices <dir>]...
       ss-rs-ng --ttsvoice serve [--voices <dir>]...";

/// One voice as `voices` lists it, and what speaks it.
pub struct SystemVoice {
    pub id: String,
    pub name: String,
    /// BCP 47.
    pub lang: String,
    pub gender: &'static str,
    pub age: &'static str,
    /// The folder its files were found in; None when it is built in.
    pub source: Option<String>,
    pub found: Found,
}

static VERSION: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The release the executable is (ttsbuild/calver), reported by `voices`;
/// set at start, as a library reading it at compile time would compile again
/// on every release.
pub fn set_version(v: &'static str) {
    let _ = VERSION.set(v);
}

fn version() -> &'static str {
    VERSION.get().copied().unwrap_or("dev")
}

/// When `argv[1]` is `--ttsvoice`, runs the command named after it and
/// gives its exit code; otherwise None, with nothing read or written.
pub fn run_if_asked() -> Option<u8> {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != "--ttsvoice") {
        return None;
    }
    let rest: Vec<OsString> = args.collect();
    Some(crate::on_engine_stack(move || run(&rest)).unwrap_or_else(|e| {
        eprintln!("{ENGINE}: {e}");
        1
    }))
}

struct Opts {
    voices: Vec<PathBuf>,
    voice: Option<String>,
    rate: i32,
    pitch: i32,
    volume: i32,
    wav: bool,
}

fn run(args: &[OsString]) -> u8 {
    let cmd = args.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
    if !matches!(cmd.as_str(), "voices" | "speak" | "serve") {
        eprintln!("{ENGINE}: --ttsvoice takes voices, speak or serve, not `{cmd}`\n{USAGE}");
        return 2;
    }
    let o = match parse(&cmd, &args[1..]) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{ENGINE}: {e}\n{USAGE}");
            return 2;
        }
    };
    match cmd.as_str() {
        "voices" => list(&o),
        "speak" => speak(&o),
        _ => serve(&o),
    }
}

/// A protocol number: an integer, or a decimal rounded to one.
fn num(s: &str) -> Option<i32> {
    if let Ok(n) = s.parse::<i64>() {
        return Some(n.clamp(i32::MIN as i64, i32::MAX as i64) as i32);
    }
    s.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32)
}

fn parse(cmd: &str, args: &[OsString]) -> Result<Opts, String> {
    let mut o = Opts { voices: Vec::new(), voice: None, rate: 0, pitch: 0, volume: 100, wav: false };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let a = arg.to_string_lossy();
        let mut value = |what: &str| it.next().ok_or_else(|| format!("{what} needs a value"));
        let mut number = |what: &str| {
            let v = value(what)?.to_string_lossy().into_owned();
            num(&v).ok_or_else(|| format!("{what} {v}: not a number"))
        };
        match (cmd, a.as_ref()) {
            (_, "--voices") => o.voices.push(PathBuf::from(value("--voices")?)),
            ("speak", "--voice") => o.voice = Some(value("--voice")?.to_string_lossy().into_owned()),
            ("speak", "--rate") => o.rate = number("--rate")?,
            ("speak", "--pitch") => o.pitch = number("--pitch")?,
            ("speak", "--volume") => o.volume = number("--volume")?,
            ("speak", "--wav") => o.wav = true,
            _ => return Err(format!("{cmd}: unknown argument `{a}`")),
        }
    }
    if cmd == "speak" && o.voice.is_none() {
        return Err("speak needs --voice <id>".into());
    }
    Ok(o)
}

/// The voices built in, each pack's in [`crate::PACKS`] order.
fn built_in() -> Vec<SystemVoice> {
    let mut out = Vec::new();
    for name in crate::PACKS {
        let Ok((pack, tree)) = crate::pack_named(name) else { continue };
        let be = Backend::BuiltIn(tree);
        for v in crate::voices(pack).filter(|v| crate::has_voice(&be, v)) {
            add(&mut out, Found { pack, voice: v, backend: be.clone(), from: PathBuf::new() }, None);
        }
    }
    // A macOS app's voices are files in its bundle instead (bundle.rs): built
    // in all the same, with the ids and names they have when baked.
    for dir in crate::bundle::speech_dirs() {
        for f in crate::voices_in(&dir) {
            add(&mut out, f, None);
        }
    }
    out
}

/// Every voice: those built in, then those found in `extra` and after them
/// in [`crate::voice_roots`]. A voice listed already, the same pack, name and
/// engine build, is not listed again from another folder: it would sound the
/// same.
pub fn system_voices(extra: &[PathBuf]) -> Vec<SystemVoice> {
    let mut out = built_in();
    let canon = |d: &PathBuf| d.canonicalize().unwrap_or_else(|_| d.clone());
    let mut seen: Vec<PathBuf> = crate::bundle::speech_dirs().iter().map(canon).collect();
    for dir in extra.iter().cloned().chain(crate::voice_roots()) {
        let c = canon(&dir);
        if seen.contains(&c) {
            continue;
        }
        seen.push(c);
        for f in crate::voices_in(&dir) {
            let source = shown(match &f.backend {
                Backend::Disk(speech) => speech,
                _ => &f.from,
            });
            add(&mut out, f, Some(source));
        }
    }
    out
}

fn add(out: &mut Vec<SystemVoice>, f: Found, source: Option<String>) {
    let engine = crate::voice_engine(f.pack, f.voice);
    let same = |o: &SystemVoice| {
        o.found.pack.name == f.pack.name
            && o.found.voice.name.eq_ignore_ascii_case(f.voice.name)
            && crate::voice_engine(o.found.pack, o.found.voice) == engine
    };
    if out.iter().any(same) {
        return;
    }
    // `realspeak-tom`; a build nothing was translated from keeps its version,
    // `scansoft-4.0.0.6-felix`.
    let mut base = if f.voice.engine.is_empty() {
        format!("{}-{}", crate::version_name(f.pack), slug(f.voice.name))
    } else {
        format!("{}-{}", slug(f.voice.engine), slug(f.voice.name))
    };
    base.truncate(60);
    let mut id = base.clone();
    let mut name = crate::display_name(f.pack, f.voice);
    let mut k = 2;
    while out.iter().any(|o| o.id == id) {
        id = format!("{base}-{k}");
        k += 1;
    }
    let first = name.clone();
    let mut k = 2;
    while out.iter().any(|o| o.name == name) {
        name = format!("{first} {k}");
        k += 1;
    }
    let (lang, gender, age) = meta(&f);
    out.push(SystemVoice { id, name, lang, gender, age, source, found: f });
}

/// Lower-case ASCII letters, digits, `.` and `_`, the rest as single `-`.
fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        "voice".into()
    } else {
        out.into()
    }
}

/// `p` absolute, as a person writes it (no `\\?\` on Windows).
fn shown(p: &Path) -> String {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => format!(r"\\{}", &rest[4..]),
        Some(rest) => rest.to_string(),
        None => s,
    }
}

/// A tag's text in a vendor header (`<NAME>Kyoko</NAME>`).
fn tag(hdr: &str, t: &str) -> Option<String> {
    let open = format!("<{t}>");
    let s = hdr.find(&open)? + open.len();
    let e = hdr[s..].find('<')? + s;
    Some(hdr[s..e].trim().to_string())
}

/// The text of every `rssolov4/<dir>/*.hdr` the voice's files include.
fn headers(be: &Backend) -> Vec<String> {
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let is_hdr = |p: &str| p.starts_with("rssolov4/") && p.ends_with(".hdr");
    let tree_hdrs = |tree: &[(&str, &[u8])]| -> Vec<String> {
        tree.iter().filter(|e| is_hdr(e.0)).map(|e| text(e.1)).collect()
    };
    match be {
        Backend::BuiltIn(tree) => tree_hdrs(tree),
        Backend::Overlay(tree, laid) => {
            let mut out: Vec<String> = laid
                .iter()
                .filter(|(rel, _)| is_hdr(rel))
                .filter_map(|(_, p)| std::fs::read(p).ok())
                .map(|b| text(&b))
                .collect();
            out.extend(tree_hdrs(tree));
            out
        }
        Backend::Disk(speech) => {
            let entries = |d: &Path| -> Vec<PathBuf> {
                std::fs::read_dir(d).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).collect()).unwrap_or_default()
            };
            let named = |p: &Path, n: &str| p.file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(n));
            let mut out = Vec::new();
            for root in entries(speech).into_iter().filter(|p| p.is_dir() && named(p, "rssolov4")) {
                for dir in entries(&root).into_iter().filter(|p| p.is_dir()) {
                    for f in entries(&dir) {
                        let hdr = f.extension().is_some_and(|x| x.eq_ignore_ascii_case("hdr"));
                        if let Some(b) = hdr.then(|| std::fs::read(&f).ok()).flatten() {
                            out.push(text(&b));
                        }
                    }
                }
            }
            out
        }
    }
}

/// Language, gender and age as the install's headers give them: the
/// voicefont's VOICETYPE and VOICEAGE, its language's ISOCODE.
fn meta(f: &Found) -> (String, &'static str, &'static str) {
    let hdrs = headers(&f.backend);
    let is = |h: &str, t: &str, want: &str| tag(h, t).is_some_and(|v| v.eq_ignore_ascii_case(want));
    let vf = hdrs.iter().find(|h| is(h, "COMPTYPE", "VOICEFONT") && is(h, "NAME", f.voice.name));
    let iso = vf
        .and_then(|h| tag(h, "LANGUAGE"))
        .and_then(|code| hdrs.iter().find(|h| is(h, "COMPTYPE", "LANGUAGE") && is(h, "LANGUAGE", &code)))
        .and_then(|h| tag(h, "ISOCODE"));
    let lang = iso.and_then(|i| bcp47(&i)).unwrap_or_else(|| {
        match f.voice.language {
            "American English" => "en-US",
            "British English" => "en-GB",
            "Australian English" => "en-AU",
            "Spanish" => "es-ES",
            "Mexican Spanish" => "es-MX",
            _ => "und",
        }
        .to_string()
    });
    let field = |t: &str| vf.and_then(|h| tag(h, t)).unwrap_or_default().to_ascii_lowercase();
    let gender = match field("VOICETYPE").as_str() {
        "male" => "male",
        "female" => "female",
        _ => "neutral",
    };
    let age = match field("VOICEAGE").as_str() {
        "child" => "child",
        "teen" | "teenager" => "teen",
        "senior" | "elderly" => "senior",
        _ => "adult",
    };
    (lang, gender, age)
}

/// `es-Mx` as `es-MX`; None if it is not a language tag at all.
fn bcp47(iso: &str) -> Option<String> {
    let mut parts = iso.trim().split(['-', '_']);
    let lang = parts.next()?;
    if !(2..=3).contains(&lang.len()) || !lang.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut out = lang.to_ascii_lowercase();
    for p in parts {
        if p.is_empty() || p.len() > 8 || !p.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        out.push('-');
        out.push_str(&if p.len() == 2 { p.to_ascii_uppercase() } else { p.to_ascii_lowercase() });
    }
    Some(out)
}

fn json(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn list(o: &Opts) -> u8 {
    let vs = system_voices(&o.voices);
    let rows: Vec<String> = vs
        .iter()
        .map(|v| {
            format!(
                "        {{\"id\": {}, \"name\": {}, \"lang\": {}, \"gender\": {}, \"age\": {}, \"sample_rate\": {SAMPLE_RATE}, \"source\": {}}}",
                json(&v.id),
                json(&v.name),
                json(&v.lang),
                json(v.gender),
                json(v.age),
                json(v.source.as_deref().unwrap_or("built-in"))
            )
        })
        .collect();
    let doc = format!(
        "{{\n    \"protocol\": 1,\n    \"engine\": {},\n    \"product\": {},\n    \"version\": {},\n    \"vendor\": {},\n    \"voices\": [\n{}\n    ]\n}}\n",
        json(ENGINE),
        json(PRODUCT),
        json(version()),
        json(VENDOR),
        rows.join(",\n")
    );
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(doc.as_bytes()).and_then(|_| out.flush()) {
        eprintln!("{ENGINE}: standard output: {e}");
        return 1;
    }
    0
}

/// `id` among the voices built in or, failing that, all of them.
fn find(id: &str, extra: &[PathBuf]) -> Result<SystemVoice, String> {
    let pick = |vs: Vec<SystemVoice>| vs.into_iter().find(|v| v.id == id);
    pick(built_in())
        .or_else(|| pick(system_voices(extra)))
        .ok_or_else(|| format!("no voice {id}; `{ENGINE} --ttsvoice voices` lists them"))
}

/// What the engine is sent for `raw` (UTF-8 text), or None when it is blank.
fn engine_text(raw: &[u8], v: &Voice) -> Option<Vec<u8>> {
    if String::from_utf8_lossy(raw).trim().is_empty() {
        return None;
    }
    let t = crate::encode(raw, v.codepage).trim_ascii().to_vec();
    (!t.is_empty()).then_some(t)
}

fn open(v: &SystemVoice) -> Result<Engine, String> {
    crate::open(v.found.pack, v.found.backend.clone(), v.found.voice)
}

/// One utterance. The rate is always sent, so an engine kept open from a
/// request at another rate renders what a fresh one does (`\rate=50\` is
/// the same bytes as none).
fn say(eng: &mut Engine, text: &[u8], rate: i32, volume: i32) -> Result<Vec<u8>, String> {
    let speed = speed_for(rate);
    let pre = crate::prefix(crate::engine_volume(crate::DEFAULT_VOLUME), Some(speed));
    let mut pcm = eng.say(&[pre.as_slice(), text].concat())?;
    gain(&mut pcm, volume.clamp(0, 100));
    Ok(pcm)
}

/// volume/100 on every sample, rounded half away from zero.
fn gain(pcm: &mut [u8], volume: i32) {
    if volume >= 100 {
        return;
    }
    for s in pcm.chunks_exact_mut(2) {
        let x = i16::from_le_bytes([s[0], s[1]]) as i32 * volume;
        let y = (x + if x < 0 { -50 } else { 50 }) / 100;
        s.copy_from_slice(&(y as i16).to_le_bytes());
    }
}

fn speak(o: &Opts) -> u8 {
    let id = o.voice.as_deref().unwrap_or_default();
    let mut raw = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut raw) {
        eprintln!("{ENGINE}: standard input: {e}");
        return 1;
    }
    let done = find(id, &o.voices).and_then(|v| match engine_text(&raw, v.found.voice) {
        None => Ok(Vec::new()),
        Some(text) => say(&mut open(&v)?, &text, o.rate, o.volume),
    });
    let pcm = match done {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{ENGINE}: {e}");
            return 1;
        }
    };
    let bytes = if o.wav { crate::wav(&pcm, SAMPLE_RATE) } else { pcm };
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(&bytes).and_then(|_| out.flush()) {
        eprintln!("{ENGINE}: standard output: {e}");
        return 1;
    }
    0
}

struct Request {
    id: String,
    rate: i32,
    volume: i32,
    nbytes: usize,
}

/// `speak <id> <rate> <pitch> <volume> <nbytes>`.
fn request(head: &str) -> Option<Request> {
    let w: Vec<&str> = head.split_ascii_whitespace().collect();
    if w.len() != 6 || w[0] != "speak" {
        return None;
    }
    num(w[3])?;
    Some(Request { id: w[1].to_string(), rate: num(w[2])?, volume: num(w[4])?, nbytes: w[5].parse().ok()? })
}

fn frame(out: &mut impl Write, kind: u8, body: &[u8]) -> std::io::Result<()> {
    out.write_all(&[kind])?;
    out.write_all(&(body.len() as u32).to_le_bytes())?;
    out.write_all(body)
}

/// The samples for one request, on the engine kept open in `warm` when it
/// is this voice's, else on a new one left there for the next request.
fn reply(v: &SystemVoice, raw: &[u8], req: &Request, warm: &mut Option<(String, Engine)>) -> Result<Vec<u8>, String> {
    let Some(text) = engine_text(raw, v.found.voice) else { return Ok(Vec::new()) };
    if warm.as_ref().is_none_or(|w| w.0 != v.id) {
        *warm = None;
        *warm = Some((v.id.clone(), open(v)?));
    }
    let eng = &mut warm.as_mut().expect("opened above").1;
    let r = say(eng, &text, req.rate, req.volume);
    // A control sequence in the text (`\tn=`, `\vol=`, ...) lasts into the
    // next utterance, and a failed one may leave the engine anywhere.
    if r.is_err() || text.contains(&0x1b) {
        *warm = None;
    }
    r
}

fn send(out: &mut impl Write, reply: Result<Vec<u8>, String>) -> std::io::Result<()> {
    match reply {
        Ok(pcm) => {
            frame(out, b'F', &SAMPLE_RATE.to_le_bytes())?;
            for c in pcm.chunks(FRAME) {
                frame(out, b'A', c)?;
            }
            frame(out, b'E', &[])?;
        }
        Err(e) => frame(out, b'X', e.as_bytes())?,
    }
    out.flush()
}

fn fatal(out: &mut impl Write, why: String) -> u8 {
    eprintln!("{ENGINE}: {why}");
    let _ = send(out, Err(why));
    1
}

fn serve(o: &Opts) -> u8 {
    let mut input = BufReader::new(std::io::stdin().lock());
    let mut out = BufWriter::with_capacity(FRAME + 5, std::io::stdout().lock());
    // Built in first, as always; the folders are searched when a request
    // names a voice this does not have.
    let mut all = built_in();
    let mut warm: Option<(String, Engine)> = None;
    loop {
        let mut line = Vec::new();
        match input.read_until(b'\n', &mut line) {
            Ok(0) => return 0,
            Ok(_) => {}
            Err(e) => return fatal(&mut out, format!("standard input: {e}")),
        }
        let head = String::from_utf8_lossy(&line);
        let head = head.trim();
        if head.is_empty() {
            continue;
        }
        if head == "quit" {
            return 0;
        }
        let Some(req) = request(head).filter(|r| r.nbytes <= MAX_TEXT) else {
            return fatal(&mut out, format!("cannot parse the request `{}`", head.chars().take(200).collect::<String>()));
        };
        let mut raw = vec![0u8; req.nbytes];
        if let Err(e) = input.read_exact(&mut raw) {
            return fatal(&mut out, format!("the text of `{head}` ended early: {e}"));
        }
        let mut k = all.iter().position(|v| v.id == req.id);
        if k.is_none() {
            all = system_voices(&o.voices);
            k = all.iter().position(|v| v.id == req.id);
        }
        let r = match k {
            Some(k) => reply(&all[k], &raw, &req, &mut warm),
            None => Err(format!("no voice {}", req.id)),
        };
        if send(&mut out, r).is_err() {
            return 1;
        }
    }
}
