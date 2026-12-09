// L&H US English phones for the engine's phonetic input, the rules a
// transcription has to follow, and a readable respelling.
//
// A transcription goes between two ⎋/+ marks: ⎋/+t$.'me&I.to&U⎋/+ is
// "tomato". Syllables are separated by ".", a stressed syllable starts with
// "'", and phones follow each other with nothing between them. The symbols
// are those of the vendor's own SAPI table (components/conv/sapi5_conv_enu.dat)
// with two corrections the engine's G2P shows: its "bird" vowel is E0R+
// (digit zero; the table has the letter O), and A is the vowel of "hot" and
// O that of "law" (the table has them the other way round). Secondary stress
// renders exactly as no stress, so it is not offered.
//
// Each entry's last field is its example word as a transcription. Spoken in
// a sentence, it renders the same bytes as the word itself, in both engines:
// tools/check_phonemes.py holds every entry to that.

"use strict";

const Phonemes = (() => {
    // [code, kind, example, sound in example, respelling, example transcribed]
    // kind: c consonant, v vowel, d diphthong
    const inventory = [
        ["p", "c", "pen", "p", "p", "'pEn"], ["b", "c", "boy", "b", "b", "'bO&I"],
        ["t", "c", "ten", "t", "t", "'tEn"], ["d", "c", "day", "d", "d", "'de&I"],
        ["k", "c", "cat", "c", "k", "'k@t"], ["g", "c", "get", "g", "g", "'gEt"],
        ["t&S", "c", "chair", "ch", "ch", "'t&SER+"], ["d&Z", "c", "joy", "j", "j", "'d&ZO&I"],
        ["f", "c", "fool", "f", "f", "'ful"], ["v", "c", "voice", "v", "v", "'vO&Is"],
        ["T", "c", "think", "th", "th", "'TInKk"], ["D", "c", "then", "th", "dh", "'DEn"],
        ["s", "c", "see", "s", "s", "'si"], ["z", "c", "zoo", "z", "z", "'zu"],
        ["S", "c", "shoe", "sh", "sh", "'Su"], ["Z", "c", "vision", "s", "zh", "'vI.Z$n"],
        ["h", "c", "ham", "h", "h", "'h@m"], ["m", "c", "man", "m", "m", "'m@n"],
        ["n", "c", "no", "n", "n", "'no&U"], ["nK", "c", "ring", "ng", "ng", "'R+InK"],
        ["l", "c", "left", "l", "l", "'lEft"], ["R+", "c", "run", "r", "r", "'R+^n"],
        ["j", "c", "yes", "y", "y", "'jEs"], ["w", "c", "wet", "w", "w", "'wEt"],

        ["i", "v", "see", "ee", "ee", "'si"], ["I", "v", "sit", "i", "ih", "'sIt"],
        ["E", "v", "bed", "e", "eh", "'bEd"], ["@", "v", "cat", "a", "a", "'k@t"],
        ["A", "v", "hot", "o", "ah", "'hAt"], ["O", "v", "law", "aw", "aw", "'lO"],
        ["^", "v", "cup", "u", "uh", "'k^p"], ["U", "v", "put", "u", "uu", "'pUt"],
        ["u", "v", "fool", "oo", "oo", "'ful"], ["E0R+", "v", "bird", "ir", "ur", "'bE0R+d"],
        ["$", "v", "about", "a", "uh", "$.'ba&Ut"],

        ["e&I", "d", "day", "ay", "ay", "'de&I"], ["a&I", "d", "time", "i", "y", "'ta&Im"],
        ["O&I", "d", "boy", "oy", "oy", "'bO&I"], ["o&U", "d", "no", "o", "oh", "'no&U"],
        ["a&U", "d", "now", "ow", "ow", "'na&U"],
    ].map(([code, kind, example, sound, respelling, check]) =>
        ({ code, kind, example, sound, respelling, check, vowel: kind !== "c" }));

    const byCode = new Map(inventory.map((p) => [p.code, p]));
    // Longest first, so "E0R+" is not read as "E" then garbage.
    const codes = [...byCode.keys()].sort((a, b) => b.length - a.length);

    const ESC = "⎋";
    const MARK = ESC + "/+";
    const tag = (ph) => `${MARK}${ph}${MARK}`;

    // The phones and marks of a transcription, or { bad } at the first
    // character no symbol starts with.
    function tokens(ph) {
        const out = [];
        let i = 0;
        while (i < ph.length) {
            const c = ph[i];
            if (c === "." || c === "'") {
                out.push({ mark: c });
                i++;
                continue;
            }
            const code = codes.find((k) => ph.startsWith(k, i));
            if (!code) {
                return { out, bad: ph.slice(i, i + 4), at: i };
            }
            out.push({ p: byCode.get(code) });
            i += code.length;
        }
        return { out };
    }

    // The transcription as its phones and marks, an unknown character as
    // itself, for Remove Last.
    function pieces(ph) {
        const out = [];
        let i = 0;
        while (i < ph.length) {
            const code = codes.find((k) => ph.startsWith(k, i));
            const piece = code || ph[i];
            out.push(piece);
            i += piece.length;
        }
        return out;
    }

    // Why the engine would garble this transcription, or [] if it's fine.
    function problems(ph) {
        if (!ph) {
            return ["no phones"];
        }
        if (/\s/.test(ph)) {
            return ["no spaces inside a transcription; separate syllables with “.”"];
        }
        const t = tokens(ph);
        const out = [];
        if (t.bad !== undefined) {
            out.push(`unknown symbol at “${t.bad}” (symbols are case-sensitive)`);
        }
        const syllables = ph.split(".");
        if (syllables.some((s) => s === "" || s === "'")) {
            out.push("an empty syllable");
        }
        if (syllables.some((s) => s.indexOf("'") > 0)) {
            out.push("the stress mark ' goes at the start of its syllable");
        }
        if (t.bad === undefined && !t.out.some((x) => x.p)) {
            out.push("no phones");
        }
        return out;
    }

    // "t$.'me&I.to&U" -> "tuh-MAY-toh": syllables as written, the stressed
    // ones in capitals.
    function respell(ph) {
        return ph.split(".").map((syl) => {
            const stressed = syl.startsWith("'");
            const phones = tokens(stressed ? syl.slice(1) : syl).out.filter((x) => x.p);
            const s = phones.map((x, k) => (x.p.code === "a&I" && k === 0 ? "eye" : x.p.respelling)).join("");
            return stressed ? s.toUpperCase() : s;
        }).filter((s) => s.length > 0).join("-");
    }

    // Every ⎋/+…⎋/+ region of a document, with where its phones sit. An
    // unclosed one runs to the end.
    function elements(text) {
        const out = [];
        let i = text.indexOf(MARK);
        while (i >= 0) {
            const j = text.indexOf(MARK, i + MARK.length);
            const end = j < 0 ? text.length : j + MARK.length;
            out.push({
                start: i,
                end,
                closed: j >= 0,
                ph: text.slice(i + MARK.length, j < 0 ? text.length : j),
                phStart: i + MARK.length,
            });
            i = j < 0 ? -1 : text.indexOf(MARK, end);
        }
        return out;
    }

    // One line per region the engine would garble.
    function documentProblems(text) {
        return elements(text).flatMap((el) => {
            const issues = el.closed ? problems(el.ph) : ["no closing ⎋/+: the rest of the text is read as phones"];
            if (issues.length === 0) {
                return [];
            }
            const src = text.slice(el.start, el.end);
            const snippet = src.length > 50 ? src.slice(0, 47) + "…" : src;
            return [`${snippet} — ${issues.join("; ")}`];
        });
    }

    return { inventory, ESC, MARK, tag, pieces, problems, respell, elements, documentProblems };
})();
