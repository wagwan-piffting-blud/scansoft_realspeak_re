//! ss-rs-ng's desktop app: text box, engine and voice controls, and the
//! control-sequence menus over the `ss_rs_ng` library.
//!
//! Every render runs in a child: this same executable started with
//! `--render`. The engine keeps `\rate`, `\vol` and `\tn` from one utterance
//! into the next, and a guest fault ends the process (`panic = "abort"`). A
//! fresh process per render costs about 0.1 s and makes the output the same
//! bytes the `ss-rs-ng` CLI writes for that text and those settings.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// the release version, and updates through Tauri's updater with the button
// and dialog gui_update adds to the page
#[path = "../../ttsbuild/calver/calver.rs"]
mod calver;
#[path = "../../ttsbuild/calver/gui_update.rs"]
mod gui_update;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::State;

mod formats;

const RATE: u32 = 22050;

#[derive(Deserialize)]
struct Request {
    text: String,
    /// `realspeak` or `scansoft`.
    pack: String,
    voice: String,
    /// The `speech` directory, or None for the built-in voice.
    path: Option<String>,
    speed: u32,
    volume: u32,
    /// The voice's code page, for what the notes call unencodable.
    codepage: u16,
}

#[derive(Serialize, Clone, Default)]
struct Notes {
    seconds: f32,
    /// Characters Windows-1252 cannot hold, which the engine is sent as "?".
    unencodable: Vec<String>,
}

/// One voice the app can speak with, built in or from a folder.
#[derive(Serialize, Clone)]
struct Source {
    pack: String,
    voice: String,
    label: String,
    path: Option<String>,
    /// The default volume, on SAPI's scale (see `ss_rs_ng::engine_volume`).
    volume: u32,
    /// Whether the Phonetic Builder's phones are this voice's: they were
    /// checked against the US English front end only.
    phonetic: bool,
    /// The Windows code page the voice's text is converted to.
    codepage: u16,
}

impl Source {
    fn of(pack: &'static ss_rs_ng::Pack, v: &ss_rs_ng::Voice, path: Option<String>) -> Source {
        let from = path.as_deref().unwrap_or("built in").to_string();
        Source {
            pack: ss_rs_ng::version_name(pack).into(),
            voice: v.name.into(),
            label: format!("{} — {from}", ss_rs_ng::display_name(pack, v)),
            path,
            volume: ss_rs_ng::DEFAULT_VOLUME,
            phonetic: v.language == "American English",
            codepage: v.codepage,
        }
    }
}

#[derive(Serialize)]
struct Sources {
    list: Vec<Source>,
    /// Folders the user picked that hold no known voice, and why.
    rejected: Vec<String>,
}

#[derive(Serialize)]
struct Info {
    version: String,
    rate: u32,
    default_speed: u32,
}

struct App {
    last: Mutex<Notes>,
}

/// Where voices are looked for besides the folders the user picked: the
/// library's voice roots ($SSRSNG_VOICES, `voices` beside the app, the
/// user's voices folder, the vendor installs), then (in a debug build) the
/// installs beside ss-rs-ng.
fn default_dirs() -> Vec<PathBuf> {
    let mut dirs = ss_rs_ng::voice_roots();
    if cfg!(debug_assertions) {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        dirs.push(repo.join("RealSpeak/speech"));
        dirs.push(repo.join("ScanSoft/speech"));
    }
    dirs
}

/// The voices whose files are all in `dir`: an install, a voice's folder, or
/// a folder of them.
fn sources_in(dir: &Path) -> Result<Vec<Source>, String> {
    let shown = dir.display().to_string();
    let out: Vec<Source> = ss_rs_ng::voices_in(dir)
        .iter()
        .map(|f| Source::of(f.pack, f.voice, Some(shown.clone())))
        .collect();
    if out.is_empty() {
        let unknown: Vec<String> = ss_rs_ng::installs_in(dir).into_iter().filter_map(|(_, p)| p.err()).collect();
        if !unknown.is_empty() {
            return Err(unknown.join("; "));
        }
        return Err(format!(
            "{shown}: no voice whose files are all there; a voice's folder holds, for Isabel, \
             vf_isabel_full.dll, us_isabel_full.dat, vf_isabel_full_155mrf22_270_06.dat, g2p_spe.dll and stdpp_spe.dll"
        ));
    }
    Ok(out)
}

