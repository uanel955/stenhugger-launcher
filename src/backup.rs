//! Et øjebliksbillede er en liste over filer og deres SHA-1. Selve indholdet ligger ét sted og deles,
//! så ti kopier af en uændret verden fylder som én. Formatet er det samme som i den gamle udgave.
use crate::content::file_time;
use crate::files::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

pub const SETUP: [&str; 9] = ["mods", "config", "defaultconfigs", "resourcepacks", "shaderpacks", "options.txt", "optionsof.txt", "optionsshaders.txt", "servers.dat"];
const KEEP_AUTO: usize = 15;
pub const SAFETY: &str = "Før gendannelse";
/// Arbejdsmappen under en gendannelse: nye filer, det de erstatter, og en plan over dem.
const WORK: &str = ".gendannelse";

/// Hvor meget en gendannelse rører.
#[derive(Clone, Copy)]
pub enum Scope<'a> {
    /// Det, et preset ændrer. Af pakkerne kun dem, presettet selv har tilføjet eller fjernet.
    /// `keep` er filer, der skal blive, som de er.
    Preset { packs: &'a [String], keep: &'a [String] },
    Setup,
    /// Også de verdener, der er med i kopien. Nyere verdener bliver liggende.
    Worlds,
}

impl Scope<'_> {
    fn covers(&self, rel: &str, worlds: &HashSet<&str>) -> bool {
        if let Some(w) = world(rel) { return matches!(self, Scope::Worlds) && worlds.contains(w); }
        match self { Scope::Preset { keep, .. } if keep.iter().any(|k| k == rel) => false, Scope::Preset { packs, .. } if rel.starts_with("resourcepacks/") || rel.starts_with("shaderpacks/") => packs.iter().any(|p| p == rel), _ => true }
    }
}

/// Instansens egen opsætning, som en kopi husker.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")] pub mc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub loader: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub loader_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub memory_mb: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub jvm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub java: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub profile: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileRec { pub sha1: String, pub size: u64, pub mtime: f64 }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot { pub id: String, pub at: i64, pub reason: String, pub auto: bool, #[serde(default)] pub settings: Settings, pub files: BTreeMap<String, FileRec> }

#[derive(Clone, Debug)]
pub struct Summary { pub id: String, pub at: i64, pub reason: String, pub auto: bool, pub mc: String, pub mods: usize, pub worlds: usize, pub bytes: u64, /** Kan ikke læses, kun slettes. */ pub damaged: bool }

pub struct Found { pub rel: String, pub size: u64, pub mtime: f64 }

/// Låsefiler og store afledte caches, som spillet selv genskaber.
fn skipped(name: &str) -> bool { let n = name.to_lowercase(); n == "session.lock" || n == "voxy" || n.starts_with("distanthorizons.sqlite") }

pub fn walk(game_dir: &Path, roots: &[&str]) -> Vec<Found> {
    fn visit(base: &Path, rel: String, out: &mut Vec<Found>) {
        if skipped(rel.rsplit('/').next().unwrap_or("")) { return; }
        let path = base.join(&rel);
        let Ok(m) = fs::symlink_metadata(&path) else { return };
        if m.is_dir() {
            for e in fs::read_dir(&path).into_iter().flatten().flatten() { visit(base, format!("{rel}/{}", e.file_name().to_string_lossy()), out); }
        } else if m.is_file() { out.push(Found { rel, size: m.len(), mtime: file_time(&m) }); }
    }
    let mut out = vec![];
    for r in roots { visit(game_dir, r.to_string(), &mut out); }
    out
}

fn world(rel: &str) -> Option<&str> { rel.strip_prefix("saves/")?.split('/').next() }

