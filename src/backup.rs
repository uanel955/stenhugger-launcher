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
pub struct Summary { pub id: String, pub at: i64, pub reason: String, pub auto: bool, pub mc: String, pub mods: usize, pub worlds: usize, pub bytes: u64 }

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

fn is_world(rel: &str) -> bool { rel.starts_with("saves/") }

pub struct Backups { root: PathBuf, one: Mutex<()> }

pub type Progress<'a> = &'a (dyn Fn(u64, u64) + Sync);

pub struct Make<'a> { pub reason: &'a str, pub auto: bool, pub settings: &'a Settings, pub keep: &'a [String] }

impl Backups {
    pub fn new(root: PathBuf) -> Self { Backups { root, one: Mutex::new(()) } }
    pub fn objects(&self) -> PathBuf { self.root.join("objects") }
    fn object(&self, sha1: &str) -> PathBuf { self.objects().join(&sha1[..2]).join(sha1) }
    fn dir(&self, inst: &str) -> Res<PathBuf> { safe_join(&self.root.join("instances"), inst) }

    pub fn all(&self, inst: &str) -> Res<Vec<Snapshot>> {
        let mut out: Vec<Snapshot> = vec![];
        for e in fs::read_dir(self.dir(inst)?).into_iter().flatten().flatten() {
            if e.path().extension().is_some_and(|x| x == "json") { out.push(serde_json::from_value(read_json(&e.path())?).map_err(|e| e.to_string())?); }
        }
        if out.iter().any(|s| s.files.values().any(|f| f.sha1.len() != 40)) { return Err("En sikkerhedskopi er beskadiget".into()); }
        out.sort_by(|a, b| b.at.cmp(&a.at));
        Ok(out)
    }

    pub fn list(&self, inst: &str) -> Res<Vec<Summary>> {
        Ok(self.all(inst)?.into_iter().map(|s| Summary {
            mods: s.files.keys().filter(|r| r.strip_prefix("mods/").is_some_and(|n| !n.contains('/') && n.to_lowercase().ends_with(".jar"))).count(),
            worlds: s.files.keys().filter_map(|r| r.strip_prefix("saves/")?.split('/').next()).collect::<HashSet<_>>().len(),
            bytes: s.files.values().map(|f| f.size).sum(),
            id: s.id, at: s.at, reason: s.reason, auto: s.auto, mc: s.settings.mc.unwrap_or_default(),
        }).collect())
    }

    fn store(&self, src: &Path, sha1: &str, rel: &str) -> Res<()> {
        let dest = self.object(sha1);
        if dest.exists() { return Ok(()); }
        fs::create_dir_all(dest.parent().unwrap()).map_err(io)?;
        let tmp = beside(&dest, "tmp");
        let r = (|| {
            fs::copy(src, &tmp).map_err(io)?;
            if sha1_file(&tmp)? != sha1 { return Err(format!("{rel} blev ændret under kopieringen. Luk spillet og prøv igen.")); }
            fs::rename(&tmp, &dest).map_err(io)
        })();
        let _ = fs::remove_file(&tmp);
        r
    }

    pub fn create(&self, inst: &str, game_dir: &Path, m: Make, progress: Progress) -> Res<String> {
        let _one = self.one.lock().unwrap(); // oprydning må ikke fjerne filer, en anden kopi er ved at bruge
        self.make(inst, game_dir, m, progress)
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
            { let _g = gate.lock().unwrap(); self.store(&src, &sha1, &f.rel)?; }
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
        let stale: Vec<_> = known.iter().filter(|s| s.auto && !m.keep.contains(&s.id)).skip(KEEP_AUTO - 1).collect();
        for s in &stale { fs::remove_file(self.dir(inst)?.join(format!("{}.json", s.id))).map_err(io)?; }
        if !stale.is_empty() { self.collect()?; }
        Ok(snap.id)
    }

    /// `all` tager også verdenerne med. Returnerer instansens gamle indstillinger.
    pub fn restore(&self, inst: &str, game_dir: &Path, snap_id: &str, all: bool, settings: &Settings, keep: &[String], progress: Progress) -> Res<Settings> {
        let _one = self.one.lock().unwrap();
        let snap = self.all(inst)?.into_iter().find(|s| s.id == snap_id).ok_or("Sikkerhedskopien findes ikke længere")?;
        let wanted: Vec<_> = snap.files.iter().filter(|(rel, _)| all || !is_world(rel)).collect();
        for (rel, f) in &wanted { if !self.object(&f.sha1).exists() { return Err(format!("Sikkerhedskopien mangler {rel}. Intet er ændret.")); } }
        let mut keep = keep.to_vec();
        keep.push(snap_id.into());
        let safety = self.make(inst, game_dir, Make { reason: "Før gendannelse", auto: true, settings, keep: &keep }, &|_, _| {})?;
        let now = self.all(inst)?.into_iter().find(|s| s.id == safety).ok_or("Sikkerhedskopien kunne ikke læses")?.files;
        for rel in now.keys().filter(|r| !snap.files.contains_key(*r) && (all || !is_world(r))) { fs::remove_file(safe_join(game_dir, rel)?).map_err(io)?; }
        let done = AtomicU64::new(0);
        pool(&wanted, 8, &|| {}, |(rel, f)| {
            if now.get(*rel).is_none_or(|n| n.sha1 != f.sha1) {
                let dest = safe_join(game_dir, rel)?;
                fs::create_dir_all(dest.parent().unwrap()).map_err(io)?;
                let tmp = beside(&dest, "part");
                let r = fs::copy(self.object(&f.sha1), &tmp)
                    .and_then(|_| fs::File::options().write(true).open(&tmp)?.set_modified(UNIX_EPOCH + Duration::from_secs_f64((f.mtime / 1000.0).max(0.0))))
                    .and_then(|_| fs::rename(&tmp, &dest)).map_err(io);
                let _ = fs::remove_file(&tmp);
                r?;
            }
            progress(done.fetch_add(1, SeqCst) + 1, wanted.len() as u64);
            Ok(())
        })?;
        Ok(snap.settings)
    }

    pub fn remove(&self, inst: &str, snap_id: &str) -> Res<()> {
        let _one = self.one.lock().unwrap();
        if !self.all(inst)?.iter().any(|s| s.id == snap_id) { return Ok(()); }
        fs::remove_file(self.dir(inst)?.join(format!("{snap_id}.json"))).map_err(io)?;
        self.collect()
    }

    pub fn remove_all(&self, inst: &str) -> Res<()> {
        let _one = self.one.lock().unwrap();
        let dir = self.dir(inst)?;
        if dir.exists() { fs::remove_dir_all(dir).map_err(io)?; }
        self.collect()
    }

    /// Fjerner indhold, ingen kopi længere peger på. En ulæselig liste stopper oprydningen.
    fn collect(&self) -> Res<()> {
        let mut used = HashSet::new();
        for d in fs::read_dir(self.root.join("instances")).into_iter().flatten().flatten() {
            for s in self.all(&d.file_name().to_string_lossy())? { used.extend(s.files.into_values().map(|f| f.sha1)); }
        }
        for d in fs::read_dir(self.objects()).into_iter().flatten().flatten() {
            for f in fs::read_dir(d.path()).into_iter().flatten().flatten() {
                if !used.contains(&*f.file_name().to_string_lossy()) { fs::remove_file(f.path()).map_err(io)?; }
            }
        }
        Ok(())
    }
}
