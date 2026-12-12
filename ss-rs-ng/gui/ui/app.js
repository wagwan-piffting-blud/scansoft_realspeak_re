// ss-rs-ng front end: the text box, the voice and its controls,
// Speak/Pause/Continue + Stop, Save to File, the control-sequence menus and
// the Phonetic Builder. Synthesis is the Rust side's `speak` / `save`; this
// only edits text and plays the WAV.
//
// Control sequences are written as the engine takes them, with the ESC
// character shown as ⎋ (U+238B): the Rust side sends ⎋ as ESC. ␛ (U+241B)
// works too, but most fonts draw it too small to read.

"use strict";

const { invoke } = window.__TAURI__.core;
const dialog = window.__TAURI__.dialog;

const $ = (id) => document.getElementById(id);
const text = $("text");
const sourceSel = $("source");
const formatSel = $("format");
const speakBtn = $("speakBtn");
const stopBtn = $("stopBtn");
const saveBtn = $("saveBtn");
const spinner = $("spinner");
const status = $("status");

const ESC = Phonemes.ESC;

// The loaded audio and the request it was made from. Speak replays or resumes
// it while they still match, and re-synthesizes once they don't.
let audio = null;
let audioKey = null;
let playback = "idle"; // idle | playing | paused
let busy = false;
let ready = false;

// What `sources` found: { pack, voice, label, path, volume, phonetic }.
let sources = [];
let defaultSpeed = 50;

// [value, label, extension] for Save to File; the values are formats::encode's.
const FORMATS = [
    ["wav", "WAV, 16-bit", "wav"],
    ["wav8", "WAV, 8-bit", "wav"],
    ["alaw-wav", "WAV, A-law", "wav"],
    ["mulaw-wav", "WAV, µ-law", "wav"],
    ["au", "AU, µ-law", "au"],
    ["pcm", "Raw 16-bit PCM", "pcm"],
    ["alaw", "Raw A-law", "alaw"],
    ["mulaw", "Raw µ-law", "ulaw"],
];

function stored(key, def) {
    try {
        const v = localStorage.getItem("ssrsng." + key);
        return v === null ? def : JSON.parse(v);
    } catch {
        return def;
    }
}

function store(key, v) {
    try {
        localStorage.setItem("ssrsng." + key, JSON.stringify(v));
    } catch {
        // private window or blocked storage: settings just aren't remembered
    }
}

// ------------------------------------------------------------------- voices

const sourceKey = (s) => `${s.pack}|${s.voice}|${s.path || ""}`;
const current = () => sources[sourceSel.selectedIndex] || null;
// The builder's phones are US English, checked against that front end only.
const phoneticOk = () => Boolean(current() && current().phonetic);

// The folders the user picked, kept between runs.
let picked = stored("dirs", []);

async function loadSources(select = null) {
    const r = await invoke("sources", { dirs: picked });
    sources = r.list;
    sourceSel.replaceChildren(...sources.map((s) => new Option(s.label, sourceKey(s))));
    // The first voice found in the picked folder, or below it.
    const within = (s) => s.path && (s.path === select || s.path.startsWith(select + "/") || s.path.startsWith(select + "\\"));
    const want = stored("source", "");
    const k = select ? sources.findIndex(within) : sources.findIndex((s) => sourceKey(s) === want);
    sourceSel.selectedIndex = k >= 0 ? k : 0;
    ready = sources.length > 0;
    sourceSel.disabled = !ready;
    onSourceChange();
    return r.rejected;
}

function onSourceChange() {
    const s = current();
    if (s) {
        store("source", sourceKey(s));
        setValue(VOLUME, stored(`level.${s.pack}`, s.volume));
    }
    $("phonemesBtn").disabled = !phoneticOk();
    $("phonemesBtn").title = phoneticOk() ? "" : "The builder's phones are US English: Tom, Samantha and Jill";
    refreshTransport();
}

sourceSel.addEventListener("change", onSourceChange);

$("addBtn").addEventListener("click", async () => {
    const dir = await dialog.open({
        directory: true,
        multiple: false,
        title: "A RealSpeak Solo v4 or ScanSoft 2004 install, or its speech folder",
    });
    if (!dir) {
        return;
    }
    if (!picked.includes(dir)) {
        picked = [dir, ...picked];
    }
    const rejected = await loadSources(dir);
    const mine = rejected.find((e) => e.startsWith(dir));
    if (mine) {
        picked = picked.filter((d) => d !== dir);
        showStatus(mine, true);
    } else {
        showStatus(`Voice: ${current().label}`);
    }
    store("dirs", picked);
});

