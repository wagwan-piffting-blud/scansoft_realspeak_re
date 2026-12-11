# ss-rs-ng

The **ScanSoft 2004** (NextUp) and **RealSpeak Solo v4 2006** text-to-speech engines, as one
native program for Windows, Linux and macOS: both Toms, and RealSpeak's Samantha, Jill,
Daniel, Emily, Karen, Lee, Isabel and Paulina.

It is not a re-voicing or an imitation:
- the vendor's x86 code was translated instruction for instruction into Rust, and a voice
  nobody translated runs through an interpreter with the same semantics;
- its output is **byte-identical** to the original engine;
- no vendor DLL is executed natively, and nothing Windows-only is needed at run time.

```text
ss-rs-ng --version realspeak "Hello there." hello.wav
ss-rs-ng --voice Isabel --voices ~/voices "Hola, ¿cómo estás?" hola.wav
ss-rs-ng "Hello there." -o hello.wav --speech ..\RealSpeak\speech
ss-rs-ng --file script.txt out.wav --speech ../ScanSoft/speech
echo "Spoken to standard output." | ss-rs-ng -f - -o - --speech ../RealSpeak/speech > out.wav
ss-rs-ng --serve --speech ../RealSpeak/speech < requests.tsv
```

## Voices

| `--voice` | engine | language |
|---|---|---|
| Tom | RealSpeak 2006 and ScanSoft 2004 | US English |
| Samantha, Jill | RealSpeak 2006 | US English |
| Daniel, Emily | RealSpeak 2006 | UK English |
| Karen, Lee | RealSpeak 2006 | Australian English |
| Isabel | RealSpeak 2006 | Castilian Spanish |
| Paulina | RealSpeak 2006 | Mexican Spanish |

Each renders the same bytes as the real engine (`tools/voice_gate.py`).

### Any other voice

A voice whose DLLs were never translated still runs: point `--speech` (or `--voices`, or the
GUI's **Voice Files…**) at its install, and give its name. The program reads the voice's
name, language and code page from the install's headers (`rssolov4/<lang>/*.hdr`), loads its
DLLs at run time, and runs their x86 through an interpreter that gives every instruction the
translation's semantics, so the audio is still the real engine's, byte for byte. Only the
voice's own modules are interpreted (its voicefont, its language's front end), each instruction
decoded once and cached by address; the engine and the synthesizer stay translated, so it
speaks at about 20× real time instead of 70×.

```text
ss-rs-ng --speech ../ScanSoft/speech --voice Kyoko "こんにちは。今日はいい天気ですね。" kyoko.wav
ss-rs-ng --speech ../ScanSoft/speech --voice Narae "안녕하세요. 오늘 날씨가 좋네요." narae.wav
```

That is how the 2004 install's Japanese Kyoko and Korean Narae speak, both identical to the real
engine (`oracle/corpus_ja.txt`, `oracle/corpus_ko.txt`), with their text converted to code pages
932 and 949. A voicefont or front end of another build than the one translated runs the same way.

An install whose engine is itself another build runs wholly in the interpreter, at about 6×
real time. NextUp shipped each voice with the engine current at the time, so its installs come
in more builds than the two translated: Canadian French Felix brings ScanSoft 4.0.0.6 (2005),
whose `ssft_ttsInitialize` wants the folder above `speech`. It speaks identically to its own
engine (`oracle/corpus_fr.txt`, 12/12, and 20/20 in English); every RealSpeak module forced
through the interpreter does too. `-V --voices <dir>` lists such a voice with its engine's
version (`Felix (ScanSoft 4.0.0.6)`). A module that imports a C library function with no
stand-in here is refused, and the message names it.

## You (may) need the voice data

Both Toms ship inside the program (hence the large binary sizes), and with them both engines.
Every other voice is yours to bring, as a folder of its own files; the engine built in speaks
it:

| voice | its files |
|---|---|
| Samantha, Jill | `vf_<voice>_full.dll`, `us_<voice>_full.dat`, `vf_<voice>_full_155mrf22_270_06.dat` |
| Daniel, Emily | the same three, plus `g2p_eng.dll` and `stdpp_eng.dll` |
| Karen, Lee | the same three, plus `g2p_ena.dll` and `stdpp_eng.dll` |
| Isabel | the same three, plus `g2p_spe.dll` and `stdpp_spe.dll` |
| Paulina | the same three, plus `g2p_spm.dll` and `stdpp_spm.dll` |

They come from a RealSpeak Solo v4 install (`components/voicefont`, `components/data`,
`components/g2p`, `components/pp`); `python3 tools/voice_folder.py --voice isabel --from <install>/speech --to <folder>`
copies them out. A voice is looked for, by name, in:
1. `--voices <dir>` (any number), each holding voices' folders, installs, or both, up to 8
   levels down (a whole `Program Files (x86)` works);
