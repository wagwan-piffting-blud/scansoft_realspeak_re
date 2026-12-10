//! The voice files, compiled in: [`RS`] and [`SS`], each holding the voices
//! `SSRSNG_BAKE` named (see `build.rs`), and [`LISTS`], every voice's file
//! list, so a voice brought as a folder can be checked for what it needs.

pub type Tree = &'static [(&'static str, &'static [u8])];

include!(concat!(env!("OUT_DIR"), "/voice.rs"));

pub fn bytes(t: Tree) -> usize {
    t.iter().map(|(_, b)| b.len()).sum()
}

/// The files the engine opens with `voice` (lower-case) of `pack` (`rs`,
/// `ss`), relative to `speech`, lower-case.
pub fn list(pack: &str, voice: &str) -> Option<&'static [&'static str]> {
    LISTS.iter().find(|l| l.0 == pack && l.1 == voice).map(|l| l.2)
}