// ------------------------------------------------------------------ settings

// Speed is the engine's \rate=, 1 to 100 with 50 the voice as recorded.
// Volume is SAPI's 0 to 100; the engine gets 77/128 of it as \vol= (stored as
// level.*: volume.* held the engine's own value).
const SPEED = { key: "speed", min: 1, max: 100 };
const VOLUME = { key: "volume", min: 0, max: 100 };
const engineVolume = (v) => (Math.min(100, v) * 77) >> 7;

const clamp = (v, s) => Math.min(s.max, Math.max(s.min, Math.round(v)));
const slider = (key) => Number($(key).value);

function setValue(s, v) {
    v = clamp(v, s);
    $(s.key).value = v;
    $(s.key + "N").value = v;
    if (s === SPEED) {
        store("speed", v);
    } else if (current()) {
        store(`level.${current().pack}`, v);
    }
    refreshTransport();
}

for (const s of [SPEED, VOLUME]) {
    const range = $(s.key);
    const num = $(s.key + "N");
    range.addEventListener("input", () => setValue(s, Number(range.value)));
    // Unparseable input snaps back; out-of-range input clamps.
    num.addEventListener("change", () => {
        const v = Number(num.value);
        setValue(s, Number.isFinite(v) && num.value.trim() !== "" ? v : Number(range.value));
    });
}

for (const [value, label] of FORMATS) {
    formatSel.append(new Option(label, value));
}
formatSel.value = stored("format", "wav");
formatSel.addEventListener("change", () => store("format", formatSel.value));

$("defaultsBtn").addEventListener("click", () => {
    setValue(SPEED, defaultSpeed);
    if (current()) {
        setValue(VOLUME, current().volume);
    }
});

function request(t) {
    const s = current();
    return {
        text: t,
        pack: s ? s.pack : "",
        voice: s ? s.voice : "",
        codepage: s ? s.codepage : 1252,
        path: s ? s.path : null,
        speed: slider("speed"),
        volume: slider("volume"),
    };
}

// ----------------------------------------------------------------- transport

function requestKey(t) {
    return JSON.stringify(request(t));
}

function setPlayback(p) {
    playback = p;
    refreshTransport();
}

function refreshTransport() {
    const stale = audioKey !== requestKey(text.value.trim());
    speakBtn.textContent = playback === "playing" ? "Pause"
        : playback === "paused" && !stale ? "Continue" : "Speak";
    stopBtn.disabled = playback === "idle";
    speakBtn.disabled = saveBtn.disabled = busy || !ready;
}

function setBusy(b) {
    busy = b;
    spinner.hidden = !b;
    refreshTransport();
}

function showStatus(msg, isError = false) {
    status.textContent = msg;
    status.title = msg;
    status.classList.toggle("error", isError);
}

function describe(notes) {
    const parts = [`${notes.seconds.toFixed(2)} s of audio`];
    if (notes.unencodable.length) {
        const cp = current() ? current().codepage : 1252;
        parts.push(`not in Windows-${cp}, read as “?”: ` + notes.unencodable.join(" "));
    }
    return parts.join(" · ");
}

function stopAudio() {
    if (audio) {
        audio.pause();
        URL.revokeObjectURL(audio.src);
    }
    audio = null;
    audioKey = null;
}

async function speakText(t, preview = false) {
    stopAudio();
    setPlayback("idle");
    const req = request(t);
    const key = JSON.stringify(req);
    setBusy(true);
    try {
        let wav = await invoke("speak", { req });
        // raw bytes come back as an ArrayBuffer over the ipc: protocol, but as
        // a plain array of numbers if Tauri had to fall back to postMessage
        if (Array.isArray(wav)) {
            wav = new Uint8Array(wav);
        }
        const url = URL.createObjectURL(new Blob([wav], { type: "audio/wav" }));
        const a = new Audio(url);
        a.addEventListener("ended", () => {
            if (audio === a) {
                setPlayback("idle");
            }
        });
        audio = a;
        // a builder preview is not the document's audio
        audioKey = preview ? null : key;
        const notes = await invoke("notes");
        showStatus(describe(notes), notes.unencodable.length > 0);
        await a.play();
        setPlayback("playing");
    } catch (e) {
        showStatus(String(e), true);
    } finally {
        setBusy(false);
    }
}

