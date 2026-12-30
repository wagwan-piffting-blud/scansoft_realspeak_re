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
ss-rs-ng "Hello there."
ss-rs-ng --version realspeak --rate 3 "Hello there." hello.wav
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

The positionals are the text's words, then an output file when the last one is a single word
ending in `.wav`; with `--file` the output file can be the only one. With no output file the
speech plays. Options can go anywhere. `--rate`, `--pitch` and `--volume` take the scales
every ttsbuild engine's CLI shares.

| option | |
|---|---|
| `-o, --out <path>` | WAV output, as is a last word ending in `.wav`; `-` is standard output. With neither, the speech plays |
| `-f, --file <path>` | read the text from a file; `-` is standard input |
| `--speech <dir>` | the install's `speech` directory |
| `--version scansoft\|realspeak` | which engine, if not detected |
| `--voice <name\|dir\|id>` | one of the voices above, default Tom, a voice's folder, or a `--ttsvoice` id (`realspeak-samantha`, `scansoft-tom`) |
| `--rate <-10..10>` | speaking rate, 0 normal, 10 three times as fast, as far as `\rate=` goes (0.51× to 2.51×); or `--speed` |
| `--pitch <-10..10>` | taken, and does nothing: these voices have no pitch control |
| `--voices <dir>` | where else to look for a voice that is not built in; any number |
| `--volume <0-100>` | SAPI's volume, default 100. The engine gets 77/128 of it as `\vol=` (100 → 60), as the patched NextUp SAPI DLL sends it, so no voice clips (below) |
| `--engine-volume <0-100>` | the engine's own `\vol=` instead, unscaled. 100 is what the stock RealSpeak SAPI voice sends |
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
| `⎋\vol=60\` | volume from here on, on the engine's own scale (not scaled like `--volume`): 60 is the default |
| `⎋\pause=500\` | a pause, in ms |
| `⎋\p\` | a paragraph break |
| `⎋\tn=spell\` … `⎋\tn=normal\` | spell out what is between |
| `⎋/+t$.'me&I.to&U⎋/+` | a pronunciation in L&H phones: syllables split by `.`, a stressed one starting with `'` (the GUI's Phonetic Builder lists them) |

`\pitch=`, `\chr=` and `\s=` are accepted and dropped: these voices render the same bytes
with or without them.

### Volume

The engine's `\vol=` is not linear: each step of 20 near the top is about 6 dB. At its 100,
which the stock RealSpeak SAPI voice sends, most voices clip on most lines. NextUp's SAPI DLL
was patched locally (`rs_sapi5_solo_nextup.dll`, a `.vgain` section) to send
`volume × 77 / 128` instead, and `--volume` does the same. Over `oracle/corpus_en.txt` and
`corpus_wide.txt` (45 lines; Isabel and Paulina `corpus_es.txt`, 25):

| voice | lines clipping at engine 100 | samples at full scale | at engine 60 (`--volume 100`) |
|---|---|---|---|
| RealSpeak Tom | 45/45 | 14,008 | 0 |
| Samantha | 45/45 | 122,682 | 0 |
| Jill | 43/45 | 5,448 | 0 |
| Daniel | 45/45 | 19,877 | 0 |
| Emily | 45/45 | 173,075 | 0 |
| Karen | 27/45 | 386 | 0 |
| Lee | 43/45 | 4,363 | 0 |
| Isabel | 25/25 | 1,943 | 0 |
| Paulina | 13/25 | 151 | 0 |
| ScanSoft Tom | 45/45 | 150,194 | 0 |

The one `corpus_wide.txt` line that asks for `⎋\vol=100\` itself still clips.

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
above are searched too), speed and volume (SAPI's scale, as `--volume`; the Volume menu inserts
the engine's matching `\vol=`), menus that insert the control sequences above,
a Phonetic Builder, and Save to File (WAV 16/8-bit, A-law, µ-law, AU, raw). Each render runs in
a child process, so its audio is the same bytes the CLI writes for that text and those settings.

```text
cd gui
cargo tauri dev                                       # both Toms built in
pwsh -File build_targets.ps1                          # installers: Linux here, arm64 on the Pi, macOS on the Mac
pwsh -File build_targets.ps1 -Flavor voiceless        # no Tom inside: ss-rs-ng-voiceless_*
python3 tools/check_phonemes.py ../target/release/ss-rs-ng   # the builder's phones against the engine
```

The installers are an NSIS `.exe` and `.msi`, with the app's own `.exe` beside them as
`*-portable.exe` (Windows x64 and x86, built on Windows only), a `.deb`
and an `.AppImage` (Linux amd64 and arm64, glibc 2.35+), and a signed, notarized `.dmg`
(macOS universal, 11+).

## Updates

`ss-rs-ng --version` prints the release this binary is. `ss-rs-ng --check-update`
says whether a newer one is out, and `ss-rs-ng --update` downloads it, checks it
against the release's `SHA256SUMS` and puts it in place of the running binary.
It needs curl, which Windows 10 and later, macOS and Linux all have. Nothing
checks on its own; a binary in a folder you cannot write to needs `--update`
run with the rights to write there.

The ss-rs-ng app has an **Updates…** button beside **Defaults**: it shows the version
and checks on request, and the app looks once a day at launch unless its
checkbox is off. An installed copy (the setup .exe, the .msi, the macOS app, an
AppImage) asks, then downloads, verifies and installs the new release itself;
a voiceless one stays voiceless. A .deb install or the portable .exe offers the
release's page instead. How releases are numbered and checked:
[ttsbuild's calver/SPEC.md](https://github.com/wagwan-piffting-blud/ttsbuild/blob/main/calver/SPEC.md).

## System voices

The CLI and the app both answer `--ttsvoice` (ttsbuild's `ttsvoice/PROTOCOL.md`), which is how
the SAPI 5, macOS and speech-dispatcher front ends speak with ss-rs-ng:

```text
ss-rs-ng --ttsvoice voices [--voices <dir>]...
echo "Hello there." | ss-rs-ng --ttsvoice speak --voice realspeak-tom --wav > hello.wav
ss-rs-ng --ttsvoice serve [--voices <dir>]...
```

- **Voices:** those built in first (`realspeak-tom`, `scansoft-tom`), then every voice in the
  `--voices` folders, `$SSRSNG_VOICES`, `voices` beside the program, the user's voices folder
  and the vendor installs (`realspeak-isabel`, `scansoft-kyoko`). A voice of an engine build
  nothing was translated from keeps its version (`scansoft-4.0.0.6-felix`). One already
  listed, built in or from an earlier folder, is not listed again. Language, gender and age
  are the install headers'.
- **Audio:** 22,050 Hz; at rate 0 and volume 100, the bytes the CLI writes by default.
- **Rate** (−10 to 10) is the engine's `\rate=`, as near the protocol's speed as it goes:
  0.51× to 2.51× of normal, where the protocol asks ⅓× to 3×.
- **Volume** (0–100) scales the samples, with `\vol=` at its default 60 (`--volume 100`):
  `\vol=` is not linear.
- **Pitch** is ignored; the engine drops `\pitch=`.
- **Control sequences** in the text (ESC, `⎋`, `␛`) work as on the command line. Under
  `serve` they last only for their own request: the next one gets a fresh engine.

On macOS 13+, the release app's speech extension offers every voice the app lists as a system
voice, those in `~/Library/Application Support/ss-rs-ng/voices` included. The Windows
installers (per machine) register every voice the app lists at install time as a SAPI 5
voice: the x64 one for 64- and 32-bit programs, the x86 one for 32-bit programs. The `.deb`
registers them with speech-dispatcher for every user. On Windows and Linux, voices added later
are listed once you register again, as admin; on Linux, `--user` does it for yourself alone
and also picks up your own voices folder:

```text
regsvr32 "C:\Program Files\ss-rs-ng\sapi\ttsvoice-sapi-x64.dll"
C:\Windows\SysWOW64\regsvr32 "C:\Program Files\ss-rs-ng\sapi\ttsvoice-sapi-x86.dll"
sudo python3 /usr/lib/ss-rs-ng/ttsvoice-speechd.py install --system /usr/bin/ss-rs-ng-gui
python3 /usr/lib/ss-rs-ng/ttsvoice-speechd.py install --user /usr/bin/ss-rs-ng-gui
```

## Tracing unit selection

`ss-rs-ng-trace` (`crates/ss-rs-ng-trace`) shows which unit each half-phone got and why:
- **Per slot:** every candidate, its target cost and the sub-costs that make it up, its best
  path cost, and the join from its predecessor.
- **The path:** the one the search settled on.

It runs the voicefont, where unit selection lives, in the interpreter, hooked at the search
(`ssrs_re/notes/unit_trace.md`). The audio is byte-identical to an untraced run. It is not part
of the release builds.

It prints JSON (the same objects the MCP tools return); `--table` lines it up for reading:

```text
cargo build --release -p ss-rs-ng-trace
target/release/ss-rs-ng-trace "Hello world."                  # one row per half-phone, JSON
target/release/ss-rs-ng-trace --show <id> --slot 5            # one slot's candidates in full
target/release/ss-rs-ng-trace --version scansoft "Hello world." -o hello.wav
target/release/ss-rs-ng-trace --table "Hello world."
```

```text
trace 7f8f5dc6: RealSpeak 2006 Tom (RealSpeak 2006), 1 phrase(s), 64 slots, 2.57 s
   k ph slot   phone ipa     unit        pos   len    target      join      f0   rank  cont
  21  0   22     f l f     160934   11614200   395     89624    514000       0   1/33
  22  0   23     f r f     167521   92880236   600    207432    274000       0  16/32
  23  0   24     A l ɑ     119198   92880836   635    226785     40000   40000   5/18  =
  24  0   25     A r ɑ     122107   28295379   524    130252    600000       0   5/24
