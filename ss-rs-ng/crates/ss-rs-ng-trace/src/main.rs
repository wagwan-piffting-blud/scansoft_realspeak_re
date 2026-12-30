//! ss-rs-ng-trace: the unit-selection tracer as a CLI, or (`--mcp`) as an
//! MCP server on stdio for Claude Code and other clients.

use serde_json::{json, Value};
use ss_rs_ng_trace as tr;

/// `println!` that stops quietly once stdout is closed (`| head`).
macro_rules! println {
    ($($t:tt)*) => {{
        if writeln!(std::io::stdout(), $($t)*).is_err() {
            std::process::exit(0);
        }
    }};
}
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
ss-rs-ng-trace - which unit each half-phone got, and what it cost

    ss-rs-ng-trace [options] \"text\"        trace: one row per half-phone, as JSON
    ss-rs-ng-trace --show <id> [--slot K]  a stored trace again, or one slot in full
    ss-rs-ng-trace --list                  the stored traces
    ss-rs-ng-trace --units [-o out.tsv]    the voice's whole unit inventory, as TSV
    ss-rs-ng-trace --unit-keys [-o f.tsv]  each unit's triphone keys (prev/next phone; * = any)
    ss-rs-ng-trace --unit-records [-o f.tsv]  each unit's whole position-table record, hex
    ss-rs-ng-trace --decode-corpus -o f.wav  the voice's whole audio, read by the engine's
                                           own unit reader (22,050 Hz; sample = engine position)
    ss-rs-ng-trace --mcp                   serve the tools over MCP (stdio)

    --voice <name|dir>    Tom (default), or any voice ss-rs-ng finds
    --version <pack>      realspeak | scansoft
    --speech <dir>        an install's speech folder
    --voices <dir>        where else to look for a voice
    --speed <1-100>       the engine's \\rate=; 50 is normal
    -o <out.wav>          also write the audio
    --slot <K>            after tracing, show row K in full
    --top <N>             candidates shown for a slot [10]
    --table               an aligned table instead of JSON
    --segments <N>        --decode-corpus: only the first N segments
    --jobs <N>            --decode-corpus: engines decoding at once [8]

Traces are kept in $SSRSNG_TRACE_CACHE or ~/.cache/ss-rs-ng-trace.
";

const INSTRUCTIONS: &str = "ss-rs-ng tracer: runs ss-rs-ng (ScanSoft 2004 / RealSpeak Solo v4 2006) with its unit \
selection traced and explains every unit it chose.

Start with `trace` (text, voice = Tom, engine = realspeak | scansoft). It returns a trace id and one row per \
half-phone slot: its phone (the L&H+ symbol the engine's phonetic input takes, with ipa and the engine's own byte \
as code), the unit chosen, where it is in the voice data (pos, len), its target cost and rank among the \
candidates, the join cost from the unit before it (with the one term a contiguous join can cost: f0, \
RealSpeak's F0 term, or penalty, ScanSoft's 50,000), and whether that join continues the same recording. Then \
`trace_slot` for one slot's candidates (cheapest path first) with every target sub-cost, `trace_rows` to page a long \
trace, `trace_diff` for where two runs part (two ids, or one text with two option sets). Costs are the engine's \
integers, 1.0 = 100,000. Traces are stored by id for any client. Only voicefont builds the tracer has hooks for \
can be traced: RealSpeak 2006 Tom and ScanSoft 2004 Tom. `locate`: the same Tom unit in Speechify 3.0.5, ScanSoft 2004 \
and RealSpeak 2006 (uid and recording in each).";

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.iter().any(|a| a == "--mcp") {
        serve();
        return ExitCode::SUCCESS;
    }
    match cli(&argv) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ss-rs-ng-trace: {e}");
            ExitCode::FAILURE
        }
    }
}

