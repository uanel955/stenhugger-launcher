//! Læser det, der ligger i en instans: verdener, mods og options.txt.
use crate::files::{io, Res};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

struct Nbt<'a>(&'a [u8]);

impl Nbt<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> { if n > self.0.len() { return None; } let (a, b) = self.0.split_at(n); self.0 = b; Some(a) }
    fn int(&mut self, n: usize) -> Option<i64> { let neg = self.0.first()? & 0x80 != 0; Some(self.take(n)?.iter().fold(if neg { -1i64 } else { 0 }, |a, b| (a << 8) | *b as i64)) }
    fn text(&mut self) -> Option<String> { let n = self.int(2)? as u16 as usize; Some(String::from_utf8_lossy(self.take(n)?).into_owned()) }
    fn skip(&mut self, width: usize) -> Option<Value> { let n = usize::try_from(self.int(4)?).ok()?; self.take(n.checked_mul(width)?)?; Some(Value::Null) }
    fn value(&mut self, kind: i64, depth: u32) -> Option<Value> {
        if depth > 256 { return None; }
        Some(match kind {
            1 => self.int(1)?.into(), 2 => self.int(2)?.into(), 3 => self.int(4)?.into(), 4 => self.int(8)?.into(),
            5 => { self.take(4)?; Value::Null } 6 => { self.take(8)?; Value::Null }
            7 => self.skip(1)?, 8 => self.text()?.into(), 11 => self.skip(4)?, 12 => self.skip(8)?,
            9 => { let t = self.int(1)?; let n = self.int(4)?; let mut l = vec![]; if t != 0 { for _ in 0..n { l.push(self.value(t, depth + 1)?); } } l.into() }
            10 => { let mut o = Map::new(); loop { let t = self.int(1)?; if t == 0 { break; } let k = self.text()?; let v = self.value(t, depth + 1)?; o.insert(k, v); } o.into() }
            _ => return None,
        })
    }
}

/// Lille NBT-læser. Tal med decimaler og lister af tal bruges ikke og springes over.
pub fn parse_nbt(input: &[u8]) -> Option<Value> {
    let mut data = vec![];
    if input.starts_with(&[0x1f, 0x8b]) { flate2::read::GzDecoder::new(input).read_to_end(&mut data).ok()?; } else { data = input.to_vec(); }
    let mut n = Nbt(&data);
    let kind = n.int(1)?;
    n.text()?;
    n.value(kind, 0)
}

#[derive(Clone, Debug)]
pub struct World { pub folder: String, pub name: String, pub played: i64, pub icon: Option<Vec<u8>> }

fn mtime(m: &fs::Metadata) -> f64 { m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs() as f64 * 1000.0 + d.subsec_nanos() as f64 / 1e6) }

pub fn list_worlds(game_dir: &Path) -> Vec<World> {
    let mut out = vec![];
    for d in fs::read_dir(game_dir.join("saves")).into_iter().flatten().flatten().filter(|d| d.path().is_dir()) {
        let file = d.path().join("level.dat");
        let Ok(meta) = fs::metadata(&file) else { continue };
        let folder = d.file_name().to_string_lossy().into_owned();
        let data = fs::read(&file).ok().and_then(|b| parse_nbt(&b)).map(|v| v["Data"].clone()).unwrap_or_default();
        // Mappenavn og fildato er gode nok, hvis filen ikke kan læses.
        out.push(World {
            name: data["LevelName"].as_str().filter(|s| !s.is_empty()).map_or(folder.clone(), String::from),
            played: data["LastPlayed"].as_i64().filter(|t| *t > 0).unwrap_or(mtime(&meta) as i64),
            icon: fs::read(d.path().join("icon.png")).ok().filter(|i| i.len() < 100_000), folder,
        });
    }
    out.sort_by(|a, b| b.played.cmp(&a.played));
    out
}

#[derive(Clone, Debug, Default)]
pub struct Mod { pub file: String, pub enabled: bool, pub id: String, pub name: String, pub version: String }

fn read_mod(file: &Path) -> Option<(String, String, String)> {
    type Cache = Mutex<HashMap<PathBuf, (u64, u64, Option<(String, String, String)>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let meta = fs::metadata(file).ok()?;
    let key = (meta.len(), mtime(&meta) as u64);
    let cache = CACHE.get_or_init(Default::default);
    if let Some((a, b, hit)) = cache.lock().unwrap().get(file) { if (*a, *b) == key { return hit.clone(); } }
    let info = (|| {
        let mut z = zip::ZipArchive::new(fs::File::open(file).ok()?).ok()?;
        let mut text = String::new();
        z.by_name("fabric.mod.json").ok()?.read_to_string(&mut text).ok()?;
        // Nogle mods har rå linjeskift inde i tekststrenge.
        let j: Value = serde_json::from_str(&text.replace(|c: char| c < ' ', " ")).ok()?;
        let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
        Some((s("id"), s("name"), s("version")))
    })();
    cache.lock().unwrap().insert(file.into(), (key.0, key.1, info.clone()));
    info
}

fn is_mod(name: &str) -> bool { let n = name.to_lowercase(); n.ends_with(".jar") || n.ends_with(".jar.disabled") }
fn stem(name: &str) -> &str { let n = if name.to_lowercase().ends_with(".disabled") { &name[..name.len() - 9] } else { name }; n.get(..n.len() - 4).unwrap_or(n) }

pub fn list_mods(game_dir: &Path) -> Vec<Mod> {
    let mut mods: Vec<Mod> = fs::read_dir(game_dir.join("mods")).into_iter().flatten().flatten().filter_map(|e| {
        let file = e.file_name().to_string_lossy().into_owned();
        if !is_mod(&file) { return None; }
        let (id, name, version) = read_mod(&e.path()).unwrap_or_default();
        Some(Mod { enabled: !file.to_lowercase().ends_with(".disabled"), name: if name.is_empty() { stem(&file).into() } else { name }, id, version, file })
    }).collect();
    mods.sort_by_key(|m| m.name.to_lowercase());
    mods
}

pub fn set_mod_enabled(game_dir: &Path, file: &str, enabled: bool) -> Res<()> {
    let m = list_mods(game_dir).into_iter().find(|m| m.file == file).ok_or("Modden findes ikke længere")?;
    if m.enabled == enabled { return Ok(()); }
    let target = if enabled { file[..file.len() - ".disabled".len()].to_string() } else { format!("{file}.disabled") };
    let dir = game_dir.join("mods");
    if dir.join(&target).exists() { return Err(format!("Der ligger allerede en fil med navnet {target}")); }
    fs::rename(dir.join(file), dir.join(target)).map_err(io)
}

pub fn read_options(game_dir: &Path) -> Option<HashMap<String, String>> {
    let text = fs::read_to_string(game_dir.join("options.txt")).ok()?;
    Some(text.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.into(), v.into())).collect())
}

/// Ændrer kun linjer, der allerede findes, så vi aldrig opfinder nøgler til en ukendt version.
pub fn edit_options(text: &str, changes: &[(String, String)]) -> String {
    text.split_inclusive('\n').map(|line| {
        let Some((key, _)) = line.split_once(':') else { return line.to_string() };
        let Some((_, v)) = changes.iter().find(|c| c.0 == key) else { return line.to_string() };
        let end = if line.ends_with("\r\n") { "\r\n" } else if line.ends_with('\n') { "\n" } else { "" };
        format!("{key}:{v}{end}")
    }).collect()
}

pub fn file_time(m: &fs::Metadata) -> f64 { mtime(m) }