async function speak() {
    if (busy || !ready) {
        return;
    }
    if (playback === "playing") {
        audio.pause();
        setPlayback("paused");
        return;
    }
    const t = text.value.trim();
    if (!t) {
        return;
    }
    if (audio && audioKey === requestKey(t)) {
        if (playback === "idle") {
            audio.currentTime = 0;
        }
        await audio.play();
        setPlayback("playing");
        return;
    }
    if (await confirmMarkup(t, "Speak")) {
        await speakText(t);
    }
}

function stop() {
    if (audio) {
        audio.pause();
        audio.currentTime = 0;
    }
    setPlayback("idle");
}

async function save() {
    const t = text.value.trim();
    if (busy || !ready || !t || !(await confirmMarkup(t, "Save"))) {
        return;
    }
    const fmt = FORMATS.find((f) => f[0] === formatSel.value) || FORMATS[0];
    const path = await dialog.save({
        defaultPath: `tom.${fmt[2]}`,
        filters: [{ name: fmt[1], extensions: [fmt[2]] }],
    });
    if (!path) {
        return;
    }
    setBusy(true);
    try {
        const notes = await invoke("save", { req: request(t), path, format: fmt[0] });
        showStatus(`Saved ${path.split(/[\\/]/).pop()} · ` + describe(notes), notes.unencodable.length > 0);
    } catch (e) {
        showStatus(String(e), true);
    } finally {
        setBusy(false);
    }
}

speakBtn.addEventListener("click", speak);
stopBtn.addEventListener("click", stop);
saveBtn.addEventListener("click", save);
text.addEventListener("input", refreshTransport);

// What each ⎋\name=value\ does in these engines, measured on both: the rest
// are taken and dropped without a word, which is worth knowing before a long
// render.
const ACTS = {
    rate: { range: [1, 100] },
    rate_wpm: { range: [1, 1000] },
    vol: { range: [0, 100] },
    pause: { range: [0, 10000000] },
    p: { bare: true },
    rst: { bare: true },
    tn: { values: ["spell", "normal"] },
    pos: { values: ["a", "j", "n", "r", "v", "@"] },
};
const DROPPED = ["pitch", "chr", "s", "voice", "domain", "prompt", "beep", "tone", "art", "audio", "pp", "mrk", "wait", "\""];

function tagProblems(t) {
    const out = [];
    for (let i = t.indexOf(ESC); i >= 0; i = t.indexOf(ESC, i + 1)) {
        const next = t[i + 1];
        if (next === "/" && t[i + 2] === "+") {
            continue;
        }
        if (next !== "\\") {
            out.push(`${ESC}${next || ""} — not a control sequence: one starts ${ESC}\\ or ${ESC}/+`);
            continue;
        }
        const close = t.indexOf("\\", i + 2);
        const body = close < 0 ? null : t.slice(i + 2, close);
        if (body === null || /\s/.test(body)) {
            out.push(`${t.slice(i, i + 16)}… — no closing \\`);
            continue;
        }
        const [name, value] = body.split(/=(.*)/s);
        const shown = `${ESC}\\${body}\\`;
        const rule = ACTS[name];
        if (!rule) {
            out.push(DROPPED.includes(name)
                ? `${shown} — has no effect on these voices and is dropped`
                : `${shown} — not a control sequence these engines know; it is dropped`);
            continue;
        }
        if (rule.bare && value !== undefined) {
            out.push(`${shown} — takes no value: ${ESC}\\${name}\\`);
        } else if (rule.range) {
            const n = Number(value);
            if (value === undefined || value === "" || !Number.isInteger(n)) {
                out.push(`${shown} — needs a whole number`);
            } else if (n < rule.range[0] || n > rule.range[1]) {
                out.push(`${shown} — the scale is ${rule.range[0]} to ${rule.range[1]}`);
            }
        } else if (rule.values && !rule.values.includes(value)) {
            out.push(`${shown} — takes ${rule.values.join(", ")}`);
        }
    }
    // The same tags typed without ⎋ are read aloud, backslashes and all.
    for (const m of t.matchAll(/(^|[^⎋])(\\(?:pause|rate|rate_wpm|vol|tn|pos)=[^\\\s]*\\|\\(?:p|rst)\\)/g)) {
        out.push(`${m[2]} — has no ${ESC} in front, so it is read aloud`);
    }
    return out;
}