fn cli(argv: &[String]) -> Result<(), String> {
    if argv.is_empty() || argv.iter().any(|a| a == "-h" || a == "--help") {
        print!("{USAGE}");
        return Ok(());
    }
    let mut o = tr::Options::default();
    let (mut table, mut slot, mut top, mut show, mut list, mut wav) = (false, None, 10usize, None, false, None);
    let (mut units, mut unit_keys, mut corpus, mut nseg, mut jobs) = (false, false, false, None, 8usize);
    let mut unit_records = false;
    let mut k = 0;
    while k < argv.len() {
        let a = argv[k].as_str();
        let mut next = |what: &str| -> Result<String, String> {
            k += 1;
            argv.get(k).cloned().ok_or_else(|| format!("{what} needs a value"))
        };
        let num = |v: String| v.parse::<usize>().map_err(|_| format!("{v}: not a number"));
        match a {
            "--voice" => o.voice = Some(next(a)?),
            "--version" => o.engine = Some(next(a)?.to_ascii_lowercase()),
            "--speech" => o.speech = Some(PathBuf::from(next(a)?)),
            "--voices" => o.voices.push(PathBuf::from(next(a)?)),
            "--speed" => o.speed = Some(num(next(a)?)? as u32),
            "-o" | "--out" => wav = Some(next(a)?),
            "--slot" => slot = Some(num(next(a)?)?),
            "--top" => top = num(next(a)?)?,
            "--show" => show = Some(next(a)?),
            "--list" => list = true,
            "--units" => units = true,
            "--unit-keys" => {
                units = true;
                unit_keys = true;
            }
            "--unit-records" => {
                units = true;
                unit_records = true;
            }
            "--table" => table = true,
            "--decode-corpus" => corpus = true,
            "--segments" => nseg = Some(num(next(a)?)?),
            "--jobs" => jobs = num(next(a)?)?,
            s if s.starts_with('-') => return Err(format!("unknown option `{s}` (try --help)")),
            s => {
                if !o.text.is_empty() {
                    return Err(format!("`{s}`: one text only; quote it if it has spaces"));
                }
                o.text = s.to_string();
            }
        }
        k += 1;
    }
    if corpus {
        return decode_corpus(o, wav, nseg, jobs);
    }
    if units {
        if o.text.trim().is_empty() {
            o.text = "a.".into();
        }
        let (build, v) = tr::units(o)?;
        if unit_records {
            let mut tsv = format!("# {build}: {} units; each one's position-table record, hex\nunit\tphone\thalf\tpos\tlen\trecord\n",
                                  v.len());
            for u in &v {
                let hex: String = u.raw.iter().map(|b| format!("{b:02x}")).collect();
                tsv.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{hex}\n", u.unit, tr::phone_name(u.code).0, u.half, u.pos, u.len));
            }
            match wav {
                Some(w) => std::fs::write(&w, tsv).map_err(|e| format!("{w}: {e}"))?,
                None => print!("{tsv}"),
            }
            return Ok(());
        }
        let mut tsv = if unit_keys {
            format!("# {build}: {} units; the triphone keys listing each\nunit\tphone\thalf\tkeys\n", v.len())
        } else {
            format!("# {build}: {} units; pos and len in 0.1 ms ticks\nunit\tcode\tphone\tipa\thalf\tpos\tlen\tveto\n", v.len())
        };
        let side = |c: u8| if c == tr::ANY_PHONE { "*".to_string() } else { tr::phone_name(c).0.to_string() };
        for u in v.iter().filter(|_| unit_keys) {
            let keys: Vec<String> = u.keys.iter().map(|&(p, n)| format!("{}/{}", side(p), side(n))).collect();
            tsv.push_str(&format!("{}\t{}\t{}\t{}\n", u.unit, tr::phone_name(u.code).0, u.half, keys.join(" ")));
        }
        for u in v.iter().filter(|_| !unit_keys) {
            let (name, ipa) = tr::phone_name(u.code);
            tsv.push_str(&format!("{}\t{:#04x}\t{name}\t{}\t{}\t{}\t{}\t{}\n", u.unit, u.code, ipa.unwrap_or_default(), u.half,
                                  u.pos, u.len, u.veto as u8));
        }
        match wav {
            Some(w) => std::fs::write(&w, tsv).map_err(|e| format!("{w}: {e}"))?,
            None => print!("{tsv}"),
        }
        return Ok(());
    }
    if list {
        let all = tr::list(50);
        if !table {
            println!("{}", serde_json::to_string_pretty(&json!({"traces": all, "cache": tr::cache_dir()})).unwrap());
            return Ok(());
        }
        for t in all {
            println!("{}  {:<8} {:<20} {:>4} slots  {}", s(&t["id"]), s(&t["voice"]), s(&t["engine"]), s(&t["slots"]),
                     s(&t["text"]));
        }
        return Ok(());
    }
    let t = match show {
        Some(id) => tr::load(&id)?,
        None => {
            if o.text.trim().is_empty() {
                return Err("nothing to trace (try --help)".into());
            }
            let (t, pcm, rate) = tr::trace(o)?;
            tr::save(&t)?;
            if let Some(w) = wav {
                std::fs::write(&w, ss_rs_ng::wav(&pcm, rate)).map_err(|e| format!("{w}: {e}"))?;
            }
            t
        }
    };
    if let Some(k) = slot {
        let v = tr::slot_detail(&t, k, top)?;
        if table {
            print_slot(&t, &v);
        } else {
            println!("{}", serde_json::to_string_pretty(&v).unwrap());
        }
        return Ok(());
    }
    if table {
        print_table(&t);
    } else {
        println!("{}", serde_json::to_string_pretty(&tr::summary(&t, 0, usize::MAX)).unwrap());
    }
    Ok(())
}

