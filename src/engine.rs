//! Alt, launcheren kan gøre. Brugerfladen kalder ind her fra baggrundstråde og læser tilstanden under tegning.
use crate::auth::{self, Account};
use crate::backup::{self, Backups, Make, Scope, Settings, Summary};
use crate::content::{base, list_mods, list_packs, own_mods, Pack, set_mod_enabled, Mod};
use crate::files::*;
use crate::install::{Installer, PrepOptions};
use crate::launch::{launch, LaunchOptions, Line};
use crate::optimize::{self, gb, Applied, Plan, Target};
use crate::system::{self, Hardware, Java, Process};
use crate::version::Loader;
use crate::{catalog, folders, modrinth, pack, update};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Stenhuggers app-registrering hos Microsoft. Id'et er offentligt; der findes ingen hemmelig nøgle.
pub const CLIENT_ID: &str = "f06862b8-72ff-4fd3-8b76-98eac8866729";
const LOG_MAX: usize = 2000;
pub const LOGIN_FIRST: &str = "Log ind med en konto, der ejer Minecraft, for at spille.";
const BUSY: &str = "Luk spillet, eller vent til instansen er færdig";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Undo {
    pub snapshot: String,
    pub profile: String,
    /// De ressourcepakker og shaders, presettet selv tilføjede eller fjernede.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub packs: Vec<String>,
    /// De filer i mods, presettet selv lagde ind. Mangler på presets fra før version 1.0.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub mods: Option<Vec<String>>,
}

fn auto() -> String { "auto".into() }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub mc: String,
    pub loader: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub loader_version: Option<String>,
    pub memory_mb: u64,
    #[serde(default)] pub jvm: String,
    #[serde(default = "auto")] pub java: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub profile: Option<String>,
    #[serde(default)] pub created: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub last_played: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub undo: Option<Undo>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub favorite: bool,
    /// Mappens navn under instances. Mangler det, hedder mappen det samme som id'et.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub folder: Option<String>,
    /// Mappens gamle navn, mens den omdøbes, så en afbrydelse midt i det kan redes ud.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub folder_from: Option<String>,
    /// Felter, en anden udgave af launcheren har skrevet, går ikke tabt.
    #[serde(flatten)] pub other: Map<String, Value>,
}

impl Instance {
    pub fn fabric(&self) -> bool { self.kind() == Loader::Fabric }
    pub fn kind(&self) -> Loader { Loader::from(&self.loader) }
    pub fn folder(&self) -> &str { self.folder.as_deref().filter(|f| folders::valid(f)).unwrap_or(&self.id) }
    pub fn used(&self) -> i64 { self.last_played.unwrap_or(self.created) }
    /// Det, en sikkerhedskopi husker om selve instansen (navnet er ikke en del af opsætningen).
    pub fn settings(&self) -> Settings {
        Settings { mc: Some(self.mc.clone()), loader: Some(self.loader.clone()), loader_version: self.loader_version.clone(), memory_mb: Some(self.memory_mb), jvm: Some(self.jvm.clone()), java: Some(self.java.clone()), profile: self.profile.clone() }
    }
    fn set(&mut self, s: Settings) {
        if let Some(mc) = s.mc { self.mc = mc; }
        if let Some(l) = s.loader { self.loader = l; }
        if let Some(m) = s.memory_mb { self.memory_mb = m; }
        self.loader_version = s.loader_version;
        self.jvm = s.jvm.unwrap_or_default();
        self.java = s.java.unwrap_or_else(auto);
        self.profile = s.profile;
    }
}

/// Det, en instans oprettes med. Version og loader ligger fast bagefter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Input { pub name: String, pub mc: String, pub loader: Loader, pub memory_mb: u64, pub jvm: String, pub java: String }

