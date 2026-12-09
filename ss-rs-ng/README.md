# ss-rs-ng

The **ScanSoft 2004** (NextUp) and **RealSpeak Solo v4 2006** text-to-speech engines, voice
**Tom**, as one native program for Windows, Linux and macOS.

It is not a re-voicing or an imitation:
- the vendor's x86 code was translated instruction for instruction into Rust;
- its output is **byte-identical** to the original engine;
- no vendor DLL is executed, and nothing Windows-only is needed at run time.

```text
ss-rs-ng --version realspeak "Hello there." hello.wav
ss-rs-ng "Hello there." -o hello.wav --speech ..\RealSpeak\speech
ss-rs-ng --file script.txt out.wav --speech ../ScanSoft/speech
echo "Spoken to standard output." | ss-rs-ng -f - -o - --speech ../RealSpeak/speech > out.wav
ss-rs-ng --serve --speech ../RealSpeak/speech < requests.tsv
```

## You (may) need the voice data

Tom ships by default (hence the large binary sizes), but other voices (such as Samantha, Jill, or other language voices like Kyoko, Narae, etc.) are not included, and are **officially unsupported in this re-implementation (for now)**. The engine needs its `speech` directory, which is usually installed in `C:\Program Files (x86)\NextUp-ScanSoft\speech` for ScanSoft 2004 or `C:\Program Files (x86)\ScanSoft\RealSpeakSolov4\speech` for RealSpeak 2006. You can specify it with `--speech <dir>`. The engine will not run without it on un-bundled builds. The engine will only run with Tom's files.

## Options

The positionals are `"text" [out.wav]`, or only `[out.wav]` with `--file`. Options can go
anywhere.

| option | |
|---|---|
| `-o, --out <path>` | WAV output, the same as the last positional; `-` is standard output. Default `speech.wav` |
| `-f, --file <path>` | read the text from a file; `-` is standard input |
| `--speech <dir>` | the install's `speech` directory |
| `--version scansoft\|realspeak` | which engine, if not detected |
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
speaks at roughly 20× real time. Most of the load is the engine reading its whole lexicon
(19 MB RealSpeak, 37 MB ScanSoft); built-in voice data is prefetched in bulk before it is
copied.

The first run of a new binary can take noticeably longer, because the OS checks the
executable (Windows Defender, macOS code-signature assessment, a few seconds for the 360 MB
universal binary). The same thing happens when it runs from a network share, where every page
the engine touches crosses the network. Copy the binary to a local disk.

## Desktop app

`gui/` is a Tauri 2 app over the same engine: a text box, the voice (built in, or an install
picked with **Voice Files…**), speed and volume, menus that insert the control sequences above,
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

`speech/rs` and `speech/ss` hold the files each engine opens (`xlate/<pack>_files.txt`) out of
the RealSpeak Solo v4 and NextUp ScanSoft installs, 166 MB in all; each is a `--speech` folder
in its own right, and renders the same bytes as the whole install. The build bakes them in.
`python3 tools/speech_subset.py --pack rs --from <install>/speech` makes one again.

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
| `tools\cli_check.py` | the program itself, one-shot and `--serve`, from disk and built in |
| `gui/tools/check_phonemes.py` | each of the builder's 40 phones, in an example word, renders the same bytes as the word itself, in both engines |

## License

GPL-3 for this code. The voices and the engine they came from belong to their respective owners. The engine is a derivative work of the vendor's x86 code, which is not officially open source. The engine is provided for personal use only.
