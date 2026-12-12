//! The voice files a macOS app carries as files instead of baking them in.
//! gui/build_macos.sh builds the app with nothing baked and ships `speech/rs`
//! and `speech/ss` as resources (gui/tauri.macos.conf.json), which ttsbuild's
//! build_appex.sh then moves into the speech extension, so they are in the
//! app once: the extension's helper finds them in its own bundle, the app's
//! own binary in the extension's.

use std::path::{Path, PathBuf};

/// The `speech` folders this program's bundle carries, RealSpeak's first;
/// none outside a macOS app or app extension.
pub fn speech_dirs() -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let Some(contents) = std::env::current_exe().ok().and_then(|e| contents_of(&e)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for res in [contents.join("Resources"), contents.join("PlugIns/TTSVoice.appex/Contents/Resources")] {
        for pack in ["rs", "ss"] {
            let d = res.join("speech").join(pack);
            if d.is_dir() {
                out.push(d);
            }
        }
    }
    out
}

/// `X/Contents` for `X/Contents/MacOS/<exe>`.
fn contents_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents").then(|| contents.to_path_buf())
}