/// Mapper, der er links til et andet sted. De kommer ikke med i kopier.
pub fn linked(game_dir: &Path) -> Vec<String> {
    let link = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| !m.is_dir() && !m.is_file());
    let mut out: Vec<String> = SETUP.iter().chain(&["saves"]).filter(|r| link(&game_dir.join(r))).map(|r| r.to_string()).collect();
    out.extend(fs::read_dir(game_dir.join("saves")).into_iter().flatten().flatten().filter(|e| link(&e.path())).map(|e| format!("saves/{}", e.file_name().to_string_lossy())));
    out
}

#[derive(Serialize, Deserialize)]
struct Move { rel: String, /** Der lå en fil i forvejen. */ had: bool }

/// Skrivebeskyttede filer kan hverken overskrives eller slettes på Windows.
fn writable(file: &Path) {
    #[allow(clippy::permissions_set_readonly_false)]
    if let Ok(m) = fs::symlink_metadata(file) { let mut p = m.permissions(); if m.is_file() && p.readonly() { p.set_readonly(false); let _ = fs::set_permissions(file, p); } }
}

fn clear(dir: &Path) {
    for e in fs::read_dir(dir).into_iter().flatten().flatten() { if e.file_type().is_ok_and(|t| t.is_dir()) { clear(&e.path()); } else { writable(&e.path()); let _ = fs::remove_file(e.path()); } }
    let _ = fs::remove_dir(dir);
}

/// Sætter alt tilbage efter en gendannelse, der ikke nåede til ende, og rydder op. Gør intet, hvis der ikke er en.
pub fn settle(game_dir: &Path) -> Res<()> {
    let work = game_dir.join(WORK);
    if !work.exists() { return Ok(()); }
    let plan = work.join("plan.json");
    if plan.exists() {
        let moves: Vec<Move> = serde_json::from_value(read_json(&plan)?).map_err(|e| e.to_string())?;
        // Først væk med det nye, så det gamle kan få sin plads igen.
        for m in moves.iter().filter(|m| !m.had) {
            let dest = safe_join(game_dir, &m.rel)?;
            if !safe_join(&work.join("ny"), &m.rel)?.exists() && dest.exists() { writable(&dest); fs::remove_file(&dest).map_err(io)?; }
        }
        for m in moves.iter().filter(|m| m.had) {
            let (old, dest) = (safe_join(&work.join("gammel"), &m.rel)?, safe_join(game_dir, &m.rel)?);
            if old.exists() { writable(&dest); fs::create_dir_all(dest.parent().unwrap()).and_then(|_| fs::rename(&old, &dest)).map_err(io)?; }
        }
        fs::remove_file(&plan).map_err(io)?;
    }
    clear(&work);
    Ok(())
}

pub struct Backups { root: PathBuf, one: Mutex<()> }

pub type Progress<'a> = &'a (dyn Fn(u64, u64) + Sync);

pub struct Make<'a> { pub reason: &'a str, pub auto: bool, pub settings: &'a Settings, pub keep: &'a [String] }

impl Backups {
    pub fn new(root: PathBuf) -> Self { Backups { root, one: Mutex::new(()) } }
    pub fn objects(&self) -> PathBuf { self.root.join("objects") }
    fn object(&self, sha1: &str) -> PathBuf { self.objects().join(&sha1[..2]).join(sha1) }
    fn dir(&self, inst: &str) -> Res<PathBuf> { safe_join(&self.root.join("instances"), inst) }

