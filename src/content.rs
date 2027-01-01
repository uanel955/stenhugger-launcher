//! Læser det, der ligger i en instans: mods og options.txt.
use crate::files::{io, Res};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn mtime(m: &fs::Metadata) -> f64 { m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs() as f64 * 1000.0 + d.subsec_nanos() as f64 / 1e6) }

#[derive(Clone, Debug, Default)]
pub struct Mod { pub file: String, pub enabled: bool, pub id: String, pub name: String, pub version: String, pub size: u64, /** Hvornår filen kom ind i mappen, i ms. */ pub added: i64 }

fn read_mod(file: &Path) -> Option<(String, String, String)> {
    type Cache = Mutex<HashMap<PathBuf, (u64, u64, Option<(String, String, String)>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let meta = fs::metadata(file).ok()?;
    let key = (meta.len(), mtime(&meta) as u64);
    let cache = CACHE.get_or_init(Default::default);
    if let Some((a, b, hit)) = cache.lock().unwrap().get(file) { if (*a, *b) == key { return hit.clone(); } }
    let info = (|| {
        let mut z = zip::ZipArchive::new(fs::File::open(file).ok()?).ok()?;
        let mut read = |name: &str| { let mut t = vec![]; z.by_name(name).ok()?.read_to_end(&mut t).ok()?; Some(String::from_utf8_lossy(&t).into_owned()) };
        let Some(text) = read("fabric.mod.json") else {
            if let Some(t) = read("META-INF/mods.toml") { return forge_mod(&t, &read("META-INF/MANIFEST.MF").unwrap_or_default()); }
            return old_forge_mod(&read("mcmod.info")?);
        };
        // Nogle mods har rå linjeskift inde i tekststrenge.
        let j: Value = serde_json::from_str(&text.replace(|c: char| c < ' ', " ")).ok()?;
        let s = |k: &str| j[k].as_str().unwrap_or("").to_string();
        Some((s("id"), s("name"), s("version")))
    })();
    cache.lock().unwrap().insert(file.into(), (key.0, key.1, info.clone()));
    info
}

/// Navnet på en Forge-mod. Kun de første linjer om modden læses, så en hel TOML-læser er ikke nødvendig.
pub fn forge_mod(toml: &str, manifest: &str) -> Option<(String, String, String)> {
    let part = regex::Regex::new(r"(?m)^\s*\[\[\s*mods\s*\]\]").unwrap().splitn(toml, 2).nth(1)?;
    let part = regex::Regex::new(r"(?m)^\s*\[\[").unwrap().split(part).next().unwrap_or(part);
    let get = |k: &str| regex::Regex::new(&format!(r#"(?m)^\s*{k}\s*=\s*(?:"([^"\n]*)"|'([^'\n]*)')"#)).unwrap().captures(part).and_then(|c| c.get(1).or(c.get(2))).map(|m| m.as_str().to_string()).unwrap_or_default();
    let mut version = get("version");
    if version.contains("${") { version = manifest.lines().find_map(|l| l.strip_prefix("Implementation-Version:")).unwrap_or("").trim().into(); }
    Some((get("modId"), get("displayName"), version))
}

/// Forge til og med 1.12.
fn old_forge_mod(text: &str) -> Option<(String, String, String)> {
    let j: Value = serde_json::from_str(&text.replace(|c: char| c < ' ', " ")).ok()?;
    let m = if j.is_array() { &j[0] } else { &j["modList"][0] };
    let s = |k: &str| Some(m[k].as_str().unwrap_or("")).filter(|v| !v.contains("${")).unwrap_or("").to_string();
    Some((s("modid"), s("name"), s("version")))
}

fn is_mod(name: &str) -> bool { let n = name.to_lowercase(); n.ends_with(".jar") || n.ends_with(".jar.disabled") }
fn stem(name: &str) -> &str { let n = if name.to_lowercase().ends_with(".disabled") { &name[..name.len() - 9] } else { name }; n.get(..n.len() - 4).unwrap_or(n) }

pub fn list_mods(game_dir: &Path) -> Vec<Mod> {
    let mut mods: Vec<Mod> = fs::read_dir(game_dir.join("mods")).into_iter().flatten().flatten().filter_map(|e| {
        let file = e.file_name().to_string_lossy().into_owned();
        if !is_mod(&file) { return None; }
        let (id, name, version) = read_mod(&e.path()).unwrap_or_default();
        // En kopieret fil beholder sin gamle ændringsdato, så det er oprettelsen, der tæller.
        let meta = e.metadata().ok();
        let size = meta.as_ref().map_or(0, |m| m.len());
        let added = meta.and_then(|m| m.created().or(m.modified()).ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
        Some(Mod { size, added, enabled: !file.to_lowercase().ends_with(".disabled"), name: if name.is_empty() { stem(&file).into() } else { name }, id, version, file })
    }).collect();
    mods.sort_by_key(|m| m.name.to_lowercase());
    mods
}

/// En shader eller ressourcepakke: en zip-fil eller en mappe.
#[derive(Clone, Debug)]
pub struct Pack { pub file: String, pub name: String, pub size: u64 }

/// Pakkerne i `sub`, som er "shaderpacks" eller "resourcepacks".
pub fn list_packs(game_dir: &Path, sub: &str) -> Vec<Pack> {
    let mut packs: Vec<Pack> = fs::read_dir(game_dir.join(sub)).into_iter().flatten().flatten().filter_map(|e| {
        let file = e.file_name().to_string_lossy().into_owned();
        let meta = fs::metadata(e.path()).ok()?;
        let zip = file.to_lowercase().ends_with(".zip");
        if file.starts_with('.') || !(meta.is_dir() || zip) { return None; }
        let size = if meta.is_dir() { crate::backup::walk(&game_dir.join(sub), &[&file]).iter().map(|f| f.size).sum() } else { meta.len() };
        let name = if zip && meta.is_file() { file[..file.len() - 4].into() } else { file.clone() };
        Some(Pack { file, name, size })
    }).collect();
    packs.sort_by_key(|p| p.name.to_lowercase());
    packs
}

/// Filnavnet uden ".disabled", så en mod er den samme, om den er slået til eller fra.
pub fn base(file: &str) -> &str { if file.to_lowercase().ends_with(".disabled") { &file[..file.len() - 9] } else { file } }

/// Id'erne på det, en Fabric-mod ikke kan køre uden.
fn depends(file: &Path) -> Vec<String> {
    let read = || { let mut t = vec![]; zip::ZipArchive::new(fs::File::open(file).ok()?).ok()?.by_name("fabric.mod.json").ok()?.read_to_end(&mut t).ok()?; serde_json::from_str::<Value>(&String::from_utf8_lossy(&t).replace(|c: char| c < ' ', " ")).ok() };
    read().and_then(|j| j["depends"].as_object().map(|d| d.keys().cloned().collect())).unwrap_or_default()
}

/// De mods, der bliver, når et preset slås fra: dem, der er kommet til siden, og det, de ikke kan køre uden.
/// `before` er filerne fra før presettet, og `preset` er dem, det selv lagde ind.
pub fn own_mods(game_dir: &Path, before: &[String], preset: &[String]) -> Vec<Mod> {
    let named = |l: &[String], m: &Mod| l.iter().any(|f| base(f) == base(&m.file));
    let (mut own, mut rest): (Vec<Mod>, Vec<Mod>) = list_mods(game_dir).into_iter().filter(|m| !named(before, m)).partition(|m| !named(preset, m));
    loop {
        let needs: Vec<String> = own.iter().flat_map(|m| depends(&game_dir.join("mods").join(&m.file))).collect();
        // Fabric API består af mange små dele, og en mod kan nævne en af dem i stedet for det hele.
        let used = |m: &Mod| needs.iter().any(|n| *n == m.id || (m.id == "fabric-api" && (n == "fabric" || (n.starts_with("fabric-") && n != "fabric-language-kotlin"))));
        let (more, less): (Vec<Mod>, Vec<Mod>) = rest.into_iter().partition(used);
        if more.is_empty() { return own; }
        own.extend(more);
        rest = less;
    }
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