/// A JSON scalar as plain text (`Value`'s Display ignores widths).
fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => "-".into(),
        x => x.to_string(),
    }
}

/// `x` padded to `w` columns; combining marks (the syllabic stroke of n̩, l̩)
/// take none.
fn pad(x: &str, w: usize) -> String {
    let cols = x.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).count();
    format!("{x}{}", " ".repeat(w.saturating_sub(cols)))
}

fn print_table(t: &tr::Trace) {
    let sm = tr::summary(t, 0, usize::MAX);
    println!("trace {}: {} ({}), {} phrase(s), {} slots, {:.2} s", t.id, t.build, t.engine, sm["phrases"], sm["slots"], t.seconds);
    println!("{:>4} {:>2} {:>4} {:>7} {:<4} {:>7} {:>10} {:>5} {:>9} {:>9} {:>7} {:>7} {:>6}  cont",
             "k", "ph", "slot", "phone", "ipa", "unit", "pos", "len", "target", "join", "f0", "penalty", "rank");
    for r in sm["rows"].as_array().unwrap() {
        let phone = format!("{} {}", s(&r["phone"]), s(&r["half"]));
        let ipa = pad(&s(&r["ipa"]), 4);
        if r.get("unit").is_none() {
            println!("{:>4} {:>2} {:>4} {:>7} {ipa}  (no unit)", s(&r["k"]), s(&r["phrase"]), s(&r["slot"]), phone);
            continue;
        }
        let cont = match r["contiguous"].as_bool() {
            Some(true) => "=",
            Some(false) => "",
            None => "-",
        };
        println!("{:>4} {:>2} {:>4} {:>7} {ipa} {:>7} {:>10} {:>5} {:>9} {:>9} {:>7} {:>7} {:>6}  {}",
                 s(&r["k"]), s(&r["phrase"]), s(&r["slot"]), phone, s(&r["unit"]), s(&r["pos"]), s(&r["len"]),
                 s(&r["target"]), s(&r["join"]), s(&r["f0"]), s(&r["penalty"]), format!("{}/{}", s(&r["target_rank"]), s(&r["cands"])), cont);
    }
    let sm = &sm;
    let s = |k: &str| s(&sm[k]);
    println!("target {}  join {}  contiguous joins {}/{}", s("target_cost"), s("join_cost"), s("contiguous_joins"), s("slots"));
    if let Some(n) = sm.get("notes") {
        for x in n.as_array().unwrap() {
            println!("note: {}", x.as_str().unwrap_or(""));
        }
    }
}

