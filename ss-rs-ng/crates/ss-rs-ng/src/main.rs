//! `ss-rs-ng`: the ScanSoft 2004 and RealSpeak Solo v4 2006 engines as one
//! native binary. The vendor code is translated x86 -> Rust; no DLL is run.
//! Output is byte-identical to the original engine.
//!
//! ```text
//! ss-rs-ng "Hello there."
//! ss-rs-ng --version realspeak --rate 3 "Hello there." hello.wav
//! ss-rs-ng "Hello there." -o hello.wav --speech "C:\Program Files\ScanSoft\RealSpeak Solo v4\speech"
//! ss-rs-ng --file script.txt out.wav
//! ss-rs-ng --serve < requests.tsv
//! ```

#[path = "../../../ttsbuild/ttsvoice/cli.rs"]
mod cli;
#[path = "../../../ttsbuild/calver/calver.rs"]
mod calver;
#[path = "../../../ttsbuild/calver/update.rs"]
mod update;

use ss_rs_ng::{Backend, Pack};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
ss-rs-ng - ScanSoft 2004 / RealSpeak Solo v4 2006 Tom, natively

USAGE:
    ss-rs-ng [options] \"text\" [out.wav]
    ss-rs-ng [options] --file <path>|- [out.wav]
    ss-rs-ng [options] --serve

With no output file the speech plays.

OPTIONS:
    -o, --out <path>          WAV output, as is a last word ending in .wav;
                              `-` is standard output
    -f, --file <path>         Read the text from a file; `-` is standard input
        --rate <-10..10>      Speed; 10 is three times as fast, within the
                              engine's 0.51x to 2.51x                  [0]
        --pitch <-10..10>     Taken for every engine's CLI alike; this engine
                              has no pitch control, so it does nothing
        --speech <dir>        The install's `speech` directory (the one holding
                              `components`); not needed if the voice is built in
        --version <pack>      scansoft | realspeak. Otherwise the pack is told
                              from the engine DLLs in --speech, or is the one
                              built in. Alone, `ss-rs-ng --version` prints the
                              release; --check-update looks for a newer one and
                              --update installs it in place of this binary
        --voice <name|dir>    RealSpeak: Tom, Samantha, Jill (US English),
                              Daniel, Emily (UK), Karen, Lee (Australian),
                              Isabel (Castilian Spanish), Paulina (Mexican
                              Spanish). ScanSoft: Tom. Or a voice's folder, or
                              any voice an install's headers name (Kyoko,
                              Narae, ...), which runs interpreted      [Tom]
        --voices <dir>        Where to look for a voice that is not built in:
                              any folder holding voices' own folders or
                              installs, of any engine build (one not translated
                              runs interpreted). Also looked in: $SSRSNG_VOICES,
                              `voices` beside this program, the user's voices
                              folder (-V shows it), the vendor installs
        --volume <0-100>      SAPI's volume; the engine gets 77/128 of it, as
                              the patched NextUp SAPI voice sends, so 100 is
                              the engine's 60 and nothing clips       [100]
        --engine-volume <0-100>
                              The engine's own \\vol= instead, unscaled; its
                              100 clips most voices on most lines
        --speed <1-100>       Speaking rate, the engine's \\rate=; 50 is normal,
                              100 about 2.5 times as fast
        --raw                 Headerless 16-bit mono PCM instead of a WAV
        --serve               One request per line on standard input:
                              `<out path><TAB><text>`, one status line per reply
    -q, --quiet               Only errors
    -V                        Program version, what is built in, and the voices
                              in each place (--voices and --speech first)
    -h, --help                This

Text is UTF-8 (or, if it is not valid UTF-8, Latin-1) and is given to the
engine as Windows-1252. Engine control sequences pass through: ESC \\pause=500\\
and the like. `\u{238B}` (U+238B) and `\u{241B}` (U+241B) are taken as ESC, so
they can be typed: \u{238B}\\pause=500\\, \u{238B}\\rate=70\\,
\u{238B}/+h$.'lo&U\u{238B}/+ (phonetic).
";