/// What speaks `voice` of `pack`: the voice found in `dir`, or, with no
/// folder, the one built in.
fn backend_for(pack: &str, voice: &str, dir: Option<&Path>) -> Result<ss_rs_ng::Found, String> {
    match dir {
        Some(d) => {
            let want = ss_rs_ng::pack_named(pack)?.0.name;
            ss_rs_ng::voices_in(d)
                .into_iter()
                .find(|f| f.pack.name == want && f.voice.name.eq_ignore_ascii_case(voice))
                .ok_or_else(|| format!("{voice} is no longer in {}", d.display()))
        }
        None => {
            let f = ss_rs_ng::find_voice(voice, Some(pack), &[])?;
            if !f.from.as_os_str().is_empty() {
                return Err(format!("{voice} is not built in"));
            }
            Ok(f)
        }
    }
}

/// Every voice there is: the built-in ones, then those of each folder that
/// holds a known install, `picked` first. A picked folder that holds none
/// is reported; a default place that holds none is not.
fn find_sources(picked: &[String]) -> Sources {
    let mut list = Vec::new();
    let mut rejected = Vec::new();
    for name in ss_rs_ng::PACKS {
        if let Ok((pack, tree)) = ss_rs_ng::pack_named(name) {
            let be = ss_rs_ng::Backend::BuiltIn(tree);
            list.extend(ss_rs_ng::voices(pack).filter(|v| ss_rs_ng::has_voice(&be, v)).map(|v| Source::of(pack, v, None)));
        }
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    let dirs = picked.iter().map(|d| (PathBuf::from(d), true)).chain(default_dirs().into_iter().map(|d| (d, false)));
    for (dir, mine) in dirs {
        match sources_in(&dir) {
            Ok(found) => {
                let canon = PathBuf::from(found[0].path.as_deref().unwrap_or_default());
                let canon = canon.canonicalize().unwrap_or(canon);
                if !seen.contains(&canon) {
                    seen.push(canon);
                    list.extend(found);
                }
            }
            Err(e) if mine => rejected.push(e),
            Err(_) => {}
        }
    }
    Sources { list, rejected }
}

/// Render in a child process; the samples, 16-bit mono at 22,050 Hz.
fn render(r: &Request) -> Result<Vec<u8>, String> {
    if !ss_rs_ng::PACKS.contains(&r.pack.as_str()) {
        return Err(format!("no engine named {}", r.pack));
    }
    if r.text.trim().is_empty() {
        return Err("nothing to speak".into());
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot find this program: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.arg("--render")
        .arg(&r.pack)
        .arg(&r.voice)
        .arg(r.volume.min(100).to_string())
        .arg(r.speed.clamp(1, 100).to_string());
    if let Some(p) = &r.path {
        cmd.arg(p);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("cannot start the renderer: {e}"))?;
    child
        .stdin
        .take()
        .expect("piped stdin")
        .write_all(r.text.as_bytes())
        .map_err(|e| format!("cannot send the text: {e}"))?;
    let out = child.wait_with_output().map_err(|e| format!("the renderer failed: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if why.is_empty() {
            format!("the renderer stopped ({})", out.status)
        } else {
            why
        });
    }
    if out.stdout.is_empty() {
        return Err("the engine produced no audio".into());
    }
    Ok(out.stdout)
}

impl App {
    fn remember(&self, r: &Request, bytes: usize) -> Notes {
        let n = Notes {
            seconds: bytes as f32 / 2.0 / RATE as f32,
            unencodable: ss_rs_ng::unencodable(&r.text, r.codepage).iter().map(|c| c.to_string()).collect(),
        };
        *self.last.lock().unwrap() = n.clone();
        n
    }
}

#[tauri::command]
fn info() -> Info {
    Info {
        version: calver::VERSION.into(),
        rate: RATE,
        default_speed: ss_rs_ng::DEFAULT_SPEED,
    }
}

/// Detection hashes each install's voicefont DLL, so it runs off the UI thread.
#[tauri::command]
async fn sources(dirs: Vec<String>) -> Result<Sources, String> {
    tauri::async_runtime::spawn_blocking(move || find_sources(&dirs))
        .await
        .map_err(|e| e.to_string())
}

/// The WAV for `req`, as raw bytes; `notes` has what the engine was not sent.
#[tauri::command]
async fn speak(app: State<'_, Arc<App>>, req: Request) -> Result<Response, String> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let pcm = render(&req)?;
        app.remember(&req, pcm.len());
        Ok(Response::new(ss_rs_ng::wav(&pcm, RATE)))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Render `req` into `path` in `format` (see `formats::encode`).
#[tauri::command]
async fn save(app: State<'_, Arc<App>>, req: Request, path: String, format: String) -> Result<Notes, String> {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let pcm = render(&req)?;
        let data = formats::encode(&format, &pcm, RATE).ok_or_else(|| format!("unknown format {format}"))?;
        std::fs::write(&path, data).map_err(|e| format!("cannot write {path}: {e}"))?;
        Ok(app.remember(&req, pcm.len()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn notes(app: State<'_, Arc<App>>) -> Notes {
    app.last.lock().unwrap().clone()
}

/// The child: `--render <pack> <voice> <volume> <speed> [voice folder]`,
/// text on stdin, samples on stdout, an error on stderr. Speed 50 sends no
/// rate at all, as the CLI does by default; the bytes are the same either
/// way.
fn render_child(args: &[String]) -> i32 {
    let num = |k: usize| args.get(k).and_then(|v| v.parse::<u32>().ok());
    let (pack, voice, volume, speed) = match (args.first(), args.get(1), num(2), num(3)) {
        (Some(p), Some(n), Some(v), Some(s)) => (p.clone(), n.clone(), v, s),
        _ => {
            eprintln!("usage: --render <pack> <voice> <volume> <speed> [voice folder]");
            return 2;
        }
    };
    let speech = args.get(4).map(PathBuf::from);
    let mut raw = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut raw) {
        eprintln!("cannot read the text: {e}");
        return 2;
    }
    let done = ss_rs_ng::on_engine_stack(move || -> Result<Vec<u8>, String> {
        let f = backend_for(&pack, &voice, speech.as_deref())?;
        let vol = ss_rs_ng::engine_volume(volume);
        let pre = ss_rs_ng::prefix(vol, (speed != ss_rs_ng::DEFAULT_SPEED).then_some(speed));
        let text = ss_rs_ng::encode(&raw, f.voice.codepage).trim_ascii().to_vec();
        let mut eng = ss_rs_ng::open(f.pack, f.backend, f.voice)?;
        eng.say(&[pre, text].concat())
    })
    .and_then(|r| r);
    match done {
        Ok(pcm) => {
            let mut out = std::io::stdout().lock();
            if out.write_all(&pcm).and_then(|_| out.flush()).is_err() {
                return 1;
            }
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repo's speech/rs and speech/ss, picked, each found once and told
    /// apart; a folder with no voice is reported.
    #[test]
    fn picked_folders_are_detected() {
        let ng = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let picked: Vec<String> = ["speech/rs", "speech/ss", "notes"].iter().map(|p| ng.join(p).display().to_string()).collect();
        let found = find_sources(&picked);
        // Only what came from the picked folders: the default places (the
        // user's voices folder, the vendor installs) hold whatever this
        // machine has.
        let disk: Vec<&Source> =
            found.list.iter().filter(|s| s.path.as_ref().is_some_and(|p| picked.contains(p))).collect();
        assert_eq!(disk.len(), 2, "{:?}", disk.iter().map(|s| &s.label).collect::<Vec<_>>());
        assert_eq!((disk[0].pack.as_str(), disk[0].volume), ("realspeak", 100));
        assert_eq!((disk[1].pack.as_str(), disk[1].volume), ("scansoft", 100));
        assert_eq!(found.rejected.len(), 1);
        assert!(found.rejected[0].contains("notes"));
    }

    /// A whole install, picked by the folder above `speech`, offers every
    /// voice it holds. Skipped where the RealSpeak install is not beside
    /// ss-rs-ng.
    #[test]
    fn an_install_offers_all_its_voices() {
        let rs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../RealSpeak");
        if !rs.join("speech").is_dir() {
            return;
        }
        let found = sources_in(&rs).unwrap();
        let names: Vec<&str> = found.iter().map(|s| s.voice.as_str()).collect();
        assert_eq!(names, ["Tom", "Samantha", "Jill", "Daniel", "Emily", "Karen", "Lee", "Isabel", "Paulina"]);
        assert!(found.iter().all(|s| s.pack == "realspeak" && s.path.as_deref().unwrap().ends_with("RealSpeak")));
        assert_eq!(found.iter().filter(|s| s.phonetic).count(), 3);
    }

    /// Both installs, nested as their installers put them, beside more
    /// unrelated files than a scan once stopped at: every voice of each,
    /// none taken from the other install.
    #[cfg(unix)]
    #[test]
    fn a_folder_of_installs_offers_every_voice() {
        let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (rs, ss) = (docs.join("RealSpeak/speech"), docs.join("ScanSoft/speech"));
        if !rs.is_dir() || !ss.is_dir() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ssrsng-installs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ScanSoft/RealSpeakSolov4")).unwrap();
        std::fs::create_dir_all(dir.join("NextUp-ScanSoft")).unwrap();
        std::os::unix::fs::symlink(rs.canonicalize().unwrap(), dir.join("ScanSoft/RealSpeakSolov4/speech")).unwrap();
        std::os::unix::fs::symlink(ss.canonicalize().unwrap(), dir.join("NextUp-ScanSoft/speech")).unwrap();
        for d in 0..5 {
            let junk = dir.join(format!("aaa{d}"));
            std::fs::create_dir_all(&junk).unwrap();
            for i in 0..5_000 {
                std::fs::write(junk.join(format!("{i}.txt")), b"").unwrap();
            }
        }
        let found = sources_in(&dir).unwrap();
        let names: Vec<String> = found.iter().map(|s| format!("{}:{}", s.pack, s.voice)).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        for want in ["Tom", "Samantha", "Jill", "Daniel", "Emily", "Karen", "Lee", "Isabel", "Paulina"] {
            assert!(names.contains(&format!("realspeak:{want}")), "{names:?}");
        }
        for want in ["Tom", "Kyoko", "Narae"] {
            assert!(names.contains(&format!("scansoft:{want}")), "{names:?}");
        }
        assert_eq!(names.len(), 12);
    }

    /// A flat folder of one voice's own files is that voice, spoken on the
    /// engine built in; without one of them it is no voice at all.
    #[cfg(unix)]
    #[test]
    fn a_voice_folder_is_its_own_files() {
        let speech = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../RealSpeak/speech");
        if !speech.is_dir() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("ssrsng-voice-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["voicefont/vf_isabel_full.dll", "data/us_isabel_full.dat", "data/vf_isabel_full_155mrf22_270_06.dat", "g2p/g2p_spe.dll", "pp/stdpp_spe.dll"] {
            let name = f.rsplit('/').next().unwrap();
            std::os::unix::fs::symlink(speech.join("components").join(f), dir.join(name)).unwrap();
        }
        let found = ss_rs_ng::voices_in(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].voice.name, "Isabel");
        assert!(matches!(&found[0].backend, ss_rs_ng::Backend::Overlay(_, laid) if laid.len() == 5));
        std::fs::remove_file(dir.join("g2p_spe.dll")).unwrap();
        assert!(ss_rs_ng::voices_in(&dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

fn main() {
    ss_rs_ng::ttsvoice::set_version(calver::VERSION);
    if let Some(code) = ss_rs_ng::ttsvoice::run_if_asked() {
        std::process::exit(code.into());
    }
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--render") {
        std::process::exit(render_child(&args[2..]));
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            use tauri::Manager;
            app.manage(Arc::new(App {
                last: Mutex::new(Notes::default()),
            }));
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                .initialization_script(gui_update::SCRIPT)
                .title("ss-rs-ng")
                .inner_size(800.0, 660.0)
                .min_inner_size(600.0, 520.0)
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            info,
            sources,
            speak,
            save,
            notes,
            gui_update::update_info,
            gui_update::update_check
        ])
        .run(tauri::generate_context!())
        .expect("error while running ss-rs-ng");
}