    /// Alle læselige kopier, nyeste først, og navnene på dem, der ikke kan læses.
    fn read(&self, inst: &str) -> Res<(Vec<Snapshot>, Vec<String>)> {
        let (mut out, mut bad): (Vec<Snapshot>, _) = (vec![], vec![]);
        for e in fs::read_dir(self.dir(inst)?).into_iter().flatten().flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "json") { continue; }
            let snap = read_json(&path).ok().and_then(|v| serde_json::from_value::<Snapshot>(v).ok()).filter(|s| s.files.values().all(|f| f.sha1.len() == 40 && f.sha1.bytes().all(|b| b.is_ascii_hexdigit())));
            match snap { Some(s) => out.push(s), None => bad.push(path.file_stem().unwrap_or_default().to_string_lossy().into_owned()) }
        }
        out.sort_by(|a, b| b.at.cmp(&a.at));
        Ok((out, bad))
    }
    pub fn all(&self, inst: &str) -> Res<Vec<Snapshot>> { Ok(self.read(inst)?.0) }
    pub fn has(&self, inst: &str, snap_id: &str) -> bool { self.all(inst).is_ok_and(|l| l.iter().any(|s| s.id == snap_id)) }

    pub fn list(&self, inst: &str) -> Res<Vec<Summary>> {
        let (good, bad) = self.read(inst)?;
        let at = |id: &str| fs::metadata(self.dir(inst).ok()?.join(format!("{id}.json"))).ok().map(|m| file_time(&m) as i64);
        let broken = bad.into_iter().map(|id| Summary { at: at(&id).unwrap_or(0), id, reason: "Beskadiget kopi".into(), auto: false, mc: String::new(), mods: 0, worlds: 0, bytes: 0, damaged: true });
        let mut out: Vec<Summary> = good.into_iter().map(|s| Summary {
            mods: s.files.keys().filter(|r| r.strip_prefix("mods/").is_some_and(|n| !n.contains('/') && n.to_lowercase().ends_with(".jar"))).count(),
            worlds: s.files.keys().filter_map(|r| world(r)).collect::<HashSet<_>>().len(),
            bytes: s.files.values().map(|f| f.size).sum(),
            id: s.id, at: s.at, reason: s.reason, auto: s.auto, mc: s.settings.mc.unwrap_or_default(), damaged: false,
        }).chain(broken).collect();
        out.sort_by(|a, b| b.at.cmp(&a.at));
        Ok(out)
    }

    fn store(&self, src: &Path, sha1: &str, rel: &str, size: u64) -> Res<()> {
        let dest = self.object(sha1);
        if fs::metadata(&dest).is_ok_and(|m| m.len() == size) { return Ok(()); }
        writable(&dest);
        fs::create_dir_all(dest.parent().unwrap()).map_err(io)?;
        let tmp = beside(&dest, "tmp");
        let r = (|| {
            fs::copy(src, &tmp).map_err(io)?;
            writable(&tmp);
            if sha1_file(&tmp)? != sha1 { return Err(format!("{rel} blev ændret under kopieringen. Luk spillet og prøv igen.")); }
            fs::rename(&tmp, &dest).map_err(io)
        })();
        let _ = fs::remove_file(&tmp);
        r
    }

    pub fn create(&self, inst: &str, game_dir: &Path, m: Make, progress: Progress) -> Res<String> {
        let _one = self.one.lock().unwrap(); // oprydning må ikke fjerne filer, en anden kopi er ved at bruge
        // Gik det galt undervejs, fylder det halve ellers til næste oprydning.
        self.make(inst, game_dir, m, progress).inspect_err(|_| self.collect())
    }

    fn make(&self, inst: &str, game_dir: &Path, m: Make, progress: Progress) -> Res<String> {
        let known = self.all(inst)?;
        let last = known.first();
        let mut roots = SETUP.to_vec();
        roots.push("saves");
        let found = walk(game_dir, &roots);
        let files = Mutex::new(BTreeMap::new());
        let storing: Mutex<HashMap<String, Arc<Mutex<()>>>> = Mutex::default();
        let done = AtomicU64::new(0);
        pool(&found, 8, &|| {}, |f| {
            let src = game_dir.join(&f.rel);
            let old = last.and_then(|l| l.files.get(&f.rel)).filter(|o| o.size == f.size && (o.mtime - f.mtime).abs() < 0.01);
            let sha1 = match old { Some(o) => o.sha1.clone(), None => sha1_file(&src)? };
            // Ens filer deler ét objekt; de skal vente på samme kopiering i stedet for at skrive oven i hinanden.
            let gate = storing.lock().unwrap().entry(sha1.clone()).or_default().clone();
            { let _g = gate.lock().unwrap(); self.store(&src, &sha1, &f.rel, f.size)?; }
            files.lock().unwrap().insert(f.rel.clone(), FileRec { sha1, size: f.size, mtime: f.mtime });
            progress(done.fetch_add(1, SeqCst) + 1, found.len() as u64);
            Ok(())
        })?;
        let files = files.into_inner().unwrap();
        if let Some(l) = last {
            let same = l.files.len() == files.len() && files.iter().all(|(k, f)| l.files.get(k).is_some_and(|o| o.sha1 == f.sha1));
            if m.auto && same && l.settings == *m.settings { return Ok(l.id.clone()); }
        }
        let snap = Snapshot { id: new_id(), at: now_ms().max(last.map_or(0, |l| l.at) + 1), reason: m.reason.into(), auto: m.auto, settings: m.settings.clone(), files };
        write_json(&self.dir(inst)?.join(format!("{}.json", snap.id)), &snap)?;
        // Kopierne før en gendannelse har deres egne pladser, så de ikke bliver skubbet ud af små ændringer.
        for safety in [false, true] {
            let room = KEEP_AUTO - usize::from(m.auto && (m.reason == SAFETY) == safety);
            for s in known.iter().filter(|s| s.auto && (s.reason == SAFETY) == safety && !m.keep.contains(&s.id)).skip(room) { let _ = fs::remove_file(self.dir(inst)?.join(format!("{}.json", s.id))); }
        }
        self.collect();
        Ok(snap.id)
    }

    /// Gør alt klar ved siden af, kontrollerer det og skifter først derefter ud. Går noget galt, sættes alt tilbage.
    /// `finish` får instansens gamle indstillinger. Fejler den, fortrydes filerne også.
    #[allow(clippy::too_many_arguments)]
    pub fn restore(&self, inst: &str, game_dir: &Path, snap_id: &str, scope: Scope, settings: &Settings, keep: &[String], progress: Progress, finish: impl FnOnce(Settings) -> Res<()>) -> Res<()> {
        let _one = self.one.lock().unwrap();
        settle(game_dir)?;
        let snap = self.all(inst)?.into_iter().find(|s| s.id == snap_id).ok_or("Sikkerhedskopien findes ikke længere")?;
        let worlds: HashSet<&str> = snap.files.keys().filter_map(|r| world(r)).collect();
        let mut keep = keep.to_vec();
        keep.push(snap_id.into());
        let safety = self.make(inst, game_dir, Make { reason: SAFETY, auto: true, settings, keep: &keep }, &|_, _| {}).inspect_err(|_| self.collect())?;
        let now = self.all(inst)?.into_iter().find(|s| s.id == safety).ok_or("Sikkerhedskopien kunne ikke læses")?.files;

        // Serverlisten er ikke en del af opsætningen. Den hentes kun frem, hvis den er væk.
        let covered = |rel: &str| scope.covers(rel, &worlds) && (rel != "servers.dat" || !now.contains_key(rel));
        let gone: Vec<&String> = now.keys().filter(|r| !snap.files.contains_key(*r) && covered(r)).collect();
        let wanted: Vec<(&String, &FileRec)> = snap.files.iter().filter(|(rel, f)| covered(rel) && now.get(*rel).is_none_or(|n| n.sha1 != f.sha1)).collect();

        let work = game_dir.join(WORK);
        let done = AtomicU64::new(0);
        let ready = pool(&wanted, 8, &|| {}, |(rel, f)| {
            let from = self.object(&f.sha1);
            if !from.exists() { return Err(format!("Sikkerhedskopien mangler {rel}.")); }
            let to = safe_join(&work.join("ny"), rel)?;
            fs::create_dir_all(to.parent().unwrap()).map_err(io)?;
            fs::copy(&from, &to).map_err(io)?;
            writable(&to);
            if sha1_file(&to)? != f.sha1 {
                // Fjernes, så den næste kopi kan gemme en god udgave, hvis filen stadig findes.
                if sha1_file(&from).is_ok_and(|h| h != f.sha1) { writable(&from); let _ = fs::remove_file(&from); }
                return Err(format!("{rel} er beskadiget i sikkerhedskopien."));
            }
            let file = fs::File::options().write(true).open(&to).map_err(io)?;
            file.set_modified(UNIX_EPOCH + Duration::from_secs_f64((f.mtime / 1000.0).max(0.0))).and_then(|_| file.sync_all()).map_err(io)?;
            progress(done.fetch_add(1, SeqCst) + 1, wanted.len() as u64);
            Ok(())
        });
        if let Err(e) = ready { clear(&work); return Err(format!("{e} Intet er ændret.")); }

        let moves: Vec<Move> = gone.iter().map(|r| Move { rel: r.to_string(), had: true }).chain(wanted.iter().map(|(r, _)| Move { rel: r.to_string(), had: now.contains_key(*r) })).collect();
        let swapped = (|| {
            write_json(&work.join("plan.json"), &moves)?;
            for m in moves.iter().filter(|m| m.had) {
                let (dest, old) = (safe_join(game_dir, &m.rel)?, safe_join(&work.join("gammel"), &m.rel)?);
                fs::create_dir_all(old.parent().unwrap()).and_then(|_| fs::rename(&dest, &old)).map_err(|e| format!("{} er i brug ({e}).", m.rel))?;
            }
            for (rel, _) in &wanted {
                let dest = safe_join(game_dir, rel)?;
                if dest.exists() { return Err(format!("{rel} blev ændret imens.")); }
                let from = safe_join(&work.join("ny"), rel)?;
                fs::create_dir_all(dest.parent().unwrap()).and_then(|_| fs::rename(from, &dest)).map_err(|e| format!("{rel}: {e}."))?;
            }
            finish(snap.settings.clone())?;
            fs::remove_file(work.join("plan.json")).map_err(io) // herfra gælder det nye
        })();
        if let Err(e) = swapped {
            return Err(match settle(game_dir) {
                Ok(()) => format!("{e} Alt er sat tilbage, som det var."),
                Err(b) => format!("{e} Det kunne ikke sættes helt tilbage ({b}). Det prøves igen, næste gang du bruger instansen."),
            });
        }
        clear(&work);
        Ok(())
    }

    pub fn remove(&self, inst: &str, snap_id: &str) -> Res<()> {
        let _one = self.one.lock().unwrap();
        let file = safe_join(&self.dir(inst)?, &format!("{snap_id}.json"))?;
        if file.exists() { fs::remove_file(file).map_err(io)?; }
        self.collect();
        Ok(())
    }

    pub fn remove_all(&self, inst: &str) -> Res<()> {
        let _one = self.one.lock().unwrap();
        let dir = self.dir(inst)?;
        if dir.exists() { fs::remove_dir_all(dir).map_err(io)?; }
        self.collect();
        Ok(())
    }

    /// Fjerner indhold, ingen kopi længere peger på. Kan blot én kopi ikke læses, røres intet, for så vides det ikke, hvad den bruger.
    /// Lykkes det ikke, fylder det lidt mere, men det er ingen grund til at afvise det, brugeren er i gang med.
    fn collect(&self) {
        let mut used = HashSet::new();
        for d in fs::read_dir(self.root.join("instances")).into_iter().flatten().flatten() {
            let Ok((good, bad)) = self.read(&d.file_name().to_string_lossy()) else { return };
            if !bad.is_empty() { return; }
            for s in good { used.extend(s.files.into_values().map(|f| f.sha1)); }
        }
        for d in fs::read_dir(self.objects()).into_iter().flatten().flatten() {
            for f in fs::read_dir(d.path()).into_iter().flatten().flatten() {
                if !used.contains(&*f.file_name().to_string_lossy()) { writable(&f.path()); let _ = fs::remove_file(f.path()); }
            }
        }
    }
}
