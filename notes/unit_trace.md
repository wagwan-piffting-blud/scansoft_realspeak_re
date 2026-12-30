# Unit selection as `ss-rs-ng-trace` hooks it

Ghidra programs `/rs_vf_tom_full.dll` (`RealSpeak\speech\components\voicefont\vf_tom_full.dll`)
and `/ss_vf_tom_full.dll` (`ScanSoft\speech\…`), 2026-12-11. The functions below are renamed
in both (`US_*`). Every claim is CONFIRMED from code, and the tracer checks two of them on
every run (below). Stage names follow DLL_ANALYSIS §3.3.

**Each voicefont is its own build.** The `.text` hashes of all 12 RealSpeak and ScanSoft
voicefonts differ, and so does the code at Tom's addresses. Hooks are therefore per build,
keyed by the DLL's sha256 (`BUILDS` in `ss-rs-ng/crates/ss-rs-ng-trace/src/lib.rs`).

## The search

| role | RealSpeak 2006 Tom | ScanSoft 2004 Tom |
|---|---|---|
| `US_RunViterbiSearch(ctx)` → 1 when a path was found | `0x10004bf0` | `0x10004610` |
| `US_ScoreSlotCandidates(ctx, slot, list)` → candidate count | `0x10004e00` (list by value, count u8) | `0x10004820` (list by reference, count i16) |
| `US_ComputeTargetCosts(tctx, feats, maxN, out, target)` | `0x1000a7b0` | `0x100073a0` |
| `US_BuildCandidateNodes` (scorer output → nodes) | `0x10005060` | `0x10004af0` |
| `US_StepViterbiSlot(units, bp, prev, prev_n, new, new_n, …)` | `0x10004f10` (bp u8) | `0x10004900` (lists by reference, bp i16) |
| `US_ComputeJoinPathCost(pred, node, &bound, …)` → `node.target + pred.acc + join` | `0x1000b230` | `0x10007f20` |

- A slot is a half-phone: phone `slot / 2`, the right half when odd. A phrase's first slot
  is scored with no step.
- The step makes each new node's cost its best path cost, and writes the predecessor's index
  into `bp`.
- The search takes the cheapest node of the last slot (first minimum) and follows `bp` back.
  It writes the unit index per slot to `info+0x1c`, where `info` is `ctx[1]` (RS) or `ctx[0]` (SS).