// Sequences the engine would drop, garble or read aloud, before rendering.
async function confirmMarkup(t, verb) {
    const issues = [];
    const ph = Phonemes.documentProblems(t);
    if (ph.length) {
        issues.push((ph.length === 1 ? "A transcription would" : `${ph.length} transcriptions would`)
                    + " come out garbled:\n" + ph.slice(0, 6).join("\n") + (ph.length > 6 ? "\n…" : ""));
    }
    if (!phoneticOk() && Phonemes.elements(t).length) {
        issues.push(`The transcriptions are in US English phones, which ${current().voice} may not read as written.`);
    }
    const tags = tagProblems(t);
    if (tags.length) {
        issues.push(tags.slice(0, 6).join("\n") + (tags.length > 6 ? "\n…" : ""));
    }
    if (issues.length === 0) {
        return true;
    }
    return ask("Some control sequences won’t act as written", issues.join("\n\n"), `${verb} Anyway`);
}

function ask(title, body, okLabel) {
    const d = $("confirm");
    $("confirmTitle").textContent = title;
    $("confirmBody").textContent = body;
    $("confirmOk").textContent = okLabel;
    d.returnValue = "cancel";
    d.showModal();
    return new Promise((resolve) => {
        d.addEventListener("close", () => resolve(d.returnValue === "ok"), { once: true });
    });
}

// ------------------------------------------------------------------- editing

// execCommand keeps the insertion on the textarea's undo stack.
function replaceRange(start, end, str) {
    text.focus();
    text.setSelectionRange(start, end);
    if (!document.execCommand("insertText", false, str)) {
        text.setRangeText(str, start, end, "end");
    }
    refreshTransport();
}

// The space a sequence needs after it at `pos`, unless one is already there.
const spaceAt = (pos) => (pos >= text.value.length || /\s/.test(text.value[pos]) ? "" : " ");

// Insert at the caret, after any selection, set apart from the word before.
function insertAt(str) {
    const e = text.selectionEnd;
    const before = text.value.slice(0, e);
    const pad = before.length > 0 && !/\s$/.test(before) ? " " : "";
    replaceRange(e, e, pad + str + spaceAt(e));
}

// The selection, or the word the caret is in.
function selectionOrWord() {
    let { selectionStart: s, selectionEnd: e } = text;
    if (s === e) {
        while (s > 0 && !/\s/.test(text.value[s - 1])) {
            s--;
        }
        while (e < text.value.length && !/\s/.test(text.value[e])) {
            e++;
        }
    }
    return [s, e];
}

// \rate and \vol last until the next one, so a selection is wrapped and the
// slider's value restored after it.
function rangeTag(name, v, restore) {
    const { selectionStart: s, selectionEnd: e } = text;
    const open = `${ESC}\\${name}=${v}\\`;
    if (s === e) {
        replaceRange(s, s, open);
        return;
    }
    replaceRange(s, e, `${open}${text.value.slice(s, e)}${ESC}\\${name}=${restore}\\`);
}

function spellOut() {
    const [s, e] = selectionOrWord();
    if (s === e) {
        return;
    }
    replaceRange(s, e, `${ESC}\\tn=spell\\${text.value.slice(s, e)}${ESC}\\tn=normal\\`);
}

const insertEsc = () => replaceRange(text.selectionStart, text.selectionEnd, ESC);

// --------------------------------------------------------------------- menus

// A row is { label, run, off } or null for a separator.
const row = (label, run, off = false) => ({ label, run, off });

function levels(name, pairs, restore) {
    return pairs.map(([v, label]) => row(`${label} — ${v}`, () => rangeTag(name, v, restore())));
}

