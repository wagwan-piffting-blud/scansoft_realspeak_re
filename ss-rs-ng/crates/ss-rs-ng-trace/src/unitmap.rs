//! The Tom unit map: one unit in Speechify 3.0.5's, ScanSoft 2004's and
//! RealSpeak 2006's voice databases at once. Built by the Speechify repo's
//! `python -m viz.unitmap build` into `$TOM_UNITMAP` or
//! `~/.local/share/tom-unitmap` (`speechify.tsv`, `scansoft.tsv`,
//! `realspeak.tsv`, `meta.json`); `locate` here answers exactly as
//! `viz/unitmap.py`'s does, so both MCP servers return the same JSON.

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const SYSTEMS: [&str; 3] = ["speechify", "scansoft", "realspeak"];

struct Table {
    cols: HashMap<String, usize>,
    /// By uid; a TSV line, split on use.
    lines: Vec<Option<String>>,
    /// recording → (t_ms, uid), sorted.
    by_rec: HashMap<String, Vec<(f64, u32)>>,
}

impl Table {
    fn field<'a>(&self, line: &'a str, col: &str) -> &'a str {
        match self.cols.get(col) {
            Some(&i) => line.split('\t').nth(i).unwrap_or(""),
            None => "",
        }
    }
}

pub struct UnitMap {
    dir: PathBuf,
    tables: HashMap<&'static str, Table>,
    built: Value,
}

pub fn map_dir() -> PathBuf {
    match std::env::var_os("TOM_UNITMAP") {
        Some(d) => PathBuf::from(d),
        None => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(".local/share/tom-unitmap"),
    }
}

fn load(dir: PathBuf) -> Result<UnitMap, String> {
    let mut tables = HashMap::new();
    for s in SYSTEMS {
        let path = dir.join(format!("{s}.tsv"));
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("{}: {e}; build the map with `python -m viz.unitmap build` in the Speechify repo", path.display()))?;
        let mut it = text.lines();
        let cols: HashMap<String, usize> =
            it.next().unwrap_or("").split('\t').enumerate().map(|(i, c)| (c.to_string(), i)).collect();
        let mut lines: Vec<Option<String>> = Vec::new();
        let mut by_rec: HashMap<String, Vec<(f64, u32)>> = HashMap::new();
        let (rc, tc) = (cols.get("recording").copied(), cols.get("t_ms").copied());
        for line in it {
            let f: Vec<&str> = line.split('\t').collect();
            let Ok(uid) = f[0].parse::<usize>() else { continue };
            if uid >= lines.len() {
                lines.resize(uid + 1, None);
            }
            if let (Some(rc), Some(tc)) = (rc, tc) {
                let (rec, t) = (f.get(rc).copied().unwrap_or(""), f.get(tc).copied().unwrap_or(""));
                if let (false, Ok(t)) = (rec.is_empty(), t.parse::<f64>()) {
                    by_rec.entry(rec.to_string()).or_default().push((t, uid as u32));
                }
            }
            lines[uid] = Some(line.to_string());
        }
        for v in by_rec.values_mut() {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        }
        tables.insert(s, Table { cols, lines, by_rec });
    }
    let meta: Value = std::fs::read_to_string(dir.join("meta.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    Ok(UnitMap { built: meta.get("built").cloned().unwrap_or(Value::Null), dir, tables })
}

/// The map, read once per process.
pub fn get() -> Result<&'static UnitMap, String> {
    static MAP: OnceLock<Result<UnitMap, String>> = OnceLock::new();
    MAP.get_or_init(|| load(map_dir())).as_ref().map_err(Clone::clone)
}

fn num(s: &str) -> Value {
    s.parse::<f64>().map(|x| json!(x)).unwrap_or(Value::Null)
}