fn print_slot(t: &tr::Trace, v: &Value) {
    println!("trace {} row {}: phrase {} slot {} phone {} /{}/ {}, {} candidates", t.id, s(&v["k"]), s(&v["phrase"]),
             s(&v["slot"]), s(&v["phone"]), s(&v["ipa"]), s(&v["half"]), s(&v["cands"]));
    for c in v["candidates"].as_array().unwrap() {
        let mark = if c.get("chosen").is_some() { "*" } else { " " };
        let mut subs: Vec<String> = c["sub"].as_object().unwrap().iter().map(|(k, x)| format!("{k}={x}")).collect();
        if let Some(o) = c.get("sub_other") {
            subs.push(format!("other={o}"));
        }
        println!("{mark} unit {:>7} pos {:>10} len {:>4}  path {:>9} target {:>8} (#{:>2}) join {:>8} f0 {:>6} penalty {:>6} {}  [{}]",
                 s(&c["unit"]), s(&c["pos"]), s(&c["len"]), s(&c["path_cost"]), s(&c["target"]), s(&c["target_rank"]),
                 s(&c["join"]), s(&c["f0"]), s(&c["penalty"]), if c["contiguous"].as_bool() == Some(true) { "=" } else { " " }, subs.join(" "));
    }
}

// ---------------------------------------------------------------- MCP