```

How to read it:
- **phone:** the L&H+ symbol the engine's phonetic input (`⎋/+…⎋/+`) takes for it, then the
  half (`l` or `r`). JSON also has `ipa`, and `code`, the engine's own byte.
- **pos / len:** where the unit is in the voice data.
- **rank:** where its target cost ranks among the slot's candidates.
- **`=`:** the join continues the same recording.
- **f0:** the part of `join` that is RealSpeak's F0 term: on a vowel's left half, a penalty
  on the pitch step from the unit before. It is the only term RealSpeak adds to a contiguous
  join, so a `=` row's join is its f0. ScanSoft has no such term (`-`).
- **penalty:** the part of `join` that is one of ScanSoft's 50,000 penalties: leaving a right
  half the engine marks (on any join), or between non-contiguous units the predecessor's flags
  mark. It is the only cost ScanSoft adds to a contiguous join, so a `=` row's join is its
  penalty. RealSpeak has none (`-`).
- **Costs:** the engine's integers, where 1.0 = 100,000.

Traces are kept as JSON in `~/.cache/ss-rs-ng-trace` (`$SSRSNG_TRACE_CACHE`).

The same tools are an MCP server, as Speechify's `spfy_mcp.py` is:

```text
claude mcp add ss-rs-ng-trace -- /home/wags/Documents/ssrs_re/ss-rs-ng/target/release/ss-rs-ng-trace --mcp
```

Its tools:

| tool | what it does |
|---|---|
| `trace` | trace a text |
| `trace_rows` | page a stored trace |
| `trace_slot` | one slot's candidates and sub-costs |
| `trace_diff` | where two runs part: two ids, or one text with two option sets |
| `trace_list` | the stored traces |
| `voices` | the voices ss-rs-ng can find |
| `locate` | the same Tom unit in Speechify 3.0.5, ScanSoft 2004 and RealSpeak 2006 (below) |

Only voicefont builds with known hooks can be traced: RealSpeak 2006 Tom and ScanSoft 2004
Tom. Every voicefont is its own build, so any other voice gets an error naming its sha256.

### The unit inventory, and one Tom across three databases

`--units` writes a voice's whole unit inventory as TSV, read from the search context the
first time the voicefont scores a slot: each unit's phone and half (from the triphone
candidate lists), and its position and length in the voice data (0.1 ms ticks):

```text
target/release/ss-rs-ng-trace --units --version realspeak -o realspeak_units.tsv   # 420,109 units
target/release/ss-rs-ng-trace --units --version scansoft -o scansoft_units.tsv     # 323,921 units
```

Both Toms and Speechify 3.0.5's Tom were cut from the same studio recordings with the same
segmentation, and both voice data files hold those recordings in Speechify's order, as speech
chunks joined by 30 ms spacers. The Speechify repo's `python -m viz.unitmap build` aligns the
three into one map (`~/.local/share/tom-unitmap`, or `$TOM_UNITMAP`), and the `locate` tool
answers from it: give `system` and `uid` (a trace row's `unit`), or `recording` and `t_ms`, and
it returns that unit's twin in each database (same phone and half, overlapping by IoU ≥ 0.5),
each with its uid, recording, time in the recording and length. Speechify's `spfy-trace`
server has the same tool, with the same JSON (`viz/check_unitmap.py` checks the two agree).
Layout and method: `ssrs_re/notes/unit_trace.md`, "Unit inventory".

### The whole voice data, decoded by the engine's own reader

`--decode-corpus -o out.wav` decodes a voice's whole `.dat` the way the synthesizer reads a unit:
`synth_155mrf22`'s `FUN_10005b60(obj, pos, len)` (cold decoder, 6 lookback frames, the 40-sample
codec delay) and `FUN_10005c30(obj, &n, out)`, called from a probe in the interpreter once per
segment (one per run of contiguous units, to the next run's start). Sample k of the WAV
(22,050 Hz) is the engine's position k: 0.1 ms ticks convert as `FUN_10003550` does,
`q31(t, 0x1a3d70a4) + 2t`. `--jobs N` (default 8) splits the segments over N engines; every
segment starts cold, so the output is byte-identical to one engine's. `<out>.json` beside it
records the segments and any short read (the last spacer can run past the end of the data).

```text
target/release/ss-rs-ng-trace --version realspeak --decode-corpus -o realspeak_tom_full.wav   # 4:58:40, ~5 min
target/release/ss-rs-ng-trace --version scansoft --decode-corpus -o scansoft_tom_full.wav     # 4:04:18, ~4 min
```

Every run a real render played matches this audio at NCC 1.00000 with gain 0.5 (the engine's
volume); the residual is int16 rounding (median 68.5 dB RealSpeak, 71.5 dB ScanSoft).
`codsb_dump`'s whole-corpus WAVs sit 40 samples early (the codec delay) and differ from the
engine by 16.6 dB SNR (correlation 0.99). The Speechify repo's reverse tracer reads these
decodes (`viz/tools/reverse/engines.py`) so Tom's traces can find ScanSoft and RealSpeak units.

### Phone names

Both Toms' voicefonts list the same 46 phone bytes, with rows of class letters beside them
(vowel or consonant, manner, voicing; `notes/unit_trace.md`). Each byte was named by tracing
the L&H+ symbol's phonetic input, or words that produce it:

| byte | L&H+ | IPA | | byte | L&H+ | IPA | | byte | L&H+ | IPA |
|---|---|---|---|---|---|---|---|---|---|---|
| `C` | `t&S` | tʃ | | `R` | `r6` | ɾ (butter) | | `a` | `A` | ɑ (hot) |
| `G` | `d&Z` | dʒ | | `L` | `l=` | l̩ (little) | | `A` | `O` | ɔ (law) |
| `N` | `nK` | ŋ | | `0xa4` | `n=` | n̩ (button) | | `0x91` | `@` | æ |
| `r` | `R+` | ɹ | | `0x8b` | `i0` | ɨ (roses, the) | | `e` | `E0R+` | ɝ |
| `J` | `e&I` | eɪ | | `Y` | `a&I` | aɪ | | `y` | `O&I` | ɔɪ |
| `O` | `o&U` | oʊ | | `@` | `a&U` | aʊ | | `#` | `#` | silence |

Every other byte is its own L&H+ symbol (`D` ð, `T` θ, `^` ʌ, `$` ə, …). Syllabic n and l have no
phonetic-input symbol, so they are named in X-SAMPA. `q` is in the inventory but never came out
of the US English front end, so it has no IPA.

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
