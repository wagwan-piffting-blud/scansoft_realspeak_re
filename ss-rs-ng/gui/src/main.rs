//! ss-rs-ng's desktop app: text box, engine and voice controls, and the
//! control-sequence menus over the `ss_rs_ng` library.
//!
//! Every render runs in a child: this same executable started with
//! `--render`. The engine keeps `\rate`, `\vol` and `\tn` from one utterance
//! into the next, and a guest fault ends the process (`panic = "abort"`). A
//! fresh process per render costs about 0.1 s and makes the output the same
//! bytes the `ss-rs-ng` CLI writes for that text and those settings.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
    /// The `speech` directory, or None for the built-in voice.
    path: Option<String>,
    speed: u32,
    volume: u32,
}

#[derive(Serialize, Clone, Default)]
struct Notes {
    seconds: f32,
    /// Characters Windows-1252 cannot hold, which the engine is sent as "?".
    unencodable: Vec<String>,
}

/// One voice the app can speak with: a pack, built in or from a folder.
#[derive(Serialize, Clone)]
struct Source {
    pack: String,
    label: String,
    path: Option<String>,
    /// The pack's default volume, what its SAPI voice uses.
    volume: u32,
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

/// Where installs are looked for besides the folders the user picked:
/// $SSRSNG_SPEECH (a path list), the RealSpeak Solo v4 and NextUp ScanSoft
/// installs, then (in a debug build) the repo's speech/rs and speech/ss.
fn default_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(v) = std::env::var_os("SSRSNG_SPEECH") {
        dirs.extend(std::env::split_paths(&v));
    }
    if cfg!(windows) {
        for pf in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(p) = std::env::var_os(pf) {
                let p = Path::new(&p);
                dirs.push(p.join(r"ScanSoft\RealSpeakSolov4\speech"));
                dirs.push(p.join(r"ScanSoft\RealSpeak Solo v4\speech"));
                dirs.push(p.join(r"NextUp-ScanSoft\speech"));
            }
        }
    }
    if cfg!(debug_assertions) {
        let ng = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        dirs.push(ng.join("speech/rs"));
        dirs.push(ng.join("speech/ss"));
    }
    dirs
}

fn source_from(dir: &Path) -> Result<Source, String> {
    let speech = ss_rs_ng::find_speech(dir).ok_or_else(|| {
        format!("{}: no speech folder with components/voicefont/vf_tom_full.dll", dir.display())
    })?;
    let pack = ss_rs_ng::detect(&speech)?;
    let shown = speech.display().to_string();
    Ok(Source {
        pack: ss_rs_ng::version_name(pack).into(),
        label: format!("{} — {shown}", ss_rs_ng::display_name(pack)),
        path: Some(shown),
        volume: ss_rs_ng::default_volume(pack),
    })
}

/// Every voice there is: the built-in ones, then each folder that holds a
/// known install, `picked` first. A picked folder that holds none is
/// reported; a default place that holds none is not.
fn find_sources(picked: &[String]) -> Sources {
    let mut list = Vec::new();
    let mut rejected = Vec::new();
    for name in ss_rs_ng::PACKS {
        if let Ok((pack, tree)) = ss_rs_ng::pack_named(name) {
            if !tree.is_empty() {
                list.push(Source {
                    pack: name.into(),
                    label: format!("{} — built in", ss_rs_ng::display_name(pack)),
                    path: None,
                    volume: ss_rs_ng::default_volume(pack),
                });
            }
        }
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    let dirs = picked.iter().map(|d| (PathBuf::from(d), true)).chain(default_dirs().into_iter().map(|d| (d, false)));
    for (dir, mine) in dirs {
        let found = source_from(&dir);
        match found {
            Ok(s) => {
                let canon = PathBuf::from(s.path.as_deref().unwrap_or_default());
                let canon = canon.canonicalize().unwrap_or(canon);
                if !seen.contains(&canon) {
                    seen.push(canon);
                    list.push(s);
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
            unencodable: ss_rs_ng::unencodable(&r.text).iter().map(|c| c.to_string()).collect(),
        };
        *self.last.lock().unwrap() = n.clone();
        n
    }
}

#[tauri::command]
fn info() -> Info {
    Info {
        version: env!("CARGO_PKG_VERSION").into(),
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

/// The child: `--render <pack> <volume> <speed> [speech dir]`, text on
/// stdin, samples on stdout, an error on stderr. Speed 50 sends no rate at
/// all, as the CLI does by default; the bytes are the same either way.
fn render_child(args: &[String]) -> i32 {
    let (pack, volume, speed) = match (args.first(), args.get(1).and_then(|v| v.parse().ok()), args.get(2).and_then(|v| v.parse().ok())) {
        (Some(p), Some(v), Some(s)) => (p.clone(), v, s),
        _ => {
            eprintln!("usage: --render <pack> <volume> <speed> [speech dir]");
            return 2;
        }
    };
    let speech = args.get(3).map(PathBuf::from);
    let mut raw = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut raw) {
        eprintln!("cannot read the text: {e}");
        return 2;
    }
    let done = ss_rs_ng::on_engine_stack(move || -> Result<Vec<u8>, String> {
        let (pack, backend, _) = ss_rs_ng::backend(speech.as_deref(), Some(&pack))?;
        let speed: u32 = speed;
        let pre = ss_rs_ng::prefix(pack, Some(volume), (speed != ss_rs_ng::DEFAULT_SPEED).then_some(speed));
        let text = ss_rs_ng::cp1252(&raw).trim_ascii().to_vec();
        let mut eng = ss_rs_ng::open(pack, backend)?;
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
        let disk: Vec<&Source> = found.list.iter().filter(|s| s.path.is_some()).collect();
        assert_eq!(disk.len(), 2, "{:?}", disk.iter().map(|s| &s.label).collect::<Vec<_>>());
        assert_eq!((disk[0].pack.as_str(), disk[0].volume), ("realspeak", 100));
        assert_eq!((disk[1].pack.as_str(), disk[1].volume), ("scansoft", 60));
        assert_eq!(found.rejected.len(), 1);
        assert!(found.rejected[0].contains("notes"));
    }

    /// An install picked by its own folder is found as its `speech` folder.
    /// Skipped where the RealSpeak install is not beside ss-rs-ng.
    #[test]
    fn an_install_folder_is_found_as_its_speech_folder() {
        let rs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../RealSpeak");
        if !rs.join("speech").is_dir() {
            return;
        }
        let s = source_from(&rs).unwrap();
        assert_eq!(s.pack, "realspeak");
        assert!(s.path.unwrap().ends_with("speech"));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--render") {
        std::process::exit(render_child(&args[2..]));
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            use tauri::Manager;
            app.manage(Arc::new(App {
                last: Mutex::new(Notes::default()),
            }));
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                .title("ss-rs-ng")
                .inner_size(800.0, 660.0)
                .min_inner_size(600.0, 520.0)
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![info, sources, speak, save, notes])
        .run(tauri::generate_context!())
        .expect("error while running ss-rs-ng");
}