struct Args {
    text: Option<String>,
    file: Option<String>,
    out: Option<String>,
    /// The protocol's -10..10 rate, as --ttsvoice maps it to \rate=.
    rate: Option<i32>,
    pitch: bool,
    speech: Option<PathBuf>,
    pack: Option<String>,
    voice: String,
    voices: Vec<PathBuf>,
    volume: Option<u32>,
    engine_volume: Option<u32>,
    speed: Option<u32>,
    raw: bool,
    serve: bool,
    quiet: bool,
    /// `-V`: list the packs and where voices were found.
    list: bool,
}

fn main() -> ExitCode {
    // `--version` alone; `--version <pack>` is the engine's own
    if let Some(code) = update::handle("ss-rs-ng") {
        return ExitCode::from(code as u8);
    }
    ss_rs_ng::ttsvoice::set_version(calver::VERSION);
    if let Some(code) = ss_rs_ng::ttsvoice::run_if_asked() {
        return ExitCode::from(code);
    }
    match ss_rs_ng::on_engine_stack(run).and_then(|r| r) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ss-rs-ng: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut a = Args {
        text: None,
        file: None,
        out: None,
        rate: None,
        pitch: false,
        speech: None,
        pack: None,
        voice: "Tom".into(),
        voices: Vec::new(),
        volume: None,
        engine_volume: None,
        speed: None,
        raw: false,
        serve: false,
        quiet: false,
        list: false,
    };
    let mut out = None;
    let mut pos = Vec::new();
    let mut k = 0;
    while k < argv.len() {
        let arg = argv[k].as_str();
        let mut next = |what: &str| -> Result<String, String> {
            k += 1;
            argv.get(k).cloned().ok_or_else(|| format!("{what} needs a value"))
        };
        let num = |v: String, what: &str| v.parse::<u32>().map_err(|_| format!("{what} {v}: not a number"));
        match arg {
            "-o" | "--out" => out = Some(home(next("--out")?)),
            "-f" | "--file" => a.file = Some(home(next("--file")?)),
            "--speech" => a.speech = Some(PathBuf::from(home(next("--speech")?))),
            "--version" => a.pack = Some(next("--version")?.to_ascii_lowercase()),
            "--voice" => a.voice = home(next("--voice")?),
            "--voices" => a.voices.push(PathBuf::from(home(next("--voices")?))),
            "-V" => a.list = true,
            "--volume" => a.volume = Some(num(next("--volume")?, "--volume")?.min(100)),
            "--engine-volume" => {
                a.engine_volume = Some(num(next("--engine-volume")?, "--engine-volume")?.min(100))
            }
            "--speed" => a.speed = Some(num(next("--speed")?, "--speed")?),
            "--rate" | "--pitch" => {
                let v = next(arg)?;
                let n = v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{arg} {v}: not a number"))?;
                if arg == "--rate" {
                    a.rate = Some(n.round().clamp(-10.0, 10.0) as i32);
                } else {
                    a.pitch = n != 0.0;
                }
            }
            "--raw" => a.raw = true,
            "--serve" => a.serve = true,
            "-q" | "--quiet" => a.quiet = true,
            other if other.starts_with('-') && other != "-" => {
                return Err(format!("unknown option `{other}` (try --help)"));
            }
            other => pos.push(other.to_string()),
        }
        k += 1;
    }
    // Positionals are the text's words, and an output file last (one word
    // ending in .wav); with --file the output file can be the only one.
    if a.serve {
        if let Some(p) = pos.first() {
            return Err(format!("`{p}`: --serve takes its text and paths from standard input"));
        }
    }
    if let Some(p) = cli::trailing_out(&mut pos, a.file.is_some()) {
        if out.is_some() {
            return Err(format!("`{p}`: the output is already given with --out"));
        }
        out = Some(p);
    }
    if !pos.is_empty() {
        if a.file.is_some() {
            return Err(format!("`{}`: the text is already given with --file", pos.join(" ")));
        }
        a.text = Some(pos.join(" "));
    }
    if a.volume.is_some() && a.engine_volume.is_some() {
        return Err("give --volume or --engine-volume, not both".into());
    }
    if a.rate.is_some() && a.speed.is_some() {
        return Err("give --rate or --speed, not both".into());
    }
    a.out = out.map(home);
    Ok(a)
}