2. `$SSRSNG_VOICES` (a path list);
3. `voices` beside the program;
4. your own voices folder: `~/.local/share/ss-rs-ng/voices` (Linux),
   `~/Library/Application Support/ss-rs-ng/voices` (macOS), `%APPDATA%\ss-rs-ng\voices`
   (Windows);
5. the vendor installs: `C:\Program Files (x86)\ScanSoft\RealSpeakSolov4\speech` (RealSpeak
   2006) and `C:\Program Files (x86)\NextUp-ScanSoft\speech` (ScanSoft 2004).

`--voice` also takes a voice's folder itself, and `-V` lists what each place holds, and any
install whose engine is a build nothing was translated from. Each install is taken on its own,
with every voice its headers name; a loose voice's file is found by its name, the copy nearest
its voicefont DLL first. A voicefont DLL that is not the build this was translated from runs
from its install through the interpreter, or is passed over in a loose folder. `--speech
<dir>` still runs everything from a whole install instead.

## Options

The positionals are `"text" [out.wav]`, or only `[out.wav]` with `--file`. Options can go
anywhere.

| option | |
|---|---|
| `-o, --out <path>` | WAV output, the same as the last positional; `-` is standard output. Default `speech.wav` |
| `-f, --file <path>` | read the text from a file; `-` is standard input |
| `--speech <dir>` | the install's `speech` directory |
| `--version scansoft\|realspeak` | which engine, if not detected |
| `--voice <name\|dir>` | one of the voices above, default Tom, or a voice's folder |
| `--voices <dir>` | where else to look for a voice that is not built in; any number |
| `--volume <0-100>` | default: what the installed SAPI voice uses (RealSpeak 100, ScanSoft 60), so output matches it |
| `--speed <1-100>` | speaking rate, the engine's `\rate=`: 50 is the voice as recorded, 100 about 2.5× as fast, 1 about half speed |
| `--raw` | headerless 16-bit mono PCM |
| `--serve` | keep the engine warm. One request per input line, `<out path><TAB><text>`; one `ok …` or `error …` line per reply |
| `-q`, `-V`, `-h` | quiet; version and what is built in; help |

Text is UTF-8, or Latin-1 if it is not valid UTF-8. It is passed to the engine as
Windows-1252. The engine's own control sequences pass through, for example `ESC \pause=500\`.
`⎋` (U+238B) and `␛` (U+241B) are taken as ESC, so they can be typed:

| sequence | effect (both engines) |
|---|---|
| `⎋\rate=70\` | speaking rate from here on, 1–100, 50 normal |
| `⎋\rate_wpm=200\` | the same as words per minute, 1–1000 |
| `⎋\vol=60\` | volume from here on, 0–100 |
| `⎋\pause=500\` | a pause, in ms |
| `⎋\p\` | a paragraph break |
| `⎋\tn=spell\` … `⎋\tn=normal\` | spell out what is between |
| `⎋/+t$.'me&I.to&U⎋/+` | a pronunciation in L&H phones: syllables split by `.`, a stressed one starting with `'` (the GUI's Phonetic Builder lists them) |

`\pitch=`, `\chr=` and `\s=` are accepted and dropped: these voices render the same bytes
with or without them.

## Speed

On a desktop the engine is ready in 0.03–0.04 s, or about 0.05 s with a cold file cache, and
speaks at roughly 70× real time. Most of the load is the engine reading its whole lexicon
(19 MB RealSpeak, 37 MB ScanSoft); built-in voice data is prefetched in bulk before it is
copied.

The first run of a new binary can take noticeably longer, because the OS checks the
executable (Windows Defender, macOS code-signature assessment, a few seconds for the 360 MB
universal binary). The same thing happens when it runs from a network share, where every page
the engine touches crosses the network. Copy the binary to a local disk.

## Desktop app

`gui/` is a Tauri 2 app over the same engine: a text box, the voice (built in, or an install
picked with **Voice Files…**: any folder holding voices' folders or installs; the places
above are searched too), speed and volume, menus that insert the control sequences above,
a Phonetic Builder, and Save to File (WAV 16/8-bit, A-law, µ-law, AU, raw). Each render runs in
a child process, so its audio is the same bytes the CLI writes for that text and those settings.

```text
cd gui
cargo tauri dev                                       # both Toms built in
pwsh -File build_targets.ps1                          # installers: Linux here, arm64 on the Pi, macOS on the Mac
pwsh -File build_targets.ps1 -Flavor voiceless        # no Tom inside: ss-rs-ng-voiceless_*
python3 tools/check_phonemes.py ../target/release/ss-rs-ng   # the builder's phones against the engine
```

The installers are an NSIS `.exe` and `.msi` (Windows x64, built on Windows only), a `.deb`
and an `.AppImage` (Linux amd64 and arm64, glibc 2.35+), and a signed, notarized `.dmg`
(macOS universal, 11+).

## Building

```text
git submodule update --init                           # ttsbuild/
cargo build -p ss-rs-ng --release                     # both Toms built in (about 190 MB)
SSRSNG_BAKE=none cargo build -p ss-rs-ng --release    # none: needs --speech at run time
pwsh -File build_targets.ps1 -Check
```

`speech/rs` and `speech/ss` hold the files each Tom opens (`xlate/<pack>_tom_files.txt`) out of
the RealSpeak Solo v4 and NextUp ScanSoft installs, 166 MB in all; each is a `--speech` folder
in its own right, and renders the same bytes as the whole install. The build bakes them in.

Every voice has its list, `xlate/<pack>_<voice>_files.txt`. `SSRSNG_BAKE` takes voices
(`rs:isabel`, `rs:*` for every RealSpeak voice; a bare `rs` or `ss` is that engine's Tom), and
`SSRSNG_RS_SPEECH` / `SSRSNG_SS_SPEECH` (relative to `ss-rs-ng`) say where their files are:

```text
SSRSNG_BAKE=rs:tom,rs:isabel,rs:paulina,ss SSRSNG_RS_SPEECH=../RealSpeak/speech cargo build -p ss-rs-ng --release
python3 tools/speech_subset.py --pack rs --voices tom,isabel --from ../RealSpeak/speech   # into speech/rs
```

A new voice of a translated engine takes its DLLs into the pack, a list, and the gate:

```text
python3 tools/x86xlate.py add --pack rs components/g2p/g2p_spe.dll components/pp/stdpp_spe.dll components/voicefont/vf_isabel_full.dll
python3 tools/x86xlate.py translate --pack rs
cargo run -p xtask --release -- files --pack rs --voice Isabel --language Spanish --corpus oracle/corpus_es.txt
python3 tools/voice_gate.py --voice Isabel --corpus oracle/corpus_es.txt
```

and a line in `VOICES` (`crates/ss-rs-ng/src/lib.rs`) and `tools/voice_gate.py`'s `LANGUAGE`.

`build_targets.ps1` and `build_macos.sh` hold what is ss-rs-ng's own and load the steps every
engine shares from [ttsbuild](https://github.com/wagwan-piffting-blud/ttsbuild), a submodule
at `ttsbuild/`, whose README has the one-time setup (pwsh, xwin, Wine, qemu-user). They build
for 8 targets and, with `-Check`, require every binary to render the same bytes:
- Windows x64 and x86 (MSVC, static CRT, linked on Linux)
- Linux amd64, x86, arm64, armv7 and armv6 (static musl)
- macOS universal (on a Mac over ssh, `build_macos.sh`)

CI (`.github/workflows/build.yml` at the repo root, ttsbuild's `engine.yml`) builds all 8 and
the GUI's installers on every push, each with both Toms, runs the check, and releases every
push to `main` as `vYYYY.MM.DD`.

The generated engine is split into crates (`crates/ss-rs-ng-eng/parts/<pack>_p<k>`, 12 for
RealSpeak and 4 for ScanSoft, `PARTS` in `tools/x86xlate.py`) so they compile in parallel; a
release build of the CLI takes about 1.5 minutes. Calls between parts go through exported
symbols. Instruction helpers in `ss-rs-ng-xrt` that the generated code calls with constant
arguments need `#[inline]`, or every call crosses a crate boundary: `Cpu::shift` alone made
synthesis 2× slower.

The generated engine is checked in. Regenerating it needs the vendor DLLs and Python:
`python tools\x86xlate.py manifest` (needs the oracle), then
`python tools\x86xlate.py translate --pack rs|ss`.

## How it was checked

Every step is gated against the step before; `PLAN.md` has the details.

| step | what it shows |
|---|---|
| `oracle\` | the vendor engine, run natively and under an x86 interpreter: identical |
| `xtask opgate` | every instruction helper against the interpreter, on 50 million random states |
| `tools\xlate_cover.py` | every instruction the engine executes is translated |
| `xtask engcorpus` | the Rust engine against the real one on 45 sentences per engine, byte for byte, also as a 32-bit build |
| `tools/voice_gate.py` | every voice against the real engine (`oracle/native`, under Wine), byte for byte: the English voices on 45 sentences, Isabel and Paulina on 25 Spanish ones (`oracle/corpus_es.txt`), Kyoko and Narae (interpreted) on 10 each, Felix on his own 2005 engine (all interpreted) on 12 French and 20 English; `--speech` any install, `--language` for a voice it does not list |
| `SSRSNG_INTERPRET=vf_isabel_full,g2p_spe,stdpp_spe` | loads translated modules as foreign anyway, so `voice_gate.py` holds the interpreter to the real engine: 185/185 lines for Isabel, Paulina, Daniel, Karen and Samantha, the synthesizer included; all 29 RealSpeak modules at once, Daniel 20/20 |
| `tools\cli_check.py` | the program itself, one-shot and `--serve`, from disk and built in |
| `gui/tools/check_phonemes.py` | each of the builder's 40 phones, in an example word, renders the same bytes as the word itself, in both engines |

## License

GPL-3 for this code. The voices and the engine they came from belong to their respective owners. The engine is a derivative work of the vendor's x86 code, which is not officially open source. The engine is provided for personal use only.