- A pause boundary costs `pred.acc + target`: the step calls no join function. RS: `#` on
  either side (the previous slot's first node, or the new slot). SS: the previous slot is `# l`
  and the new one `# r`.
- RS step: a new node whose end F0 (`+0x41`) is 0xff takes its best predecessor's, so
  the next join's F0 term sees an F0 carried across unvoiced units.

### Search context offsets (the `ctx` of the candidate function)

| | RS | SS |
|---|---|---|
| target feature bytes (`[0]` phone, `[1]` `l`/`r`) | `+0x954` | `+0x12c` |
| target struct (the sub-costs' weights) | `+0x95c` | `+0x134` |
| unit feature table | `+0x40` (10-byte records) | `+0x30` (8-byte records) |

## Nodes

| field | RS (0x48 bytes) | SS (0x40 bytes) |
|---|---|---|
| unit index | `+0x18` | `+0x00` |
| cost: the target cost, then the path cost after the step | `+0x14` | `+0x0c` |
| position in the voice data (bit 31 → veto) | `+0x00` | `+0x04` |
| length, u16 | `+0x1c` | `+0x10` |
| veto: never contiguous | `+0x38` | `+0x28` |
| join weights | `+0x04..+0x10` (4) | `+0x08` (1) |
| phone, half | `+0x3c`, `+0x3d` | `+0x2c`, `+0x2d` |

**Contiguous** means the predecessor's veto is 0 and `|pred.pos + pred.len − node.pos| ≤ 3`
(both engines' join functions test exactly this). A contiguous join is not free: in RS it
still pays the F0 term, in SS the 50,000 penalty (see Joins). In RS a join into or out of a
`#` slot is not priced at all: the step (`0x10004f10`) adds the target to the predecessor's
path cost directly.

## Target sub-costs

Each sub-cost is a pure lookup, `f(target[t], (unit[u] >> shift) & mask, target struct)`. The
scorer adds them with early exit against the beam (RS: best + 450,000; SS: best + 80,000,
then the 40-bin histogram). A candidate that survives has had all of them added. The tracer
calls each one again per candidate.

RS, in a left half's order (a right half adds the first two the other way round):

| t | unit byte | function |
|---|---|---|
| 3 | 3 | `0x10012530` (phone-class matrix `+0x50`/`+0x60`/`+0x70`, weight `+0x0c`) |
| 4 | 5 | `0x100125d0` |
| 5 | 2 | `0x10012670` |
| 6 | 6 | `0x10012710` |
| 9 | 8 & 7 | `0x10012840` (table by `target+0x46`; 0xfa → ×1000, 0xf9 → ×500) |
| 10 | (8 >> 3) & 7 | `0x100128c0` |
| 7 | 4 | `0x100127b0` |
| 8 | 0 | `0x10012800` |
| 12 | (7 >> 3) & 7 | `0x100129c0` |
| 13 | (7 >> 6) & 1 | `0x10012a40` |
| 14 | 1 | `0x10012a60` |
| 15 | 7 & 7 | `0x10012ae0` |
| 11 | 9 & 7 | `0x10012940` |

SS:

| t | unit byte | function |
|---|---|---|
| 3 | 2 | `0x1000f7e0` |
| 4 | 4 | `0x1000f840` |
| 5 | 1 | `0x1000f8a0` |
| 6 | 5 | `0x1000f900` |
| 8 | 0 | `0x1000f9b0` |
| 12 | (6 >> 6) & 1 | `0x1000fb70` |
| 7 | 3 | `0x1000f960` |
| 9 | 6 & 7 | `0x1000f9f0` |
| 10 | (6 >> 3) & 7 | `0x1000fa70` |
| 11 | 7 & 7 | `0x1000faf0` |

What each target byte means (stress, position, …) is not decoded. The tracer names the
sub-costs by it: `t3`, `t4`, ….

## Joins

**RS** (`0x1000b230`): `pred.acc` plus the terms below. The weights `w1`–`w4` are the
predecessor's (`+0x04..+0x10`).

| term | when | value |
|---|---|---|
| non-contiguity | not contiguous | `w1·100` |
| voicing | not contiguous | `w2·0x3fc` when both phones are voiced (`uvuv…` at `0x1002fd7c`) and an edge duration < 21 |
| duration table | not contiguous | else, when the run counter < 15: `w2·DAT_10027900[cur − prev + 50]` |
| spectral | not contiguous | `w3·2·Σk (T[end L][end R−1] + T[start L+1][start R] + 2·T[end L][start R])` |
| F0 | **always**, when the node is a vowel (`CVCC…` at `0x1002fd4c`) `l` half and neither F0 byte (`pred+0x41`, `node+0x40`) is 0xff | `w4·u`, `d = node[+0x40] − pred[+0x41]` against the node's shorts `+0x1e < +0x20 ≤ +0x22 < +0x24`: `u` = 0 in `[+0x20, +0x22)`, rising linearly to 100 toward `+0x1e` and `+0x24`, 1000 outside `[+0x1e, +0x24)` |

**SS** (`0x10007f20`):

| term | when | value |
|---|---|---|
| non-contiguity | not contiguous | `w·10` |
| 50,000 penalty | contiguous or not: the predecessor's byte `+0x14` is 1, it is an `r` half, and the node's `+0x38` is 0 and its phone is not `#` | `+50,000` |
| 50,000 penalty | otherwise, not contiguous: the predecessor's `+0x3c` and `+0x38` are both nonzero | `+50,000` |
| veto | not contiguous, outside the first case: the predecessor's or the node's `+0x34` is nonzero | unreachable |
| G/H join table | not contiguous | the precomputed cost, or `+10,000,000` when the pair is missing |
| duration table | not contiguous and not in the G/H table, edge durations > 20, run counter < 15 | `DAT_100b75b0[cur − prev + 50]·6000` |

On Tom, "The National Weather Service in Detroit has issued a severe thunderstorm warning."
puts the first SS penalty at syllable and word boundaries (na|tion, Weather|Service, ser|vice,
De|troit, i|ssued, severe|thunder, storm|warning), so `+0x14` = 1 likely marks a
syllable-final half; not confirmed. The same sentence's six costly contiguous RS joins all
enter vowel `l` halves; the `a` of "issued a" pays the F0 term's cap (`w4·1000` = 1,000,000).

The tracer reports each chosen join as `path cost − target − predecessor's path cost`, plus
the one term each engine can add to a contiguous join, recomputed from the two nodes' bytes at
the step (0 across a pause): RS's F0 term as `f0`, SS's 50,000 penalties as `penalty` (at most
one fires per join). Over `corpus_en.txt` + `corpus_wide.txt`:

| | contiguous candidate joins | equal to the field | field nonzero | any join below the field |
|---|---|---|---|---|
| RS `f0` | 73,394 | all | 4,968 | none |
| SS `penalty` | 55,268 | all | 4,809 | none |

## What the tracer checks

- **Sub-costs:** every candidate's sub-costs, called again, sum exactly to the target cost
  the engine stored. 2,473 of 2,473 candidates on "Hello world, this is a test." in both
  engines.
- **Path:** the path traced back from the recorded backpointers equals the units the engine
  wrote, slot for slot. The trace says how many differ, if any.
- **Audio:** a traced run's audio is byte-identical to an untraced one in both engines (the
  voicefont runs in the interpreter).

## Phone inventory

The voicefont holds its phone set as a string of 46 bytes, then one row of class letters per
feature, each 46 bytes and 4-aligned:

| | RS (`.data`) | SS (`.data`) |
|---|---|---|
| sonorants (26) | `0x1002fc3c` | — |
| inventory | `0x1002fc5c` | `0x100be8e0` (another order, same set) |
| rows | `+0x30` each: S/U, X/V/S, manner, P/X, C/V, u/v (the last is `uvuv…`, the join's voicing test) | `+0x30` each, same letters |

The manner row: `P` stop (the affricates `C`, `G` too), `F` fricative, `N` nasal, `L` liquid,
`S` glide, `V` vowel, `D` diphthong, `$` reduced vowel (`$`, `0x8b`), `R` flap, `#` silence.
In the C/V row `L`, `0xa4` and `q` are `V`: syllabic.

Names, from tracing each L&H+ symbol's phonetic input (`⎋/+'b^X A⎋/+` and the Phonetic
Builder's 40 example transcriptions) and words that produce the rest:

- **Differ from L&H+:** `C` t&S, `G` d&Z, `N` nK, `r` R+, `R` r6 (flap: butter, little),
  `e` E0R+ (and `E0`), `J` e&I, `Y` a&I, `y` O&I, `O` o&U, `@` a&U, `0x91` @, `a` A,
  `A` O, `0x8b` i0 (ɨ: roses, the).
- **No input symbol:** `L` syllabic l (little, bottle, apple), `0xa4` syllabic n (button,
  kitten, Latin). `n=`, `n0`, `l=`, `l0` give plain n, l or nothing.
- **Never produced:** `q`, in ~40 test words in both engines (glottal-stop contexts included).
- **The rest** are their own L&H+ symbol.

`g2p_enu.dll` has its own internal→L&H+ output table at file `0x673db` (`0d <code> ff ff ff
<L&H+> ff` records: `8d`→`i0`, `tS`→`t&S`, `R`→`r6`, `r`→`R+`, …). Its codes are not quite the
voicefont's (`0x8d` there, `0x8b` here; `tS` there, `C` here), so something between them
recodes; not traced.

## Unit inventory

`ss-rs-ng-trace --units` reads every unit from the search context (`ctx`, the candidate
function's first argument) at the first slot scored (`Inventory` in `lib.rs`):

| | RS | SS |
|---|---|---|
| position table | `ctx+0x3c`, 20 bytes a unit | `ctx+0x2c`, 16 bytes a unit |
| position | dword 0 & 0x7fffffff, 0.1 ms ticks (bit 31: veto) | same |
| length, 0.1 ms ticks | `byte[4] << 4 \| byte[5] >> 4` | `byte[0xb] << 4 \| byte[0xc] >> 4` |
| triphone lists (left half; right half +0x14) | `ctx+0x2c+0x8c0` (`FUN_10018e00`) | `ctx+0x1c+0xd0` (`FUN_10015e50`) |

A list header is five dwords: key count, sorted u32 keys, first-entry offsets, entry total,
unit lists. A key is `((prev·131)+centre)·131+next` over phone byte − 0x23, 130 meaning any;
a unit's phone is the centre of any key that lists it (none is listed under two). Tom:
RS 420,109 units (4.57 h), SS 323,921 (3.56 h).

Both data files hold the recordings in Speechify 3.0.5's vdb order (3 inversions among ~1,000
anchored recordings, in each), as speech chunks joined by exactly 300-tick spacers; pauses and
pruned stretches fall between chunks. A unit that survives in two databases has the same
length to within 0.5 ms (median) / 3.6 ms (p90). The Speechify repo's `viz/unitmap.py` builds
the three-way map on that: 6-phone (then 4-phone) windows with matching lengths anchor a chunk
to (recording, offset); unanchored chunks are slid over the recordings their neighbours allow;
units pair up by time overlap (twin = same phone and half, IoU ≥ 0.5; every such pair agrees
on the phone, and 96–97 % on both neighbours' phones). Coverage (2026-12-13): 65 % of
Speechify's units have a RealSpeak twin, 70 % a ScanSoft twin. RealSpeak holds none of the
`swi_*` (SpeechWorks company) recordings.

## Not yet

- **Other voices.** Their voicefonts are other builds. The same functions should be findable
  by masked byte signatures (relative calls and absolute addresses wildcarded) built from
  these two.