fn opt(s: &str) -> Value {
    if s.is_empty() {
        Value::Null
    } else {
        json!(s)
    }
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

impl UnitMap {
    fn line(&self, system: &str, uid: u32) -> Option<&str> {
        self.tables.get(system)?.lines.get(uid as usize)?.as_deref()
    }

    pub fn entry(&self, system: &str, uid: u32, iou: Option<f64>) -> Option<Value> {
        let t = self.tables.get(system)?;
        let l = self.line(system, uid)?;
        let g = |c: &str| t.field(l, c);
        let mut e = Map::new();
        e.insert("system".into(), json!(system));
        e.insert("uid".into(), json!(uid));
        e.insert("recording".into(), opt(g("recording")));
        if system == "speechify" {
            e.insert("t_ms".into(), num(g("t_ms")));
            e.insert("dur_ms".into(), num(g("dur_ms")));
            e.insert("phone".into(), json!(g("phone")));
            e.insert("lh".into(), json!(g("lh")));
            e.insert("ipa".into(), opt(g("ipa")));
            e.insert("half".into(), json!(g("half")));
            e.insert("pos".into(), Value::Null);
            e.insert("len".into(), Value::Null);
            e.insert("placed".into(), json!("own"));
        } else {
            let len: u64 = g("len").parse().unwrap_or(0);
            e.insert("t_ms".into(), num(g("t_ms")));
            e.insert("dur_ms".into(), json!(len as f64 / 10.0));
            e.insert("phone".into(), json!(g("phone")));
            e.insert("lh".into(), json!(g("phone")));
            e.insert("ipa".into(), opt(g("ipa")));
            e.insert("half".into(), json!(g("half")));
            e.insert("pos".into(), json!(g("pos").parse::<u64>().unwrap_or(0)));
            e.insert("len".into(), json!(len));
            e.insert("placed".into(), json!(g("how")));
            if g("recording").is_empty() {
                let recs: Vec<&str> = g("likely").split(',').filter(|x| !x.is_empty()).collect();
                e.insert("likely".into(), json!({"recordings": recs, "t_from": num(g("likely_from")),
                                                 "t_to": num(g("likely_to"))}));
            }
        }
        if let Some(x) = iou {
            e.insert("iou".into(), json!(round3(x)));
        }
        Some(Value::Object(e))
    }

    /// The units a row names in the other two systems: (uid, iou).
    fn links(&self, system: &str, uid: u32) -> Vec<(&'static str, u32, f64)> {
        let (Some(t), Some(l)) = (self.tables.get(system), self.line(system, uid)) else { return Vec::new() };
        SYSTEMS
            .iter()
            .filter(|s| **s != system)
            .filter_map(|s| {
                let u = t.field(l, s).parse::<u32>().ok()?;
                let iou = t.field(l, &format!("{s}_iou")).parse::<f64>().unwrap_or(0.0);
                Some((*s, u, iou))
            })
            .collect()
    }

    fn at(&self, system: &str, recording: &str, t: f64) -> Value {
        let Some(list) = self.tables.get(system).and_then(|x| x.by_rec.get(recording)) else { return Value::Null };
        let k = list.partition_point(|(tt, _)| *tt <= t);
        for j in [k.wrapping_sub(1), k] {
            if let Some(&(t0, uid)) = list.get(j) {
                if let Some(e) = self.entry(system, uid, None) {
                    let d = e["dur_ms"].as_f64().unwrap_or(0.0);
                    if t0 <= t && t < t0 + d {
                        return e;
                    }
                }
            }
        }
        Value::Null
    }

    /// One unit (system + uid), or whatever each database holds at a time in a recording.
    pub fn locate(&self, system: Option<&str>, uid: Option<u32>, recording: Option<&str>, t_ms: Option<f64>)
                  -> Result<Value, String> {
        let mut units = Map::new();
        for s in SYSTEMS {
            units.insert(s.into(), Value::Null);
        }
        let (query, rec, t) = match (system, uid, recording, t_ms) {
            (Some(system), Some(uid), _, _) => {
                if !SYSTEMS.contains(&system) {
                    return Err(format!("system: one of {}", SYSTEMS.join(", ")));
                }
                let me = self.entry(system, uid, None).ok_or(format!("{system} has no unit {uid}"))?;
                let (rec, t) = (me["recording"].clone(), me["t_ms"].clone());
                units.insert(system.into(), me);
                for (s, u, iou) in self.links(system, uid) {
                    if let Some(e) = self.entry(s, u, Some(iou)) {
                        units.insert(s.into(), e);
                    }
                }
                for s in SYSTEMS {
                    if !units[s].is_null() {
                        continue;
                    }
                    for p in SYSTEMS {
                        if p == s || p == system || units[p].is_null() {
                            continue;
                        }
                        let pu = units[p]["uid"].as_u64().unwrap_or(0) as u32;
                        if let Some((_, u, iou)) = self.links(p, pu).into_iter().find(|x| x.0 == s) {
                            if let Some(mut e) = self.entry(s, u, Some(iou)) {
                                e["via"] = json!(p);
                                units.insert(s.into(), e);
                                break;
                            }
                        }
                    }
                }
                (json!({"system": system, "uid": uid}), rec, t)
            }
            (_, _, Some(recording), Some(t)) => {
                for s in SYSTEMS {
                    units.insert(s.into(), self.at(s, recording, t));
                }
                (json!({"recording": recording, "t_ms": t}), json!(recording), json!(t))
            }
            _ => return Err("give system and uid, or recording and t_ms".into()),
        };
        Ok(json!({"query": query, "recording": rec, "t_ms": t, "units": units,
                  "map": {"built": self.built, "dir": self.dir.display().to_string()}}))
    }
}