/// A leading `~` as the home folder, for a path given quoted (or from a
/// shell that leaves it).
fn home(p: String) -> String {
    let rest = match p.strip_prefix('~') {
        Some(r) if r.is_empty() || r.starts_with('/') || r.starts_with('\\') => r.to_string(),
        _ => return p,
    };
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match std::env::var_os(var) {
        Some(h) => format!("{}{rest}", h.to_string_lossy()),
        None => p,
    }
}

fn write_out(path: &str, bytes: &[u8]) -> Result<(), String> {
    if path == "-" {
        let mut o = std::io::stdout().lock();
        o.write_all(bytes).and_then(|_| o.flush()).map_err(|e| format!("standard output: {e}"))
    } else {
        std::fs::write(path, bytes).map_err(|e| format!("{path}: {e}"))
    }
}

fn read_text(a: &Args, codepage: u16) -> Result<Vec<u8>, String> {
    let raw = match a.file.as_deref() {
        Some("-") => {
            let mut v = Vec::new();
            std::io::stdin().read_to_end(&mut v).map_err(|e| format!("standard input: {e}"))?;
            v
        }
        Some(p) => std::fs::read(p).map_err(|e| format!("{p}: {e}"))?,
        None => a.text.clone().unwrap_or_default().into_bytes(),
    };
    Ok(ss_rs_ng::encode(&raw, codepage).trim_ascii().to_vec())
}

fn run() -> Result<(), String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|a| a == "-h" || a == "--help") || argv.is_empty() {
        print!("{USAGE}");
        return Ok(());
    }
    let mut a = parse(&argv)?;
    // a --ttsvoice id (realspeak-samantha) names the pack as well as the voice
    if a.pack.is_none() {
        if let Some((p, n)) = a.voice.split_once('-') {
            if ss_rs_ng::PACKS.iter().any(|k| k.eq_ignore_ascii_case(p)) {
                a.pack = Some(p.to_ascii_lowercase());
                a.voice = n.to_string();
            }
        }
    }
    if a.pitch && !a.quiet {
        eprintln!("ss-rs-ng: --pitch does nothing: this engine has no pitch control");
    }
    if a.list {
        println!("ss-rs-ng {}", calver::VERSION);
        for name in ss_rs_ng::PACKS {
            let (pack, tree) = ss_rs_ng::pack_named(name)?;
            let be = ss_rs_ng::Backend::BuiltIn(tree);
            let all: Vec<&str> = ss_rs_ng::voices(pack).map(|v| v.name).collect();
            let inside: Vec<&str> = ss_rs_ng::voices(pack).filter(|v| ss_rs_ng::has_voice(&be, v)).map(|v| v.name).collect();
            let built = if inside.is_empty() {
                "none built in".to_string()
            } else {
                format!(
                    "built in: {} ({} files, {:.1} MB)",
                    inside.join(", "),
                    tree.len(),
                    ss_rs_ng::built_in_bytes(tree) as f64 / 1048576.0
                )
            };
            println!("{name:9}: {} modules translated from x86; voices {}; {built}", pack.modules.len(), all.join(", "));
        }
        if let Some(d) = ss_rs_ng::user_voices() {
            println!("your voices folder: {}{}", d.display(), if d.is_dir() { "" } else { " (not made yet)" });
        }
        for r in a.voices.iter().cloned().chain(a.speech.iter().cloned()).chain(ss_rs_ng::voice_roots()) {
            let found: Vec<String> = ss_rs_ng::voices_in(&r)
                .iter()
                .map(|f| format!("{} ({})", f.voice.name, ss_rs_ng::voice_engine(f.pack, f.voice)))
                .collect();
            println!("  {}: {}", r.display(), if found.is_empty() { "no voices".to_string() } else { found.join(", ") });
            for (_, why) in ss_rs_ng::installs_in(&r) {
                if let Err(e) = why {
                    println!("    {e}");
                }
            }
        }
        return Ok(());
    }
    let (pack, voice, be, from) = match &a.speech {
        Some(dir) => {
            let (pack, be, from) = ss_rs_ng::backend(Some(dir), a.pack.as_deref())?;
            (pack, ss_rs_ng::voice_in(dir, pack, &a.voice)?, be, from.to_string())
        }
        None => {
            let f = ss_rs_ng::find_voice(&a.voice, a.pack.as_deref(), &a.voices)?;
            let from = if f.from.as_os_str().is_empty() {
                "built-in voice files".to_string()
            } else {
                format!("voice files from {}", f.from.display())
            };
            (f.pack, f.voice, f.backend, from)
        }
    };
    let from = from.as_str();
    let vol = a
        .engine_volume
        .unwrap_or_else(|| ss_rs_ng::engine_volume(a.volume.unwrap_or(ss_rs_ng::DEFAULT_VOLUME)));
    let speed = a.speed.or(a.rate.map(ss_rs_ng::ttsvoice::speed_for));
    let pre = ss_rs_ng::prefix(vol, speed);

    if a.serve {
        return serve(pack, voice, be, from, &a, &pre);
    }
    let text = read_text(&a, voice.codepage)?;
    if text.is_empty() {
        return Err("no text to speak (try --help)".into());
    }
    let t0 = std::time::Instant::now();
    let mut eng = ss_rs_ng::open(pack, be, voice)?;
    let load = t0.elapsed().as_secs_f64();
    let t1 = std::time::Instant::now();
    let pcm = eng.say(&[pre.as_slice(), text.as_slice()].concat())?;
    let spoke = t1.elapsed().as_secs_f64();
    if pcm.is_empty() {
        return Err("the engine produced no audio".into());
    }
    let bytes = if a.raw { pcm.clone() } else { ss_rs_ng::wav(&pcm, eng.rate) };
    match &a.out {
        Some(out) => write_out(out, &bytes)?,
        None if a.raw => return Err("--raw needs an output file (-o)".into()),
        None => return cli::play_wav(&bytes),
    }
    if !a.quiet {
        let secs = pcm.len() as f64 / 2.0 / eng.rate as f64;
        eprintln!(
            "{}: {} characters -> {secs:.2} s of audio in {spoke:.2} s ({:.0}x real time); engine ready in {load:.2} s ({from})",
            ss_rs_ng::display_name(pack, voice),
            text.len(),
            secs / spoke.max(1e-9)
        );
    }
    Ok(())
}