/// Det, man kan rette bagefter, ud over navnet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tuning { pub memory_mb: u64, pub jvm: String, pub java: String }

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Phase { #[default] Idle, Installing, Running, Working }

#[derive(Clone, Default, Debug)]
pub struct Status { pub phase: Phase, pub label: String, pub done: u64, pub total: u64, pub files: bool, pub used_mb: Option<u64>, /** Spillet er bedt om at lukke. */ pub closing: bool, pub error: Option<String> }

#[derive(Clone, Debug, Default)]
pub struct Overview { pub mods: usize, pub off: usize, pub java: String, pub warnings: Vec<String> }

#[derive(Default)]
pub struct State {
    pub instances: Vec<Instance>,
    pub account: Option<Account>,
    pub status: HashMap<String, Status>,
    pub logs: HashMap<String, VecDeque<Line>>,
    active: HashMap<String, Cancel>,
    games: HashMap<String, Process>,
    closing: HashSet<String>,
    login: Option<Cancel>,
    /// Launcheren er ved at skifte sig selv ud; intet nyt må begynde.
    updating: bool,
}

impl State {
    pub fn get(&self, id: &str) -> Res<&Instance> { self.instances.iter().find(|i| i.id == id).ok_or("Instansen findes ikke længere".into()) }
    pub fn status(&self, id: &str) -> Status { self.status.get(id).cloned().unwrap_or_default() }
}

pub struct Engine {
    root: PathBuf,
    installer: Installer,
    backups: Backups,
    state: Mutex<State>,
    hardware: (Mutex<Option<Hardware>>, Condvar),
    pub max_mb: u64,
    /// Noget, brugeren skal vide fra starten.
    pub notice: Option<String>,
    wake: Box<dyn Fn() + Send + Sync>,
}

/// Mappen med instanser, spilfiler og kopier: .stenhugger i AppData, lige ved siden af .minecraft.
pub fn home() -> PathBuf {
    if let Some(h) = std::env::var_os("STENHUGGER_HOME") { return h.into(); }
    let (old, new) = places();
    if in_use(&old) && !in_use(&new) { old } else { new }
}

fn places() -> (PathBuf, PathBuf) {
    let user = PathBuf::from(std::env::var_os("USERPROFILE").or(std::env::var_os("HOME")).unwrap_or_default());
    let data = std::env::var_os("APPDATA").map_or_else(|| user.join(".local").join("share"), PathBuf::from);
    (user.join(".stenhugger"), data.join(".stenhugger"))
}
fn in_use(dir: &Path) -> bool { dir.join("instances.json").exists() }

/// De første udgaver havde mappen direkte i brugerens mappe. Kaldes, før noget i den er åbnet.
/// Et andet program, fx en virusscanner, kan holde mappen optaget et øjeblik, så der prøves i op til tre sekunder.
pub fn move_home() {
    if std::env::var_os("STENHUGGER_HOME").is_some() { return; }
    let (old, new) = places();
    for _ in 0..12 {
        if move_data(&old, &new) || !in_use(&old) || in_use(&new) { return; }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let why = fs::rename(&old, &new).err().map_or("ukendt grund".into(), |e| e.to_string());
    if in_use(&old) { let _ = fs::write(old.join("flytning.log"), format!("Kunne ikke flyttes til {}: {why}\n", new.display())); }
}

/// Flytter hele mappen på én gang eller slet ikke. Er en fil i brug, bliver den liggende til næste start.
pub fn move_data(old: &Path, new: &Path) -> bool {
    if !in_use(old) || in_use(new) { return false; }
    let _ = fs::remove_dir(new); // kun hvis den er tom
    new.parent().is_some_and(|p| fs::create_dir_all(p).is_ok()) && !new.exists() && fs::rename(old, new).is_ok()
}

/// Læser listen over instanser. Er den beskadiget, bruges kopien ved siden af, og den dårlige fil gemmes.
fn read_list(root: &Path) -> Res<(Vec<Instance>, Option<String>)> {
    let (file, spare) = (root.join("instances.json"), root.join("instances-kopi.json"));
    if !file.exists() { return Ok((vec![], None)); }
    let read = |f: &Path| read_json(f).and_then(|v| serde_json::from_value::<Vec<Instance>>(v).map_err(|e| format!("{}: {e}", f.display())));
    match read(&file) {
        Ok(l) => { if !spare.exists() { let _ = write_json(&spare, &l); } Ok((l, None)) }
        // Uden en god kopi må den ikke bare begynde forfra: ellers ville næste gem overskrive listen.
        Err(e) => {
            let l = read(&spare).map_err(|_| e)?;
            fs::rename(&file, root.join(format!("instances-beskadiget-{}.json", now_ms()))).map_err(io)?;
            write_json(&file, &l)?;
            Ok((l, Some("Listen over instanser var beskadiget og er hentet fra en kopi. Tjek, at det hele er her.".into())))
        }
    }
}

impl Engine {
    /// `wake` kaldes, når der er noget nyt at tegne.
    pub fn new(root: PathBuf, wake: Box<dyn Fn() + Send + Sync>) -> Res<Arc<Engine>> {
        let (mut instances, notice) = read_list(&root)?;
        for i in &mut instances {
            // Blev en omdøbning afbrudt, før mappen nåede at skifte navn, ligger verdenerne stadig i den gamle.
            let Some(from) = i.folder_from.take().filter(|f| folders::valid(f)) else { continue };
            let at = |f: &str| root.join("instances").join(f).exists();
            if at(&from) && !at(i.folder()) { i.folder = Some(from); }
        }
        // Spil, der blev ved med at køre, da launcheren sidst blev lukket.
        let mut state = State::default();
        let games: HashMap<String, Process> = read_json(&root.join("koerer.json")).ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        for (id, g) in games.into_iter().filter(|(id, g)| instances.iter().any(|i| i.id == *id) && g.alive()) {
            state.active.insert(id.clone(), Cancel::new());
            state.status.insert(id.clone(), Status { phase: Phase::Running, ..Default::default() });
            state.games.insert(id, g);
        }
        let running = state.games.clone();
        let ids: Vec<String> = instances.iter().map(|i| i.id.clone()).filter(|i| !running.contains_key(i)).collect();
        let account = read_json(&root.join("account-native.json")).ok().and_then(|v| {
            serde_json::from_slice(&system::protect(&B64.decode(v["data"].as_str()?).ok()?, true)?).ok()
        });
        let seed = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(".minecraft"));
        let engine = Arc::new(Engine {
            installer: Installer::new(root.clone(), seed), backups: Backups::new(root.join("backups")),
            state: Mutex::new(State { instances, account, ..state }), hardware: Default::default(),
            max_mb: (system::memory().0 * 4 / 5 / 512 * 512).max(1024), notice, root, wake,
        });
        // Er en mappe i brug, beholder den sit navn til næste gang.
        for id in &ids { let _ = engine.move_folder(id, false); }
        for (id, game) in running { let e = engine.clone(); std::thread::spawn(move || e.follow(&id, game)); }
        let e = engine.clone();
        std::thread::spawn(move || {
            let hw = system::detect();
            *e.hardware.0.lock().unwrap() = Some(hw);
            e.hardware.1.notify_all();
            (e.wake)();
        });
        Ok(engine)
    }

    pub fn state(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|p| p.into_inner()) }
    pub fn hardware_now(&self) -> Option<Hardware> { self.hardware.0.lock().unwrap().clone() }
    pub fn hardware(&self) -> Hardware {
        let mut g = self.hardware.0.lock().unwrap();
        while g.is_none() { g = self.hardware.1.wait(g).unwrap(); }
        g.clone().unwrap()
    }
    #[cfg(feature = "selftest")]
    pub fn fake_hardware(&self, hw: Hardware) { self.hardware(); *self.hardware.0.lock().unwrap() = Some(hw); }

    pub fn instance(&self, id: &str) -> Res<Instance> { self.state().get(id).cloned() }
    fn place(&self, folder: &str) -> PathBuf { self.root.join("instances").join(folder) }
    /// Tager selv låsen på tilstanden, så den må ikke være taget i forvejen.
    pub fn game_dir(&self, id: &str) -> PathBuf { let s = self.state(); self.place(s.get(id).map_or(id, |i| i.folder())) }

    /// Et ledigt mappenavn. `own` er instansen selv, som gerne må beholde sit.
    fn free_folder(&self, s: &State, name: &str, own: Option<&Instance>) -> String {
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase(); // Windows skelner ikke
        folders::free(&folders::name_for(name), |f| {
            if own.is_some_and(|o| same(o.folder(), f)) { return false; }
            fs::symlink_metadata(self.place(f)).is_ok() || s.instances.iter().any(|i| own.is_none_or(|o| o.id != i.id) && same(i.folder(), f))
        })
    }

    /// Laver en ny, tom mappe til en instans, der endnu ikke er på listen.
    fn claim(&self, inst: &mut Instance) -> Res<PathBuf> {
        let s = self.state(); // holdes, så to nye instanser ikke kan få samme navn
        let folder = self.free_folder(&s, &inst.name, None);
        let dir = self.place(&folder);
        fs::create_dir_all(dir.parent().unwrap()).and_then(|_| fs::create_dir(&dir)).map_err(io)?;
        (inst.folder, inst.folder_from) = (Some(folder), None);
        Ok(dir)
    }

    /// Giver mappen navn efter instansen. `exact` fjerner også et nummer, der ikke længere er brug for.
    /// Listen gemmes både før og efter, så den altid kan finde mappen, uanset hvornår det bliver afbrudt.
    fn move_folder(&self, id: &str, exact: bool) -> Res<()> {
        let mut s = self.state();
        let n = s.instances.iter().position(|i| i.id == id).ok_or("Instansen findes ikke længere")?;
        let before = s.instances[n].clone();
        let old = before.folder().to_string();
        if !exact && folders::fits(&old, &folders::name_for(&before.name)) { return Ok(()); }
        let new = self.free_folder(&s, &before.name, Some(&before));
        if new == old { return Ok(()); }
        (s.instances[n].folder, s.instances[n].folder_from) = (Some(new.clone()), Some(old.clone()));
        if let Err(e) = self.save(&s) { s.instances[n] = before; return Err(e); }
        let from = self.place(&old);
        let moved = if from.exists() { fs::rename(&from, self.place(&new)).map_err(io) } else { Ok(()) };
        if moved.is_err() { s.instances[n] = before; } else { s.instances[n].folder_from = None; }
        let _ = self.save(&s); // lykkes det ikke, reder næste start det ud
        moved
    }

    /// Kopien skrives bagefter, så mindst én af de to altid er hel.
    fn save(&self, s: &State) -> Res<()> {
        write_json(&self.root.join("instances.json"), &s.instances)?;
        let _ = write_json(&self.root.join("instances-kopi.json"), &s.instances);
        Ok(())
    }
    fn save_games(&self, s: &State) { let _ = write_json(&self.root.join("koerer.json"), &s.games); }
    /// Retter en instans og gemmer listen.
    fn edit(&self, id: &str, f: impl FnOnce(&mut Instance)) -> Res<()> {
        let mut s = self.state();
        let n = s.instances.iter().position(|i| i.id == id).ok_or("Instansen findes ikke længere")?;
        let before = s.instances[n].clone();
        f(&mut s.instances[n]);
        self.save(&s).inspect_err(|_| s.instances[n] = before)
    }

    pub fn set_status(&self, id: &str, st: Status) { self.state().status.insert(id.into(), st); (self.wake)(); }
    pub fn set_error(&self, id: &str, error: Option<String>) { self.state().status.entry(id.into()).or_default().error = error; (self.wake)(); }
    pub fn working(&self) -> bool { self.state().status.values().any(|s| s.phase == Phase::Working) }

    /// En fremskridtsmåler, der højst opdaterer 12 gange i sekundet.
    fn step<'a>(&'a self, id: &'a str, phase: Phase, files: bool) -> impl Fn(&str, u64, u64) + Sync + 'a {
        let last = Mutex::new(None::<Instant>);
        move |label, done, total| {
            {
                let mut l = last.lock().unwrap();
                if done > 0 && l.is_some_and(|t| t.elapsed() < Duration::from_millis(80)) { return; }
                *l = Some(Instant::now());
            }
            self.set_status(id, Status { phase, label: label.into(), done, total, files, ..Default::default() });
        }
    }

    fn begin(&self, id: &str, phase: Phase, label: &str, busy: &str) -> Res<Cancel> {
        let cancel = Cancel::new();
        let mut s = self.state();
        if s.updating { return Err("Launcheren er ved at opdatere sig selv".into()); }
        if s.active.contains_key(id) { return Err(busy.into()); }
        s.active.insert(id.into(), cancel.clone());
        s.status.insert(id.into(), Status { phase, label: label.into(), ..Default::default() });
        drop(s);
        (self.wake)();
        Ok(cancel)
    }
    fn end(&self, id: &str, error: Option<String>) {
        {
            let mut s = self.state();
            s.active.remove(id);
            s.closing.remove(id);
            if s.games.remove(id).is_some() { self.save_games(&s); }
        }
        self.set_status(id, Status { error, ..Default::default() });
    }

    /// Kører en ændring af instansens filer, mens start og andre ændringer er spærret.
    fn exclusive<T>(&self, id: &str, label: &str, f: impl FnOnce(Instance) -> Res<T>) -> Res<T> {
        let inst = self.instance(id)?;
        self.begin(id, Phase::Working, label, BUSY)?;
        let _end = Defer(|| self.end(id, None)); // også hvis noget går helt galt
        backup::settle(&self.game_dir(id))?;
        f(inst)
    }

    fn backup(&self, inst: &Instance, reason: &str, auto: bool) -> Res<String> {
        let step = self.step(&inst.id, Phase::Working, true);
        let keep: Vec<String> = inst.undo.iter().map(|u| u.snapshot.clone()).collect();
        self.backups.create(&inst.id, &self.game_dir(&inst.id), Make { reason, auto, settings: &inst.settings(), keep: &keep }, &|d, t| step("Tager sikkerhedskopi", d, t))
    }

    fn change_mods(&self, id: &str, reason: &str, f: impl FnOnce(&Path) -> Res<()>) -> Res<()> {
        self.exclusive(id, "Tager sikkerhedskopi", |inst| { self.backup(&inst, reason, true)?; f(&self.game_dir(id)) })
    }

    fn clean_tuning(&self, t: &Tuning) -> Tuning {
        let memory_mb = if t.memory_mb == 0 { 4096 } else { t.memory_mb }.clamp(512, self.max_mb.max(512));
        Tuning { memory_mb, jvm: t.jvm.chars().take(2000).collect(), java: if t.java.is_empty() { auto() } else { t.java.clone() } }
    }

    fn fresh(&self, i: &Input) -> Res<Instance> {
        let name = clean_name(&i.name)?;
        if i.mc.is_empty() || i.mc.contains("..") || !i.mc.chars().all(|c| c.is_ascii_alphanumeric() || "_.- ".contains(c)) { return Err("Vælg en Minecraft-version".into()); }
        let t = self.clean_tuning(&Tuning { memory_mb: i.memory_mb, jvm: i.jvm.clone(), java: i.java.clone() });
        Ok(Instance { id: new_id(), name, mc: i.mc.clone(), loader: i.loader.id().into(), memory_mb: t.memory_mb, jvm: t.jvm, java: t.java, created: now_ms(), ..Default::default() })
    }

    fn add(&self, inst: Instance) -> Res<Instance> { let mut s = self.state(); s.instances.push(inst.clone()); if let Err(e) = self.save(&s) { s.instances.pop(); return Err(e); } Ok(inst) }

    /* ---------- Instanser ---------- */

    pub fn versions(&self) -> Res<Vec<(String, bool)>> {
        Ok(self.installer.manifest()?["versions"].as_array().into_iter().flatten().map(|v| (v["id"].as_str().unwrap_or("").to_string(), v["type"] == "release")).collect())
    }

    /// De Minecraft-versioner, Fabric findes til.
    pub fn fabric_versions(&self) -> Res<HashSet<String>> {
        Ok(get_json("https://meta.fabricmc.net/v2/versions/game").map_err(String::from)?.as_array().into_iter().flatten().filter_map(|v| Some(v["version"].as_str()?.to_string())).collect())
    }

    pub fn forge_versions(&self) -> Res<HashSet<String>> { crate::forge::versions() }

    pub fn create_instance(&self, i: &Input) -> Res<Instance> {
        let mut inst = self.fresh(i)?;
        let dir = self.claim(&mut inst)?;
        self.add(inst).inspect_err(|_| { let _ = fs::remove_dir(&dir); })
    }

    /// Mappen følger med navnet.
    pub fn rename_instance(&self, id: &str, name: &str) -> Res<String> {
        self.exclusive(id, "Omdøber", |inst| {
            let name = clean_name(name)?;
            if name == inst.name { return Ok(String::new()); }
            self.edit(id, |i| i.name = name)?;
            // Et virusprogram eller Stifinder kan holde på mappen et øjeblik.
            for n in 0..6 {
                if n > 0 { std::thread::sleep(Duration::from_millis(150)); }
                if self.move_folder(id, true).is_ok() { return Ok("Navnet er ændret.".into()); }
            }
            Ok("Navnet er ændret. Mappen er i brug og får sit nye navn, næste gang du åbner launcheren.".into())
        })
    }

    /// Hukommelse og Java. Minecraft-versionen og loaderen kan ikke ændres her.
    pub fn tune_instance(&self, id: &str, t: &Tuning) -> Res<String> {
        self.exclusive(id, "Gemmer", |inst| {
            let next = self.clean_tuning(t);
            if next.java != "auto" && next.java != inst.java && !self.hardware().javas.iter().any(|j| j.exe.to_string_lossy() == next.java) { return Err("Vælg en Java fra listen".into()); }
            self.edit(id, |i| { i.memory_mb = next.memory_mb; i.jvm = next.jvm; i.java = next.java; })?;
            Ok("Ændringerne er gemt.".into())
        })
    }

    /// Ændrer kun listen, så det må også ske, mens spillet kører.
    pub fn set_favorite(&self, id: &str, on: bool) -> Res<()> { self.edit(id, |i| i.favorite = on) }

    pub fn delete_instance(&self, id: &str) -> Res<()> {
        self.exclusive(id, "Sletter", |_| {
            let dir = self.game_dir(id);
            // Papirkurven, fordi mappen indeholder spillerens verdener.
            if dir.exists() { trash::delete(&dir).map_err(|e| format!("Mappen kunne ikke flyttes til papirkurven: {e}"))?; }
            let mut s = self.state();
            s.instances.retain(|i| i.id != id);
            self.save(&s)
        })?;
        self.backups.remove_all(id)
    }

    pub fn clone_instance(&self, id: &str) -> Res<Instance> {
        self.exclusive(id, "Kopierer instansen", |inst| {
            let name = format!("{} (kopi)", inst.name.chars().take(32).collect::<String>());
            let mut copy = Instance { id: new_id(), name, created: now_ms(), undo: None, last_played: None, favorite: false, ..inst };
            let to = self.claim(&mut copy)?;
            if let Err(e) = copy_dir(&self.game_dir(id), &to) { let _ = fs::remove_dir_all(&to); return Err(e); }
            self.add(copy)
        })
    }

    pub fn export_instance(&self, id: &str, dest: &Path, worlds: bool) -> Res<String> {
        self.exclusive(id, "Eksporterer", |inst| {
            let loader = self.loader(&inst)?;
            let step = self.step(id, Phase::Working, true);
            let (linked, bundled) = pack::export(&inst.name, &inst.mc, loader.as_ref().map(|(l, v)| (*l, v.as_str())), &self.game_dir(id), dest, worlds, &|d, t| step("Eksporterer", d, t))?;
            Ok(format!("{} er gemt. {linked} filer hentes fra Modrinth, {bundled} ligger i pakken.", dest.file_name().unwrap_or_default().to_string_lossy()))
        })
    }

    pub fn open_folder(&self, id: &str, sub: &str) -> Res<()> {
        self.instance(id)?;
        let dir = self.game_dir(id).join(sub);
        fs::create_dir_all(&dir).map_err(io)?;
        open::that_detached(dir).map_err(io)
    }

    /// Loaderen og dens version: instansens egen, eller den nyeste, som så bliver husket.
    fn loader(&self, inst: &Instance) -> Res<Option<(Loader, String)>> {
        let kind = inst.kind();
        if let Some(v) = inst.loader_version.clone().filter(|_| kind != Loader::None) { return Ok(Some((kind, v))); }
        let v = match kind { Loader::None => return Ok(None), Loader::Fabric => self.installer.fabric_loader(&inst.mc)?, Loader::Forge => self.installer.forge_loader(&inst.mc)? };
        self.edit(&inst.id, |i| i.loader_version = Some(v.clone()))?;
        Ok(Some((kind, v)))
    }

    /* ---------- Overblik, mods og kopier ---------- */

    pub fn overview(&self, id: &str) -> Res<Overview> {
        let inst = self.instance(id)?;
        let hw = self.hardware();
        let mods = list_mods(&self.game_dir(id));
        let on: Vec<&Mod> = mods.iter().filter(|m| m.enabled).collect();
        let need = self.installer.known_java(&inst.mc);
        let own = hw.javas.iter().find(|j| inst.java != "auto" && j.exe.to_string_lossy() == inst.java);
        let java = match (own, &need) {
            (Some(j), _) => format!("Java {}, valgt af dig", j.version),
            (None, Some((major, have))) => format!("Java {}, automatisk", have.clone().unwrap_or(major.to_string())),
            _ => "Vælges automatisk".into(),
        };
        // Kun det, der får spillet til at køre dårligt eller slet ikke.
        let mut warnings = vec![];
        let mem = inst.memory_mb;
        if mem * 10 > hw.ram_mb * 6 { warnings.push(format!("{} er over halvdelen af maskinens hukommelse", gb(mem))); }
        else if on.len() > 10 && mem < 3072 { warnings.push(format!("{} er lidt til {} mods", gb(mem), on.len())); }
        if let (Some(j), Some((major, _))) = (own, &need) { if j.major != *major { warnings.push(format!("Minecraft {} er lavet til Java {major}", inst.mc)); } }
        let links = backup::linked(&self.game_dir(id));
        if !links.is_empty() { warnings.push(format!("{} er et link til en anden mappe og kommer ikke med i kopierne", links.join(", "))); }
        Ok(Overview { mods: on.len(), off: mods.len() - on.len(), java, warnings })
    }

    pub fn mods(&self, id: &str) -> Vec<Mod> { list_mods(&self.game_dir(id)) }

    /// Modrinths side om en installeret mod, fundet ud fra selve filen.
    pub fn mod_page(&self, id: &str, file: &str) -> Res<Option<String>> {
        let sha1 = sha1_file(&self.game_dir(id).join("mods").join(file))?;
        let known = modrinth::by_hash(std::slice::from_ref(&sha1))?;
        Ok(known[&sha1]["project_id"].as_str().map(modrinth::page))
    }

    pub fn toggle_mod(&self, id: &str, file: &str, enabled: bool) -> Res<()> {
        self.change_mods(id, if enabled { "Før en mod blev slået til" } else { "Før en mod blev slået fra" }, |dir| set_mod_enabled(dir, file, enabled))
    }

    /// Flytter mods til papirkurven med én fælles kopi. Går noget galt, sættes alle tilbage.
    pub fn remove_mods(&self, id: &str, files: &[String]) -> Res<String> {
        let reason = if files.len() == 1 { "Før en mod blev fjernet".into() } else { format!("Før {} mods blev fjernet", files.len()) };
        self.undoable(id, &self.instance(id)?.settings(), &reason, |_, dir, _| {
            let have = list_mods(dir);
            // Kun navne fra listen, så en sti udefra aldrig kan ramme andre filer.
            if files.iter().any(|f| !have.iter().any(|m| m.file == *f)) { return Err("En af de valgte mods findes ikke længere.".into()); }
            trash::delete_all(files.iter().map(|f| dir.join("mods").join(f))).map_err(|e| format!("Modsene kunne ikke flyttes til papirkurven: {e}."))
        })
    }

    pub fn packs(&self, id: &str, shelf: catalog::Shelf) -> Vec<Pack> { if shelf == catalog::Shelf::Mods { vec![] } else { list_packs(&self.game_dir(id), shelf.dir()) } }

    /// Flytter en shader eller ressourcepakke til papirkurven. Shaderens egne indstillinger ligger i en tekstfil ved siden af og følger med.
    pub fn remove_pack(&self, id: &str, shelf: catalog::Shelf, file: &str) -> Res<String> {
        let name = self.packs(id, shelf).into_iter().find(|p| p.file == file).ok_or("Pakken findes ikke længere.")?.name;
        self.undoable(id, &self.instance(id)?.settings(), &format!("Før {name} blev fjernet"), |_, dir, _| {
            let sub = dir.join(shelf.dir());
            let own = sub.join(format!("{file}.txt"));
            let gone = [sub.join(file)].into_iter().chain((shelf == catalog::Shelf::Shaders && own.is_file()).then_some(own));
            trash::delete_all(gone).map_err(|e| format!("{name} kunne ikke flyttes til papirkurven: {e}."))
        })
    }

    pub fn add_mods(&self, id: &str, files: &[PathBuf]) -> Res<()> {
        self.change_mods(id, "Før mods blev tilføjet", |dir| {
            fs::create_dir_all(dir.join("mods")).map_err(io)?;
            for f in files { fs::copy(f, dir.join("mods").join(f.file_name().ok_or("Ugyldig fil")?)).map_err(io)?; }
            Ok(())
        })
    }

    /* ---------- Find og opdatér ---------- */

    pub fn find(&self, id: &str, query: &str, shelf: catalog::Shelf, client: bool, offset: usize) -> Res<(Vec<catalog::Hit>, u64)> {
        let inst = self.instance(id)?;
        catalog::search(query, &inst.mc, inst.kind(), shelf, client, offset)
    }
    pub fn installed(&self, id: &str) -> Res<HashSet<String>> { catalog::installed(&self.game_dir(id)) }

    /// Hvad der sker, hvis noget tilføjes, og den opsætning, det er regnet ud fra.
    pub fn prepare_add(&self, id: &str, hit: &catalog::Hit, shelf: catalog::Shelf) -> Res<(catalog::Adding, Settings)> {
        let inst = self.instance(id)?;
        if shelf == catalog::Shelf::Mods { self.can_switch(&inst)?; }
        Ok((catalog::prepare(hit, shelf, &inst.mc, inst.kind(), &self.game_dir(id))?, inst.settings()))
    }
    pub fn check_updates(&self, id: &str) -> Res<(catalog::Check, Settings)> {
        let inst = self.instance(id)?;
        Ok((catalog::check(&inst.mc, inst.kind(), &self.game_dir(id))?, inst.settings()))
    }

    /// En instans uden mod-loader skifter til Fabric, når den får mods. Det kan den kun, hvis Fabric findes til versionen.
    fn can_switch(&self, inst: &Instance) -> Res<()> { if inst.kind() == Loader::None { self.installer.fabric_loader(&inst.mc)?; } Ok(()) }

    /// Sætter filerne tilbage efter en ændring, der fejlede. Giver teksten til brugeren.
    fn roll_back(&self, inst: &Instance, snapshot: &str, reason: &str, e: String) -> String {
        let keep: Vec<String> = inst.undo.iter().map(|u| u.snapshot.clone()).collect();
        match self.backups.restore(&inst.id, &self.game_dir(&inst.id), snapshot, Scope::Setup, &inst.settings(), &keep, &|_, _| {}, |_| Ok(())) {
            Ok(()) => format!("{e} Instansen er sat tilbage, som den var."),
            Err(b) => format!("{e} Den kunne heller ikke sættes tilbage ({b}). Brug kopien \"{reason}\" under Tidligere versioner."),
        }
    }

    /// Tager en kopi, kører ændringen og sætter alt tilbage, hvis den fejler. Giver kopiens id, så den kan fortrydes.
    fn undoable(&self, id: &str, basis: &Settings, reason: &str, f: impl FnOnce(&Instance, &Path, &(dyn Fn(u64, u64) + Sync)) -> Res<()>) -> Res<String> {
        self.exclusive(id, "Tager sikkerhedskopi", |inst| {
            if inst.settings() != *basis { return Err("Instansen er ændret i mellemtiden. Prøv igen.".into()); }
            let snapshot = self.backup(&inst, reason, true)?;
            let step = self.step(id, Phase::Working, false);
            let dir = self.game_dir(id);
            let before = list_mods(&dir);
            match f(&inst, &dir, &|d, t| step("Henter", d, t)) {
                Ok(()) => { self.follow_mods(id, &before, &list_mods(&dir))?; Ok(snapshot) }
                Err(e) => Err(self.roll_back(&inst, &snapshot, reason, e)),
            }
        })
    }

    /// En nyere udgave af en af presettets mods er stadig presettets.
    fn follow_mods(&self, id: &str, before: &[Mod], after: &[Mod]) -> Res<()> {
        let Some(mine) = self.instance(id)?.undo.and_then(|u| u.mods) else { return Ok(()) };
        let new: Vec<String> = after.iter().filter(|a| !a.id.is_empty() && !before.iter().any(|b| b.file == a.file) && before.iter().any(|b| b.id == a.id && mine.iter().any(|m| base(m) == base(&b.file)))).map(|a| a.file.clone()).collect();
        if new.is_empty() { return Ok(()); }
        self.edit(id, |i| if let Some(m) = i.undo.as_mut().and_then(|u| u.mods.as_mut()) { m.extend(new); })
    }

    pub fn add_found(&self, id: &str, plan: &catalog::Adding, basis: &Settings) -> Res<String> {
        self.undoable(id, basis, &format!("Før {} blev installeret", plan.title), |_, dir, progress| {
            catalog::add(plan, dir, progress)?;
            if plan.fabric { self.edit(id, |i| { i.loader = "fabric".into(); i.loader_version = None; })?; }
            Ok(())
        })
    }
    pub fn apply_updates(&self, id: &str, chosen: &[catalog::Update], basis: &Settings) -> Res<String> {
        self.undoable(id, basis, "Før mods blev opdateret", |inst, dir, progress| catalog::update(chosen, &inst.mc, inst.kind(), dir, progress))
    }

    pub fn backups(&self, id: &str) -> Res<Vec<Summary>> { self.backups.list(id) }
    /// Den nyeste kopi, hvor mods, pakker eller indstillinger var anderledes end nu. Har man selv taget den, gælder den også.
    pub fn before_last_change(&self, id: &str) -> Res<Option<Summary>> {
        const ROOTS: [&str; 3] = ["mods", "resourcepacks", "shaderpacks"];
        let now: HashSet<(String, u64)> = backup::walk(&self.game_dir(id), &ROOTS).into_iter().map(|f| (f.rel, f.size)).collect();
        let settings = self.instance(id)?.settings();
        let then = |s: &backup::Snapshot| s.files.iter().filter(|(r, _)| ROOTS.iter().any(|d| r.split('/').next() == Some(d))).map(|(r, f)| (r.clone(), f.size)).collect::<HashSet<_>>();
        let Some(found) = self.backups.all(id)?.into_iter().find(|s| s.reason != backup::SAFETY && (s.settings != settings || then(s) != now)) else { return Ok(None) };
        Ok(self.backups.list(id)?.into_iter().find(|s| s.id == found.id))
    }
    pub fn create_backup(&self, id: &str) -> Res<()> { self.exclusive(id, "Tager sikkerhedskopi", |inst| self.backup(&inst, "Taget af dig", false).map(|_| ())) }

    pub fn delete_backup(&self, id: &str, snap: &str) -> Res<()> {
        self.exclusive(id, "Sletter kopi", |inst| {
            self.backups.remove(id, snap)?;
            if inst.undo.is_some_and(|u| u.snapshot == snap) { self.edit(id, |i| i.undo = None)?; }
            Ok(())
        })
    }

    fn restore(&self, inst: &Instance, snap: &str, scope: Scope) -> Res<()> {
        let step = self.step(&inst.id, Phase::Working, true);
        let keep: Vec<String> = inst.undo.iter().map(|u| u.snapshot.clone()).collect();
        self.backups.restore(&inst.id, &self.game_dir(&inst.id), snap, scope, &inst.settings(), &keep, &|d, t| step("Gendanner", d, t), |settings| self.edit(&inst.id, |i| {
            // Er det samme preset stadig slået til, kan det også stadig slås fra.
            if settings.profile.is_none() || settings.profile != i.profile { i.undo = None; }
            i.set(settings);
        }))
    }
    pub fn restore_backup(&self, id: &str, snap: &str, worlds: bool) -> Res<()> { self.exclusive(id, "Gendanner", |inst| self.restore(&inst, snap, if worlds { Scope::Worlds } else { Scope::Setup })) }

    /* ---------- Presets ---------- */

    /// Et forslag og den opsætning, det er regnet ud fra.
    pub fn plan(&self, id: &str, profile: &str) -> Res<(Plan, Settings)> {
        let inst = self.instance(id)?;
        if inst.kind() == Loader::Forge { return Err("Presets er lavet til Fabric.".into()); }
        self.can_switch(&inst)?;
        let need = self.installer.required_java(&inst.mc)?;
        // Uden kopien fra før kan man ikke se, hvad der var ens eget, og så bliver alt liggende.
        let first = match &inst.undo { Some(u) => self.backups.all(id)?.into_iter().find(|s| s.id == u.snapshot), None => None };
        let before: Vec<String> = first.iter().flat_map(|s| &s.files).filter(|(rel, _)| rel.starts_with("mods/") || rel.starts_with("shaderpacks/")).map(|(_, f)| f.sha1.clone()).collect();
        let t = Target { mc: &inst.mc, fabric: inst.fabric(), memory_mb: inst.memory_mb, java: &inst.java, old: inst.profile.as_deref().filter(|_| first.is_some()), before: &before, mine: inst.undo.as_ref().and_then(|u| u.mods.as_deref()) };
        Ok((optimize::plan(&t, &self.game_dir(id), profile, &self.hardware(), need)?, inst.settings()))
    }

    pub fn apply_plan(&self, id: &str, plan: &Plan, basis: &Settings, ids: &[String]) -> Res<()> {
        self.exclusive(id, "Tager sikkerhedskopi", |inst| {
            if inst.settings() != *basis { return Err("Instansen er ændret siden forslaget. Vælg presettet igen.".into()); }
            let name = optimize::profile(&plan.profile).ok_or("Ukendt preset")?.name;
            let snapshot = self.backup(&inst, &format!("Før presettet {name}"), true)?;
            let step = self.step(id, Phase::Working, false);
            let dir = self.game_dir(id);
            let packs = || backup::walk(&dir, &["resourcepacks", "shaderpacks"]).into_iter().map(|f| f.rel).collect::<HashSet<_>>();
            let before = packs();
            let had: HashSet<String> = list_mods(&dir).into_iter().map(|m| m.file).collect();
            step("Henter mods", 0, 0);
            let result = optimize::apply(inst.fabric(), &inst.mc, &dir, plan, ids, &|d, t| step("Henter mods", d, t)).and_then(|a: Applied| self.edit(id, |i| {
                if a.fabric { i.loader = "fabric".into(); i.loader_version = None; }
                if let Some(m) = a.memory_mb { i.memory_mb = m.min(self.max_mb); }
                if a.auto_java { i.java = auto(); }
                i.profile = Some(plan.profile.clone());
                // Skifter man fra et andet preset, går vejen tilbage stadig til før det første.
                let first = inst.undo.as_ref().filter(|_| inst.profile.is_some()).map_or(&snapshot, |u| &u.snapshot).clone();
                let mut own: HashSet<String> = inst.undo.iter().filter(|u| u.snapshot == first).flat_map(|u| u.packs.iter().cloned()).collect();
                own.extend(before.symmetric_difference(&packs()).cloned());
                let mut packs: Vec<String> = own.into_iter().collect();
                packs.sort();
                let new = list_mods(&dir).into_iter().map(|m| m.file).filter(|f| !had.contains(f));
                let mods = match inst.undo.as_ref().filter(|u| u.snapshot == first) { Some(u) => u.mods.clone().map(|m| m.into_iter().chain(new).collect()), None => Some(new.collect()) };
                i.undo = Some(Undo { snapshot: first, profile: name.into(), packs, mods });
            }));
            result.map_err(|e| self.roll_back(&inst, &snapshot, &format!("Før presettet {name}"), e))
        })
    }

    /// Slår presettet fra: instansen bliver, som den var før, men med de mods, man selv har tilføjet siden, og det nuværende gemmes som en kopi.
    /// Er kopien fra dengang væk, bliver mods liggende, og kun navnet på presettet fjernes. Så er svaret falsk.
    pub fn undo_plan(&self, id: &str) -> Res<bool> {
        self.exclusive(id, "Fjerner presettet", |inst| {
            let undo = inst.undo.as_ref().filter(|u| self.backups.has(id, &u.snapshot));
            if let Some(u) = undo {
                self.backup(&inst, &format!("Før {} blev fjernet", u.profile), true)?;
                let dir = self.game_dir(id);
                let own = match &u.mods {
                    Some(m) => {
                        let first = self.backups.all(id)?.into_iter().find(|s| s.id == u.snapshot).ok_or("Sikkerhedskopien findes ikke længere")?;
                        let before: Vec<String> = first.files.keys().filter_map(|r| r.strip_prefix("mods/")).map(String::from).collect();
                        own_mods(&dir, &before, m)
                    }
                    None => vec![],
                };
                let keep: Vec<String> = own.iter().map(|m| format!("mods/{}", m.file)).collect();
                self.restore(&inst, &u.snapshot, Scope::Preset { packs: &u.packs, keep: &keep })?;
                if !own.is_empty() {
                    // Har man selv opdateret en mod siden, må den gamle udgave ikke ligge ved siden af.
                    for m in list_mods(&dir).iter().filter(|m| !m.id.is_empty() && own.iter().any(|o| o.id == m.id) && !own.iter().any(|o| o.file == m.file)) { fs::remove_file(dir.join("mods").join(&m.file)).map_err(io)?; }
                    self.edit(id, |i| { i.loader = inst.loader.clone(); i.loader_version = inst.loader_version.clone(); })?;
                }
            }
            self.edit(id, |i| { i.profile = None; i.undo = None; })?;
            Ok(undo.is_some())
        })
    }

    /* ---------- Spil ---------- */

    fn own_java(&self, inst: &Instance) -> Res<Option<Java>> {
        if inst.java == "auto" { return Ok(None); }
        self.hardware().javas.into_iter().find(|j| j.exe.to_string_lossy() == inst.java).map(Some).ok_or("Den valgte Java er ikke længere installeret. Vælg \"Automatisk\" under Avanceret på Overblik.".into())
    }

    /// Henter det, der mangler, og starter spillet. Vender tilbage, når spillet er lukket.
    pub fn play(&self, id: &str, repair: bool) -> Res<()> {
        let inst = self.instance(id)?;
        let account = self.state().account.clone().ok_or(LOGIN_FIRST)?;
        let cancel = self.begin(id, Phase::Installing, "Gør klar", "Instansen er allerede i gang")?;
        self.state().logs.insert(id.into(), VecDeque::new());
        let result = self.run(&inst, account, &cancel, repair);
        self.end(id, result.err().filter(|_| !cancel.stopped()));
        Ok(())
    }

    fn run(&self, inst: &Instance, account: Account, cancel: &Cancel, repair: bool) -> Res<()> {
        let id = &inst.id;
        let user = auth::refresh(&account, cancel)?;
        if user != account { self.save_account(Some(user.clone()))?; }
        let dir = self.game_dir(id);
        backup::settle(&dir)?;
        let loader = self.loader(inst)?;
        let own_java = self.own_java(inst)?;
        let step = self.step(id, Phase::Installing, false);
        let prep = self.installer.prepare(PrepOptions { mc: &inst.mc, loader: loader.as_ref().map(|(l, v)| (*l, v.as_str())), own_java, game_dir: &dir, cancel, full: repair, status: &step })?;
        cancel.check()?;
        // Loggen samles i en kø, så en meget snakkesalig mod ikke kan bremse brugerfladen.
        let (tx, rx) = std::sync::mpsc::channel::<Line>();
        let mut child = launch(&prep, &LaunchOptions { game_dir: &dir, account: Some(&user), memory_mb: inst.memory_mb, extra_jvm: &inst.jvm }, Arc::new(move |l| { let _ = tx.send(l); }))?;
        // Huskes på disken, så instansen også er spærret, hvis launcheren bliver lukket og åbnet imens.
        let game = Process::of(child.id());
        if let Some(g) = game { let mut s = self.state(); s.games.insert(id.clone(), g); self.save_games(&s); }
        // Kan listen ikke gemmes, kører spillet stadig, og det skal instansen vise.
        let _ = self.edit(id, |i| i.last_played = Some(now_ms()));
        self.show_running(id, None);
        let mut measured = Instant::now();
        let code = loop {
            let ended = match child.try_wait() { Ok(e) => e, Err(_) if game.is_some_and(|g| g.alive()) => None, Err(e) => return Err(io(e)) };
            let lines: Vec<Line> = rx.try_iter().collect();
            if !lines.is_empty() {
                let mut s = self.state();
                let log = s.logs.entry(id.clone()).or_default();
                log.extend(lines);
                while log.len() > LOG_MAX { log.pop_front(); }
                drop(s);
                (self.wake)();
            }
            if let Some(st) = ended { break st.code(); }
            if cancel.stopped() { let _ = child.kill(); }
            if measured.elapsed() > Duration::from_secs(5) {
                measured = Instant::now();
                self.show_running(id, system::memory_of(child.id()));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        match code { Some(0) => Ok(()), Some(c) => Err(format!("Minecraft lukkede med fejlkode {c}.")), None => Ok(()) }
    }

    fn show_running(&self, id: &str, used_mb: Option<u64>) {
        let closing = self.state().closing.contains(id);
        let label = if closing { "Lukker spillet, når verdenen er gemt" } else { "" };
        self.set_status(id, Status { phase: Phase::Running, label: label.into(), used_mb, closing, ..Default::default() });
    }

    /// Holder øje med et spil, der blev startet, før launcheren sidst blev lukket.
    fn follow(&self, id: &str, game: Process) {
        let cancel = self.state().active.get(id).cloned().unwrap_or_else(Cancel::new);
        let mut measured = None::<Instant>;
        while game.alive() {
            if cancel.stopped() { game.kill(); }
            if measured.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) { measured = Some(Instant::now()); self.show_running(id, system::memory_of(game.pid)); }
            std::thread::sleep(Duration::from_millis(200));
        }
        self.end(id, None);
    }

    /// Stopper det, der er i gang. Et spil bliver bedt om at lukke, så det selv gemmer først. `force` lukker det med det samme.
    pub fn stop(&self, id: &str, force: bool) {
        let (cancel, game) = { let s = self.state(); (s.active.get(id).cloned(), s.games.get(id).copied()) };
        if !force && game.is_some_and(|g| g.close()) { self.state().closing.insert(id.into()); self.show_running(id, None); return; }
        if let Some(c) = cancel { c.stop(); }
    }

    /// Når launcheren lukker, skal Forges installationsprogram ikke blive ved alene.
    pub fn stop_installing(&self) {
        let installing = |s: &State| s.status.iter().filter(|(_, x)| x.phase == Phase::Installing).filter_map(|(id, _)| s.active.get(id).cloned()).collect::<Vec<_>>();
        for c in installing(&self.state()) { c.stop(); }
        for _ in 0..20 { if installing(&self.state()).is_empty() { return; } std::thread::sleep(Duration::from_millis(50)); }
    }

    /* ---------- Opdatering af launcheren ---------- */

    pub fn check_update(&self) -> Res<Option<update::Release>> { update::check(&update::Source::official(), VERSION) }

    /// Om et spil kører, eller en instans er ved at blive ændret.
    pub fn busy(&self) -> bool { !self.state().active.is_empty() }

    /// Henter den nye udgave, skifter den ind og starter den. Bagefter skal denne lukke.
    pub fn install_update(&self, r: &update::Release, on_bytes: &(dyn Fn(i64) + Sync)) -> Res<()> {
        let exe = std::env::current_exe().map_err(io)?;
        let new = update::fetch(&update::Source::official(), r, &exe, &Cancel::new(), on_bytes)?;
        {
            let mut s = self.state();
            if !s.active.is_empty() { let _ = fs::remove_file(&new); return Err("Luk spillet først.".into()); }
            s.updating = true;
        }
        update::swap(&exe, &new, update::start).inspect_err(|_| self.state().updating = false)
    }

    /* ---------- Login ---------- */

    fn save_account(&self, a: Option<Account>) -> Res<()> {
        let file = self.root.join("account-native.json");
        match &a {
            // Hellere logge ind igen end at gemme nøgler i klartekst.
            Some(a) => if let Some(data) = system::protect(&serde_json::to_vec(a).map_err(|e| e.to_string())?, false) { write_json(&file, &json!({ "data": B64.encode(data) }))?; },
            None => if file.exists() { fs::remove_file(&file).map_err(io)?; },
        }
        self.state().account = a;
        (self.wake)();
        Ok(())
    }

    /// Starter login. `on_code` får koden, brugeren skal skrive hos Microsoft. Ok(false) betyder annulleret.
    pub fn login(&self, on_code: impl FnOnce(String)) -> Res<bool> {
        let cancel = Cancel::new();
        if let Some(old) = self.state().login.replace(cancel.clone()) { old.stop(); }
        let code = auth::start_login(CLIENT_ID)?;
        if cancel.stopped() { return Ok(false); }
        on_code(code.user.clone());
        match auth::wait_for_login(CLIENT_ID, &code, &cancel) {
            _ if cancel.stopped() => Ok(false),
            Ok(a) => self.save_account(Some(a)).map(|_| true),
            Err(e) => Err(e),
        }
    }
    pub fn cancel_login(&self) { if let Some(c) = self.state().login.take() { c.stop(); } }
    pub fn logout(&self) -> Res<()> { self.save_account(None) }
}

struct Defer<F: Fn()>(F);
impl<F: Fn()> Drop for Defer<F> { fn drop(&mut self) { (self.0)(); } }

fn clean_name(name: &str) -> Res<String> {
    let name: String = name.trim().chars().take(40).collect();
    if name.is_empty() { Err("Giv instansen et navn".into()) } else { Ok(name.trim_end().into()) }
}

fn copy_dir(from: &Path, to: &Path) -> Res<()> {
    fs::create_dir_all(to).map_err(io)?;
    for e in fs::read_dir(from).into_iter().flatten() {
        let e = e.map_err(io)?;
        if fs::metadata(e.path()).map_err(io)?.is_dir() { copy_dir(&e.path(), &to.join(e.file_name()))?; } else { fs::copy(e.path(), to.join(e.file_name())).map_err(io)?; }
    }
    Ok(())
}