function menuRows(title) {
    switch (title) {
    case "Speed":
        return levels("rate", [[15, "Slowest"], [30, "Slow"], [40, "A little slower"],
                               [60, "A little faster"], [70, "Fast"], [85, "Fastest"]],
                      () => slider("speed"));
    case "Volume":
        return levels("vol", [[20, "Quietest"], [40, "Quiet"], [60, "Medium"],
                              [80, "Loud"], [100, "Loudest"]].map(([v, l]) => [engineVolume(v), l]),
                      () => engineVolume(slider("volume")));
    case "Pause":
        return [
            row(`Short (0.25 s)   ${ESC}\\pause=250\\`, () => insertAt(`${ESC}\\pause=250\\`)),
            row(`Medium (0.5 s)   ${ESC}\\pause=500\\`, () => insertAt(`${ESC}\\pause=500\\`)),
            row(`Long (1 s)   ${ESC}\\pause=1000\\`, () => insertAt(`${ESC}\\pause=1000\\`)),
            row(`Longer (2 s)   ${ESC}\\pause=2000\\`, () => insertAt(`${ESC}\\pause=2000\\`)),
            null,
            row(`Paragraph break   ${ESC}\\p\\`, () => insertAt(`${ESC}\\p\\`)),
        ];
    case "Read As":
        return [
            row(`Spell out   ${ESC}\\tn=spell\\ … ${ESC}\\tn=normal\\`, spellOut),
            null,
            row(`Insert ${ESC} (escape)   Ctrl/⌘ ⇧ E`, insertEsc),
        ];
    case "Phonetic":
        return [
            row(`Insert phonetic template   Ctrl/⌘ ⇧ T`, insertPhoneticTemplate, !phoneticOk()),
            row("Phonetic Builder…   Ctrl/⌘ ⇧ P", openBuilder, !phoneticOk()),
        ];
    }
    return [];
}

function closeMenus(except = null) {
    for (const ul of document.querySelectorAll(".menu ul")) {
        if (ul !== except) {
            ul.hidden = true;
        }
    }
}

function fillMenu(ul, title) {
    ul.replaceChildren();
    for (const r of menuRows(title)) {
        const li = document.createElement("li");
        if (r === null) {
            li.className = "sep";
        } else {
            const b = document.createElement("button");
            b.type = "button";
            b.textContent = r.label;
            b.disabled = r.off;
            b.addEventListener("click", () => {
                closeMenus();
                r.run();
            });
            li.append(b);
        }
        ul.append(li);
    }
}

for (const holder of document.querySelectorAll(".menu")) {
    const title = holder.dataset.title;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.textContent = title;
    btn.setAttribute("aria-haspopup", "true");
    const ul = document.createElement("ul");
    ul.hidden = true;
    // keep the textarea's selection: the menu must not take focus on press
    holder.addEventListener("mousedown", (e) => e.preventDefault());
    btn.addEventListener("click", () => {
        closeMenus(ul);
        if (ul.hidden) {
            fillMenu(ul, title);
        }
        ul.hidden = !ul.hidden;
    });
    holder.append(btn, ul);
}
document.addEventListener("mousedown", (e) => {
    if (!e.target.closest(".menu")) {
        closeMenus();
    }
});
document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
        closeMenus();
    }
});

// ------------------------------------------------------------------ phonetic

// A transcription replaces the word it stands for: the selection goes and
// the caret lands between the marks.
function insertPhoneticTemplate() {
    const { selectionStart: s, selectionEnd: e } = text;
    replaceRange(s, e, Phonemes.tag("") + spaceAt(e));
    const at = s + Phonemes.MARK.length;
    text.setSelectionRange(at, at);
}

// With the caret inside a transcription, the builder edits it; otherwise it
// inserts a new one in place of the selection, which is taken when the
// builder opens: by the time it closes the textarea has lost it.
let editing = null;
let target = [0, 0];

function elementAtCaret() {
    const { selectionStart: s, selectionEnd: e } = text;
    return Phonemes.elements(text.value).find((el) => el.closed && s >= el.phStart && e <= el.phStart + el.ph.length) || null;
}

const builder = $("builder");
const phField = $("phField");

function buildGrids() {
    for (const p of Phonemes.inventory) {
        const b = document.createElement("button");
        b.type = "button";
        b.title = `${p.code} as in “${p.example}” (${p.check})`;
        const i = p.example.toLowerCase().indexOf(p.sound);
        const ex = i < 0 ? p.example
            : `${p.example.slice(0, i)}<em>${p.example.slice(i, i + p.sound.length)}</em>`
              + p.example.slice(i + p.sound.length);
        b.innerHTML = `<b>${p.code.replace(/&/g, "&amp;")}</b><small>${ex}</small>`;
        b.addEventListener("click", () => appendPiece(p.code));
        builder.querySelector(`.grid[data-kind=${p.kind}]`).append(b);
    }
}