/// Keep one engine open and answer one request per line:
/// `<out path><TAB><text>` in, `ok <path> <samples> <seconds>` or
/// `error <message>` out, flushed per line.
fn serve(pack: &'static Pack, voice: &ss_rs_ng::Voice, be: Backend, from: &str, a: &Args, pre: &[u8]) -> Result<(), String> {
    let t0 = std::time::Instant::now();
    let mut eng = ss_rs_ng::open(pack, be, voice)?;
    if !a.quiet {
        eprintln!("ss-rs-ng ready in {:.2} s ({}, {from})", t0.elapsed().as_secs_f64(), ss_rs_ng::display_name(pack, voice));
    }
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).map_err(|e| format!("standard input: {e}"))?;
    let mut out = std::io::stdout().lock();
    for line in input.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let tab = match line.iter().position(|&b| b == b'\t') {
            Some(t) => t,
            None => {
                writeln!(out, "error no tab in request").ok();
                out.flush().ok();
                continue;
            }
        };
        let path = String::from_utf8_lossy(&line[..tab]).trim().to_string();
        let text = ss_rs_ng::encode(&line[tab + 1..], voice.codepage);
        let t = std::time::Instant::now();
        let reply = eng.say(&[pre, text.as_slice()].concat()).and_then(|pcm| {
            if pcm.is_empty() {
                return Err("no audio".to_string());
            }
            let bytes = if a.raw { pcm.clone() } else { ss_rs_ng::wav(&pcm, eng.rate) };
            write_out(&path, &bytes)?;
            Ok(pcm.len() / 2)
        });
        match reply {
            Ok(n) => writeln!(out, "ok {path} {n} {:.3}", t.elapsed().as_secs_f64()).ok(),
            Err(e) => writeln!(out, "error {e}").ok(),
        };
        out.flush().ok();
    }
    Ok(())
}