fn tools() -> Value {
    let opts = json!({
        "voice": {"type": "string", "description": "Tom (default), or any voice ss-rs-ng finds"},
        "engine": {"type": "string", "enum": ["realspeak", "scansoft"]},
        "speech": {"type": "string", "description": "an install's speech folder"},
        "voices": {"type": "array", "items": {"type": "string"}, "description": "more folders to look for the voice in"},
        "speed": {"type": "integer", "description": "the engine's \\rate=, 1-100; 50 is normal"},
    });
    let mut trace_props = opts.clone();
    trace_props["text"] = json!({"type": "string"});
    trace_props["limit"] = json!({"type": "integer", "description": "rows to return (default 120)"});
    trace_props["wav"] = json!({"type": "string", "description": "also write the audio here"});
    json!([
        {"name": "trace", "description": "Synthesize text with unit selection traced. Returns a trace id and one row per half-phone slot: the unit chosen (pos/len in the voice data), its target cost and rank among the slot's candidates, the join cost from the previous unit (f0: its RealSpeak F0 term; penalty: its ScanSoft 50,000 penalty; each is all a contiguous join costs in its engine), and whether the join continues the same recording ('contiguous').",
         "inputSchema": {"type": "object", "properties": trace_props, "required": ["text"]}},
        {"name": "trace_rows", "description": "Reopen a stored trace by id: the same summary as trace, from row `offset`.",
         "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}}, "required": ["id"]}},
        {"name": "trace_slot", "description": "One slot (row k) in full: its candidates, cheapest path first (plus the chosen one), each with target cost and its sub-costs, path cost, predecessor, join and contiguity.",
         "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}, "k": {"type": "integer"}, "top": {"type": "integer"}}, "required": ["id", "k"]}},
        {"name": "trace_diff", "description": "Where two runs part, slot by slot: two stored ids, or text plus two option sets a and b (keys of trace: voice, engine, speech, voices, speed), traced here.",
         "inputSchema": {"type": "object", "properties": {"a_id": {"type": "string"}, "b_id": {"type": "string"}, "text": {"type": "string"},
                         "a": {"type": "object", "properties": opts}, "b": {"type": "object", "properties": opts}, "limit": {"type": "integer"}}}},
        {"name": "trace_list", "description": "The most recent stored traces: id, when, voice, engine, text.",
         "inputSchema": {"type": "object", "properties": {"limit": {"type": "integer"}}}},
        {"name": "voices", "description": "The voices ss-rs-ng finds (built in and in its voice folders), and the voicefont builds the tracer can trace.",
         "inputSchema": {"type": "object", "properties": {"voices": {"type": "array", "items": {"type": "string"}}}}},
        {"name": "locate", "description": LOCATE_DOC,
         "inputSchema": {"type": "object", "properties": {
             "system": {"type": "string", "enum": ["speechify", "scansoft", "realspeak"]},
             "uid": {"type": "integer", "description": "Speechify's unit id, or the engine's unit index (a trace row's unit)"},
             "recording": {"type": "string", "description": "a studio recording's name, e.g. news09_018"},
             "t_ms": {"type": "number", "description": "a time in that recording, ms"}}}},
    ])
}

const LOCATE_DOC: &str = "Find one unit of Tom in all three of his voice databases: Speechify 3.0.5 (tom.vin / tom8.vdb), \
ScanSoft 2004 and RealSpeak 2006 (the spfy-trace server has the same tool, with the same answers). Give system (speechify, \
scansoft or realspeak) and uid (Speechify's unit id, or the engine's unit index as this tracer shows it), or recording and \
t_ms for what each database holds at that point of a studio recording. Returns, per database, the twin unit: same phone and \
half, overlapping it in the recording by iou >= 0.5. Each has uid, recording, t_ms (start in the recording), dur_ms, phone \
(that system's own label), lh (the L&H+ symbol), ipa, half, pos and len (engines only, 0.1 ms ticks), placed (how its \
recording time was found: own, anchor, placed, via-realspeak, none), iou, and via when the twin was reached through the \
third database. null: no twin there (cut from that database). An engine unit with no known recording has likely: the \
recordings it can be from, going by the placed units stored around it; when both lie in one recording, that one with \
t_from..t_to, the stretch of it between them (a part Speechify cut). The map is built by `python -m viz.unitmap build` \
in the Speechify repo.";

fn options(a: &Value, text: &str) -> tr::Options {
    let s = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
    tr::Options {
        text: text.to_string(),
        voice: s("voice"),
        engine: s("engine").map(|e| e.to_ascii_lowercase()),
        speech: s("speech").map(PathBuf::from),
        voices: a
            .get("voices")
            .and_then(Value::as_array)
            .map(|v| v.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
            .unwrap_or_default(),
        volume: None,
        speed: a.get("speed").and_then(Value::as_u64).map(|x| x as u32),
    }
}

fn run_trace(o: tr::Options) -> Result<tr::Trace, String> {
    let (t, _, _) = tr::trace(o)?;
    tr::save(&t)?;
    Ok(t)
}

fn call(name: &str, a: &Value) -> Result<Value, String> {
    let n = |k: &str, d: usize| a.get(k).and_then(Value::as_u64).map(|x| x as usize).unwrap_or(d);
    let id = || a.get("id").and_then(Value::as_str).ok_or("id is required".to_string());
    match name {
        "trace" => {
            let text = a.get("text").and_then(Value::as_str).ok_or("text is required")?;
            let (t, pcm, rate) = tr::trace(options(a, text))?;
            tr::save(&t)?;
            if let Some(w) = a.get("wav").and_then(Value::as_str) {
                std::fs::write(w, ss_rs_ng::wav(&pcm, rate)).map_err(|e| format!("{w}: {e}"))?;
            }
            Ok(tr::summary(&t, 0, n("limit", 120)))
        }
        "trace_rows" => Ok(tr::summary(&tr::load(id()?)?, n("offset", 0), n("limit", 120))),
        "trace_slot" => {
            let k = a.get("k").and_then(Value::as_u64).ok_or("k is required")? as usize;
            tr::slot_detail(&tr::load(id()?)?, k, n("top", 10))
        }
        "trace_diff" => {
            let get = |key: &str, side: &str| -> Result<tr::Trace, String> {
                if let Some(i) = a.get(key).and_then(Value::as_str) {
                    return tr::load(i);
                }
                let text = a.get("text").and_then(Value::as_str).ok_or(format!("{key} or text is required"))?;
                run_trace(options(a.get(side).unwrap_or(&Value::Null), text))
            };
            let (x, y) = (get("a_id", "a")?, get("b_id", "b")?);
            Ok(tr::diff(&x, &y, n("limit", 30)))
        }
        "trace_list" => Ok(json!({"traces": tr::list(n("limit", 20)), "cache": tr::cache_dir()})),
        "locate" => {
            let s = |k: &str| a.get(k).and_then(Value::as_str);
            let uid = a.get("uid").and_then(Value::as_u64).map(|x| x as u32);
            tr::unitmap::get()?.locate(s("system"), uid, s("recording"), a.get("t_ms").and_then(Value::as_f64))
        }
        "voices" => {
            let extra: Vec<PathBuf> = a
                .get("voices")
                .and_then(Value::as_array)
                .map(|v| v.iter().filter_map(Value::as_str).map(PathBuf::from).collect())
                .unwrap_or_default();
            let mut found = Vec::new();
            for name in ss_rs_ng::PACKS {
                let (pack, tree) = ss_rs_ng::pack_named(name)?;
                let be = ss_rs_ng::Backend::BuiltIn(tree);
                for v in ss_rs_ng::voices(pack).filter(|v| ss_rs_ng::has_voice(&be, v)) {
                    found.push(json!({"voice": v.name, "engine": name, "language": v.shown, "from": "built in"}));
                }
            }
            for r in extra.iter().cloned().chain(ss_rs_ng::voice_roots()) {
                for f in ss_rs_ng::voices_in(&r) {
                    found.push(json!({"voice": f.voice.name, "engine": ss_rs_ng::version_name(f.pack),
                                      "language": f.voice.shown, "from": r.display().to_string()}));
                }
            }
            Ok(json!({"traceable": tr::BUILDS.iter().map(|b| b.name).collect::<Vec<_>>(), "voices": found}))
        }
        _ => Err(format!("no tool {name}")),
    }
}

/// `--decode-corpus`: the whole data through the engine's unit reader, to
/// `wav`, with `<wav>.json` beside it (segments, short reads, timing).
fn decode_corpus(mut o: tr::Options, wav: Option<String>, nseg: Option<usize>, jobs: usize) -> Result<(), String> {
    let wav = wav.ok_or("--decode-corpus needs -o <out.wav>")?;
    if o.text.trim().is_empty() {
        o.text = "a.".into();
    }
    let t0 = std::time::Instant::now();
    let (build, units) = tr::units(o.clone())?;
    let mut segs = tr::corpus::segments(&units);
    let all = segs.len();
    if let Some(n) = nseg {
        segs.truncate(n);
    }
    eprintln!("{build}: {} units, {} segments (decoding {})", units.len(), all, segs.len());
    let d = tr::corpus::decode_parallel(&o, segs.clone(), jobs)?;
    let secs = t0.elapsed().as_secs_f64();
    let mut f = std::io::BufWriter::new(std::fs::File::create(&wav).map_err(|e| format!("{wav}: {e}"))?);
    f.write_all(&tr::corpus::wav_header(d.pcm.len(), tr::corpus::RATE)).map_err(|e| e.to_string())?;
    let mut bytes = Vec::with_capacity(d.pcm.len() * 2);
    for s in &d.pcm {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    f.write_all(&bytes).map_err(|e| e.to_string())?;
    f.flush().map_err(|e| e.to_string())?;
    let info = json!({
        "build": build,
        "engine": o.engine,
        "rate": tr::corpus::RATE,
        "samples": d.pcm.len(),
        "units": units.len(),
        "segments": d.segments,
        "segments_total": all,
        "short_reads": d.short.len(),
        "short": d.short.iter().take(50).map(|s| json!({"start": s.0, "len": s.1, "got": s.2})).collect::<Vec<_>>(),
        "seconds": secs,
        "reader": "synth_155mrf22 FUN_10005b60 + FUN_10005c30, interpreted",
        "positions": "sample k = the engine's position k (0.1 ms ticks x 2.205, FUN_10003550)",
    });
    std::fs::write(format!("{wav}.json"), serde_json::to_string_pretty(&info).unwrap()).map_err(|e| e.to_string())?;
    eprintln!(
        "wrote {wav}: {} samples ({:.1} s of audio) in {:.0} s; {} short reads",
        d.pcm.len(),
        d.pcm.len() as f64 / tr::corpus::RATE as f64,
        secs,
        d.short.len()
    );
    Ok(())
}

fn serve() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let r = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}});
                let _ = writeln!(out, "{r}");
                let _ = out.flush();
                continue;
            }
        };
        let Some(id) = req.get("id").cloned() else { continue };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => {
                let want = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                let ver = if ["2025-06-18", "2025-03-26", "2024-11-05"].contains(&want) { want } else { "2025-06-18" };
                Ok(json!({"protocolVersion": ver, "capabilities": {"tools": {}},
                          "serverInfo": {"name": "ss-rs-ng-trace", "version": env!("CARGO_PKG_VERSION")},
                          "instructions": INSTRUCTIONS}))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                Ok(match call(name, &args) {
                    Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}], "isError": false}),
                    Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                })
            }
            _ => Err(json!({"code": -32601, "message": format!("no method {method}")})),
        };
        let r = match result {
            Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
            Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
        };
        let _ = writeln!(out, "{r}");
        let _ = out.flush();
    }
}