function appendPiece(piece) {
    phField.value = phField.value.trim() + piece;
    refreshBuilder();
    phField.focus();
}

// "." starts a syllable, "'" a stressed one; neither doubles up.
function newSyllable(stressed) {
    const cur = phField.value.trim();
    if (stressed) {
        appendPiece(cur === "" || cur.endsWith(".") ? "'" : cur.endsWith("'") ? "" : ".'");
    } else if (cur !== "" && !cur.endsWith(".") && !cur.endsWith("'")) {
        appendPiece(".");
    }
}

function refreshBuilder() {
    const ph = phField.value.trim();
    const issues = Phonemes.problems(ph);
    $("readsAs").textContent = ph && issues.length === 0 ? "Reads as:  " + Phonemes.respell(ph) : " ";
    const st = $("phStatus");
    if (!ph) {
        st.textContent = " ";
        st.classList.remove("bad");
    } else if (issues.length === 0) {
        st.textContent = `${Phonemes.pieces(ph).filter((x) => x !== "." && x !== "'").length} phones`;
        st.classList.remove("bad");
    } else {
        st.textContent = issues.join("; ") + " — the engine would garble the word";
        st.classList.add("bad");
    }
    $("phPreview").disabled = issues.length > 0 || !ready;
    $("phCommit").disabled = issues.length > 0;
}

function openBuilder() {
    if (builder.open || !phoneticOk()) {
        return;
    }
    editing = elementAtCaret();
    target = [text.selectionStart, text.selectionEnd];
    phField.value = editing ? editing.ph : "";
    $("phCommit").textContent = editing ? "Update" : "Insert";
    refreshBuilder();
    builder.showModal();
    phField.focus();
}

function commitBuilder() {
    const ph = phField.value.trim();
    if (Phonemes.problems(ph).length > 0) {
        return;
    }
    builder.close();
    if (editing) {
        replaceRange(editing.phStart, editing.phStart + editing.ph.length, ph);
        return;
    }
    const [s, e] = target;
    replaceRange(s, e, Phonemes.tag(ph) + spaceAt(e));
}

buildGrids();
phField.addEventListener("input", refreshBuilder);
phField.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
        e.preventDefault();
        commitBuilder();
    }
});
$("sylItem").addEventListener("click", () => newSyllable(false));
$("stressItem").addEventListener("click", () => newSyllable(true));
$("phRemove").addEventListener("click", () => {
    const p = Phonemes.pieces(phField.value.trim());
    p.pop();
    phField.value = p.join("");
    refreshBuilder();
});
$("phClear").addEventListener("click", () => {
    phField.value = "";
    refreshBuilder();
});
$("phPreview").addEventListener("click", () => speakText(Phonemes.tag(phField.value.trim()), true));
$("phCancel").addEventListener("click", () => builder.close());
$("phCommit").addEventListener("click", commitBuilder);
builder.addEventListener("close", () => text.focus());
$("phonemesBtn").addEventListener("click", openBuilder);

// ----------------------------------------------------------------- shortcuts

document.addEventListener("keydown", (e) => {
    const mod = e.ctrlKey || e.metaKey;
    if (!mod || builder.open || $("confirm").open) {
        return;
    }
    const k = e.key.toLowerCase();
    if (e.key === "Enter") {
        e.preventDefault();
        speak();
    } else if (e.key === ".") {
        e.preventDefault();
        stop();
    } else if (k === "e" && e.shiftKey) {
        e.preventDefault();
        insertEsc();
    } else if (k === "t" && e.shiftKey) {
        e.preventDefault();
        insertPhoneticTemplate();
    } else if (k === "p" && e.shiftKey) {
        e.preventDefault();
        openBuilder();
    } else if (k === "s" && !e.shiftKey) {
        e.preventDefault();
        save();
    }
});

// ----------------------------------------------------------------------- go

(async () => {
    const info = await invoke("info");
    defaultSpeed = info.default_speed;
    setValue(SPEED, stored("speed", defaultSpeed));
    const rejected = await loadSources();
    if (!ready) {
        showStatus("No voice: this build carries none. Use Voice Files… to pick a voice's folder or a RealSpeak Solo v4 or ScanSoft 2004 install.", true);
    } else if (rejected.length) {
        showStatus(rejected[0], true);
    }
    refreshTransport();
    text.focus();
})();
