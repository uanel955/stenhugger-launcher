use crate::content::{base, edit_options, list_mods, read_options, set_mod_enabled};
use crate::files::*;
use crate::modrinth;
use crate::system::Hardware;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct ModInfo { pub slug: &'static str, pub name: &'static str, pub why: &'static str, pub shader: bool, pub excludes: Option<&'static str>, /** Nogle servere forbyder den. */ pub warn: bool }

const fn m(slug: &'static str, name: &'static str, why: &'static str) -> ModInfo { ModInfo { slug, name, why, shader: false, excludes: None, warn: false } }

/// Vores egen lille mod med FPS og CPS. Den ligger i launcheren og hentes ikke. Kilden er i mappen `mod`.
pub const COUNTER: &str = "stenhugger-counter";
const COUNTER_VERSION: &str = "1.1.0";
fn counter(mc: &str) -> Option<&'static [u8]> {
    if mc.starts_with("26.") { Some(include_bytes!("../assets/stenhugger-fps-cps-26.jar")) }
    else if mc == "1.21" || mc.starts_with("1.21.") { Some(include_bytes!("../assets/stenhugger-fps-cps-1.21.jar")) } else { None }
}

static MODS: [ModInfo; 22] = [
    m("sodium", "Sodium", "Tegner verdenen langt mere effektivt. Giver normalt den største forbedring."),
    m("lithium", "Lithium", "Gør spillets egen logik hurtigere uden at ændre, hvordan det opfører sig."),
    m("ferrite-core", "FerriteCore", "Sænker hukommelsesforbruget."),
    m("entityculling", "Entity Culling", "Springer væsener og kister over, som du alligevel ikke kan se."),
    m("immediatelyfast", "ImmediatelyFast", "Gør tekst, menuer og partikler hurtigere at tegne."),
    m("iris", "Iris", "Gør det muligt at bruge shaders sammen med Sodium."),
    ModInfo { shader: true, ..m("complementary-reimagined", "Complementary Reimagined", "En shaderpakke. Den lægges klar, og du slår den til i spillet under Videoindstillinger.") },
    ModInfo { shader: true, ..m("photon-shader", "Photon", "En flot shaderpakke. Den lægges klar, og du slår den til i spillet under Videoindstillinger.") },
    m("distanthorizons", "Distant Horizons", "Viser forenklet landskab langt væk. Bruger mere diskplads og VRAM."),
    ModInfo { excludes: Some("distanthorizons"), ..m("voxy", "Voxy", "Et alternativ til Distant Horizons, stadig under udvikling. Vælg kun én af dem.") },
    m("ok-zoomer", "Zoom", "Hold C nede for at zoome."),
    m("badoptimizations", "BadOptimizations", "Sparer arbejde, der ikke har med tegning at gøre, så processoren får mindre at lave."),
    m("better-block-entities", "Better Block Entities", "Tegner kister, skilte og senge meget hurtigere, især når der er mange af dem."),
    m("dynamic-fps", "Dynamic FPS", "Bruger næsten ingen kræfter, når spillet ligger i baggrunden."),
    m("modmenu", "Mod Menu", "En knap i spillets menu, hvor du kan se dine mods og ændre deres indstillinger."),
    m(COUNTER, "FPS og CPS på skærmen", "Vores egen lille mod. Viser billeder og klik i sekundet i hjørnet. Indstillingerne ligger i Mod Menu."),
    m("evergreenhud", "EvergreenHUD og OneConfig", "Viser FPS og CPS og åbner en stor menu på højre Shift."),
    ModInfo { warn: true, ..m("gamma-utils", "Fullbright", "Lyst overalt, også i huler. G slår det til og fra. Nogle servere forbyder det, så tjek reglerne først.") },
    ModInfo { warn: true, ..m("freecam", "Freecam", "Flyv rundt med kameraet, mens du selv bliver stående. F4 slår det til og fra. Nogle servere forbyder det.") },
    m("litematica", "Litematica", "Viser en tegning af det, du vil bygge, inde i verdenen. M åbner menuen."),
    m("wwaypoints", "Waypoints", "Gem steder i verdenen, og find tilbage til dem."),
    m("c2me-fabric", "C2ME", "Danner nyt landskab på flere kerner. Kan give problemer sammen med andre mods."),
];
fn info(slug: &str) -> Option<&'static ModInfo> { MODS.iter().find(|m| m.slug == slug) }

pub const CORE: [&str; 6] = ["sodium", "lithium", "ferrite-core", "entityculling", "immediatelyfast", "dynamic-fps"];

/// Målt den 1. januar 2027 i Minecraft 26.4.1, 1920×1080, med 150 dyr og 200 kister omkring spilleren. Begge tal er med samme hukommelsesindstilling (G1): én kørsel uden mods og gennemsnittet af to med Founder's choice.
pub const MEASURED: [(&str, u32); 2] = [("Ren Minecraft", 410), ("Founder's choice", 625)];

pub struct Profile { pub id: &'static str, pub name: &'static str, pub about: &'static str, extra: &'static [&'static str], experimental: &'static [&'static str], /** Vises i presettet, men er ikke valgt fra start. */ optional: &'static [&'static str] }

pub static PROFILES: [Profile; 4] = [
    Profile { id: "founder", name: "Founder's choice", about: "Zoom, FPS, CPS, fullbright, freecam og shaders.", extra: &["badoptimizations", "modmenu", COUNTER, "ok-zoomer", "gamma-utils", "iris", "freecam", "litematica"], experimental: &[], optional: &["photon-shader", "wwaypoints"] },
    Profile { id: "lunar", name: "Lunar-stil", about: "FPS, CPS, zoom og en stor menu på højre Shift.", extra: &["badoptimizations", "evergreenhud", "ok-zoomer", "gamma-utils", "iris"], experimental: &[], optional: &[] },
    Profile { id: "fps", name: "Maksimal FPS", about: "Flest billeder i sekundet og lavest forsinkelse.", extra: &["better-block-entities"], experimental: &["c2me-fabric"], optional: &[] },
    Profile { id: "quality", name: "Flot grafik", about: "Shaders og højere visuelle indstillinger.", extra: &["badoptimizations", "iris", "complementary-reimagined"], experimental: &["distanthorizons"], optional: &[] },
];
impl Profile {
    fn slugs(&self) -> impl Iterator<Item = &'static str> { CORE.iter().chain(self.extra).chain(self.optional).chain(self.experimental).copied() }
}
pub fn profile(id: &str) -> Option<&'static Profile> { PROFILES.iter().find(|p| p.id == id) }

fn wanted_options(profile: &str, hw: &Hardware) -> Vec<(&'static str, String)> {
    let v = hw.vram_mb;
    let o = |r: u32, s: u32, extra: &[(&'static str, &str)]| {
        let mut l = vec![("renderDistance", r.to_string()), ("simulationDistance", s.to_string())];
        l.extend(extra.iter().map(|(k, v)| (*k, v.to_string())));
        l
    };
    match profile {
        "fps" => o(10, 6, &[("enableVsync", "false"), ("maxFps", "260"), ("particles", "1"), ("entityShadows", "false"), ("biomeBlendRadius", "1")]),
        "quality" => o(if v >= 7500 { 20 } else { 12 }, 10, &[("particles", "0"), ("entityShadows", "true"), ("biomeBlendRadius", "5")]),
        _ => o(if v >= 6000 { 16 } else { 12 }, 8, &[("particles", "0"), ("entityShadows", "true"), ("biomeBlendRadius", "2")]),
    }
}

fn option_name(k: &str) -> &str {
    match k { "renderDistance" => "Synsvidde", "simulationDistance" => "Simulationsafstand", "enableVsync" => "VSync", "maxFps" => "FPS-grænse", "particles" => "Partikler", "entityShadows" => "Skygger under væsener", "biomeBlendRadius" => "Biome-overgange", _ => k }
}
fn show(k: &str, v: &str) -> String {
    match (k, v) {
        ("particles", "0") => "alle", ("particles", "1") => "færre", ("particles", "2") => "få",
        ("maxFps", n) if n.parse::<u32>().is_ok_and(|n| n >= 260) => "ingen",
        (_, "true") => "til", (_, "false") => "fra", _ => v,
    }.into()
}

pub fn gb(mb: u64) -> String { let t = (mb as f64 / 102.4).round() / 10.0; format!("{t}").replace('.', ",") + " GB" }

/// Aldrig over halvdelen af maskinens hukommelse; resten skal Windows og grafikdriveren bruge.
pub fn recommend_memory(profile: &str, ram_mb: u64, mods: usize) -> u64 {
    let cap = (ram_mb / 2 / 512 * 512).max(2048);
    cap.min(match profile { "fps" => 4096, "quality" => 6144, _ => if mods > 50 { 6144 } else { 4096 } })
}

/// En fil i instansen, som Modrinth kender. `version` er Modrinths beskrivelse af netop den udgave.
#[derive(Clone, Debug)]
pub struct Have { pub dir: &'static str, pub file: String, pub enabled: bool, pub version: Value }

pub fn installed_projects(game_dir: &Path) -> Res<HashMap<String, Have>> {
    let mut files: Vec<(&'static str, String, bool)> = list_mods(game_dir).into_iter().map(|m| ("mods", m.file, m.enabled)).collect();
    for dir in ["shaderpacks", "resourcepacks"] {
        for e in fs::read_dir(game_dir.join(dir)).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.to_lowercase().ends_with(".zip") && e.path().is_file() { files.push((dir, n, true)); }
        }
    }
    let hashes = files.iter().map(|(d, f, _)| sha1_file(&game_dir.join(d).join(f))).collect::<Res<Vec<_>>>()?;
    let known = modrinth::by_hash(&hashes)?;
    let mut out = HashMap::new();
    for ((dir, file, enabled), h) in files.into_iter().zip(hashes) {
        if let Some(p) = known[&h]["project_id"].as_str() { out.insert(p.to_string(), Have { dir, file, enabled, version: known[&h].clone() }); }
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Loader, Mod, Memory, Java, Options, /** Fjerner det gamle presets mods. */ Tidy }

#[derive(Clone, Debug)]
pub struct Change {
    pub id: String, pub kind: Kind, pub experimental: bool, pub optional: bool, pub title: String, pub excludes: Option<&'static str>,
    pub from: String, pub to: String, pub why: String, pub details: Vec<String>,
    version: Value, memory: u64, options: Vec<(String, String)>, files: Vec<PathBuf>,
    /** Mods, den ikke kan køre uden, og som skal hentes eller slås til. */ helpers: Vec<Helper>,
}

impl Change {
    /// Om modden kan være forbudt på en server.
    pub fn warn(&self) -> bool { self.kind == Kind::Mod && info(&self.id).is_some_and(|m| m.warn) }
    /// Hvor meget den fylder at hente.
    pub fn size(&self) -> Option<u64> { modrinth::size(&self.version) }
    pub fn shader(&self) -> bool { info(&self.id).is_some_and(|m| m.shader) }
    /// Om ændringen er valgt, når presettet åbnes.
    pub fn chosen(&self) -> bool { !self.experimental && !self.optional }
    fn new(id: &str, kind: Kind, title: &str, from: &str, to: &str, why: &str) -> Self {
        Change { id: id.into(), kind, experimental: false, optional: false, title: title.into(), excludes: None, from: from.into(), to: to.into(), why: why.into(), details: vec![], version: Value::Null, memory: 0, options: vec![], files: vec![], helpers: vec![] }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Plan { pub profile: String, pub changes: Vec<Change>, pub in_place: Vec<String>, pub unavailable: Vec<String>, pub note: String }

/// Noget, et preset lægger ind. `size` mangler, når det ikke skal hentes, fordi det ligger der i forvejen.
pub struct Fetch<'a> { pub title: &'a str, pub size: Option<u64>, pub helper: bool, pub shader: bool, pub warn: bool }

impl Plan {
    /// Alt, de valgte ændringer lægger ind, med de hjælpemods, der følger med, til sidst.
    pub fn fetches(&self, picked: impl Fn(&str) -> bool) -> Vec<Fetch<'_>> {
        let on: Vec<&Change> = self.changes.iter().filter(|c| c.kind == Kind::Mod && picked(&c.id)).collect();
        let mut seen: HashSet<&str> = on.iter().filter_map(|c| c.version["project_id"].as_str()).collect();
        let size = |c: &Change| modrinth::size(&c.version).filter(|_| c.from != "Slået fra");
        let mut out: Vec<Fetch> = on.iter().map(|c| Fetch { title: &c.title, size: size(c), helper: false, shader: c.shader(), warn: c.warn() }).collect();
        let mut helpers: Vec<Fetch> = on.iter().flat_map(|c| &c.helpers).filter(|h| seen.insert(&h.project)).map(|h| Fetch { title: &h.title, size: h.size, helper: true, shader: false, warn: false }).collect();
        helpers.sort_by_key(|h| h.title.to_lowercase());
        out.extend(helpers);
        out
    }
}

#[derive(Clone, Debug)]
struct Helper { project: String, title: String, size: Option<u64> }

pub struct Target<'a> { pub mc: &'a str, pub fabric: bool, pub memory_mb: u64, pub java: &'a str, /** Det preset, der er slået til nu. */ pub old: Option<&'a str>, /** SHA-1 på de mods, der var der før det første preset. */ pub before: &'a [String], /** De filer, presettet selv lagde i mods, hvis det vides. */ pub mine: Option<&'a [String]> }

/// Fortæller, hvad en mod trækker med sig, så intet bliver hentet uden varsel.
fn dependency_note(v: &Value) -> Res<String> {
    let mut notes = vec![];
    for d in v["dependencies"].as_array().into_iter().flatten().filter(|d| d["dependency_type"] == "required") {
        let Some(p) = d["project_id"].as_str() else { continue };
        let title = modrinth::title(p)?;
        notes.push(match d["version_id"].as_str() {
            Some(id) => format!("Kræver {title} i version {}, som så bruges i stedet for den nyeste.", modrinth::version(id)?["version_number"].as_str().unwrap_or("?")),
            None => format!("Henter også {title}, hvis den mangler."),
        });
    }
    Ok(notes.join(" "))
}

/// Den udgave, et preset bruger. Shaders virker som regel også i en nyere Minecraft, end skaberen har nået at skrive på,
/// så dem, man selv vælger til, kan hentes alligevel. `true` betyder, at det er sådan en.
fn version_for(m: &ModInfo, mc: &str, optional: bool) -> Res<Option<(Value, bool)>> {
    if let Some(v) = modrinth::best_version(m.slug, mc, if m.shader { "iris" } else { "fabric" })? { return Ok(Some((v, false))); }
    Ok(if m.shader && optional { modrinth::newest(m.slug, "iris")?.map(|v| (v, true)) } else { None })
}

/// De hjælpemods, der følger med, og som ikke allerede er klar i instansen.
fn helpers(v: &Value, name: &str, mc: &str, installed: &HashMap<String, Have>) -> Res<Vec<Helper>> {
    // Kan en af dem ikke findes, siger installationen det. Listen skal stadig kunne vises.
    let all = resolve_mods(vec![Pick { version: v.clone(), by: name.into(), dir: "mods", pinned: false }], mc, "fabric").unwrap_or_default();
    all.iter().skip(1).filter_map(|p| Some((p.version["project_id"].as_str()?, &p.version))).filter(|(p, _)| installed.get(*p).is_none_or(|h| !h.enabled))
        .map(|(p, v)| Ok(Helper { project: p.into(), title: modrinth::title(p)?, size: modrinth::size(v).filter(|_| !installed.contains_key(p)) })).collect()
}

/// Bruges af næsten alle mods, men ikke alle skriver det på Modrinth. Den bliver altid liggende.
const FABRIC_API: &str = "P7dR8mSH";

/// Udvider `gone` med de hjælpemods, som kun de mods brugte. `keep` røres aldrig.
pub fn with_helpers(installed: &HashMap<String, Have>, mut gone: HashSet<String>, keep: &HashSet<String>) -> HashSet<String> {
    let needs = |h: &Have| h.version["dependencies"].as_array().into_iter().flatten().filter(|d| d["dependency_type"] == "required").filter_map(|d| d["project_id"].as_str().map(String::from)).collect::<Vec<_>>();
    loop {
        let used: HashSet<String> = installed.iter().filter(|(p, _)| !gone.contains(*p)).flat_map(|(_, h)| needs(h)).collect();
        let more: Vec<String> = gone.iter().filter_map(|p| installed.get(p)).flat_map(needs).filter(|p| p != FABRIC_API && installed.contains_key(p) && !gone.contains(p) && !keep.contains(p) && !used.contains(p)).collect();
        if more.is_empty() { return gone; }
        gone.extend(more);
    }
}

/// Det, der kun hører til det gamle preset. Mods fra før det første preset og dem, det nye også bruger, bliver.
fn tidy(t: &Target, old: &Profile, new: &Profile, game_dir: &Path, installed: &HashMap<String, Have>, mods: &[crate::content::Mod], wanted: HashSet<String>) -> Res<Option<Change>> {
    let only: Vec<&ModInfo> = old.slugs().filter(|s| !new.slugs().any(|n| n == *s)).filter_map(info).collect();
    let mut keep: HashSet<String> = modrinth::by_hash(t.before)?.as_object().into_iter().flatten().filter_map(|(_, v)| v["project_id"].as_str().map(String::from)).collect();
    keep.extend(wanted);
    if let Some(mine) = t.mine { keep.extend(installed.iter().filter(|(_, h)| h.dir == "mods" && !mine.iter().any(|m| base(m) == base(&h.file))).map(|(p, _)| p.clone())); }
    let projects: Mutex<HashMap<&str, String>> = Mutex::default();
    let online: Vec<_> = only.iter().filter(|m| m.slug != COUNTER).collect();
    pool(&online, 8, &|| {}, |m| {
        if let Some(p) = version_for(m, t.mc, old.optional.contains(&m.slug))?.and_then(|(v, _)| v["project_id"].as_str().map(String::from)) { projects.lock().unwrap().insert(m.slug, p); }
        Ok(())
    })?;
    let projects = projects.into_inner().unwrap();
    let (mut gone, mut names, mut files) = (HashSet::new(), vec![], vec![]);
    for m in only {
        if m.slug == COUNTER {
            let own: Vec<_> = mods.iter().filter(|x| x.id == COUNTER).map(|x| game_dir.join("mods").join(&x.file)).collect();
            if !own.is_empty() { names.push(m.name); files.extend(own); }
        } else if let Some(p) = projects.get(m.slug).filter(|p| installed.contains_key(*p) && !keep.contains(*p)) { names.push(m.name); gone.insert(p.clone()); }
    }
    if names.is_empty() { return Ok(None); }
    // En mod, Modrinth ikke kender, kan bruge hjælpemods, uden at vi ved det. Så bliver de liggende.
    let known: HashSet<&str> = installed.values().map(|h| h.file.as_str()).collect();
    if mods.iter().all(|m| m.id == COUNTER || known.contains(m.file.as_str())) { gone = with_helpers(installed, gone, &keep); }
    files.extend(gone.iter().filter_map(|p| installed.get(p)).map(|h| game_dir.join(h.dir).join(&h.file)));
    let n = files.len();
    let why = format!("Fjerner {}. Mods, du selv har installeret, bliver.", names.join(", "));
    Ok(Some(Change { files, ..Change::new("tidy", Kind::Tidy, &format!("Ryd op efter {}", old.name), "", &if n == 1 { "1 fil".into() } else { format!("{n} filer") }, &why) }))
}

/// Beregner forslag uden at ændre noget.
pub fn plan(t: &Target, game_dir: &Path, profile_id: &str, hw: &Hardware, required_java: u32) -> Res<Plan> {
    let p = profile(profile_id).ok_or("Ukendt preset")?;
    let mut out = Plan { profile: profile_id.into(), ..Default::default() };
    if !t.fabric { out.changes.push(Change::new("loader", Kind::Loader, "Skift til Fabric", "Uden mods", "Fabric", "Kræves for at bruge mods. Dine verdener kan stadig åbnes.")); }

    let wanted: Vec<(&ModInfo, bool)> = CORE.iter().chain(p.extra).chain(p.optional).map(|s| (*s, false)).chain(p.experimental.iter().map(|s| (*s, true))).filter_map(|(s, e)| Some((info(s)?, e))).collect();
    let installed = installed_projects(game_dir)?;
    let found: Mutex<HashMap<&str, (Value, String, Vec<Helper>)>> = Mutex::default();
    let mods = list_mods(game_dir);
    let online: Vec<_> = wanted.iter().filter(|(m, _)| m.slug != COUNTER).collect();
    pool(&online, 8, &|| {}, |(m, _)| {
        if let Some((v, guess)) = version_for(m, t.mc, p.optional.contains(&m.slug))? {
            let mut note = dependency_note(&v)?;
            if guess { note = format!("Skaberen har ikke skrevet Minecraft {} på endnu, så den er ikke sikker. {note}", t.mc).trim().into(); }
            let more = helpers(&v, m.name, t.mc, &installed)?;
            found.lock().unwrap().insert(m.slug, (v, note, more));
        }
        Ok(())
    })?;
    let mut found = found.into_inner().unwrap();
    if let Some(old) = t.old.and_then(profile).filter(|o| o.id != p.id) {
        let wanted = found.values().filter_map(|(v, ..)| v["project_id"].as_str().map(String::from)).collect();
        out.changes.extend(tidy(t, old, p, game_dir, &installed, &mods, wanted)?);
    }
    for (m, experimental) in wanted {
        if m.slug == COUNTER {
            if counter(t.mc).is_none() { out.unavailable.push(m.name.into()); continue; }
            let have = mods.iter().find(|x| x.id == COUNTER);
            if have.is_some_and(|h| h.enabled && h.version == COUNTER_VERSION) { out.in_place.push(m.name.into()); continue; }
            let swaps = if mods.iter().any(|x| x.enabled && x.id == "evergreenhud") { " EvergreenHUD og OneConfig bliver slået fra, så tallene ikke står der to gange." } else { "" };
            let (from, to) = match have { Some(h) if h.version != COUNTER_VERSION => (h.version.as_str(), COUNTER_VERSION), Some(_) => ("Slået fra", "Slået til"), None => ("Ikke installeret", COUNTER_VERSION) };
            out.changes.push(Change::new(COUNTER, Kind::Mod, m.name, from, to, &format!("{}{swaps}", m.why)));
            continue;
        }
        let Some((v, needs, more)) = found.remove(m.slug) else { out.unavailable.push(m.name.into()); continue };
        let have = installed.get(v["project_id"].as_str().unwrap_or(""));
        if have.is_some_and(|h| h.enabled) { out.in_place.push(m.name.into()); continue; }
        let kind = v["version_type"].as_str().unwrap_or("release");
        let unstable = if kind != "release" { format!("Kun udgivet som {kind} til {}.", t.mc) } else { String::new() };
        let why = [m.why, &unstable, &needs].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        let (from, to) = if have.is_some() { ("Slået fra", "Slået til") } else { ("Ikke installeret", v["version_number"].as_str().unwrap_or("?")) };
        out.changes.push(Change { experimental: experimental || kind != "release", optional: p.optional.contains(&m.slug), excludes: m.excludes, ..Change::new(m.slug, Kind::Mod, m.name, from, to, &why) });
        let c = out.changes.last_mut().unwrap();
        (c.version, c.helpers) = (v, more);
    }

    let memory = recommend_memory(profile_id, hw.ram_mb, list_mods(game_dir).len());
    if memory == t.memory_mb { out.in_place.push(format!("{} hukommelse", gb(memory))); } else {
        let why = if t.memory_mb > memory { "Mere end nødvendigt giver ikke flere FPS og kan give længere pauser." } else { "Passer til presettet og efterlader nok til Windows." };
        out.changes.push(Change { memory, ..Change::new("memory", Kind::Memory, "Hukommelse", &gb(t.memory_mb), &gb(memory), why) });
    }
    let chosen = hw.javas.iter().find(|j| j.exe.to_string_lossy() == t.java);
    if t.java != "auto" && chosen.is_none_or(|c| c.major != required_java) {
        out.changes.push(Change::new("java", Kind::Java, "Java", &chosen.map_or("Mangler".into(), |c| format!("Java {}", c.major)), &format!("Java {required_java} (automatisk)"), &format!("Minecraft {} er lavet til Java {required_java}.", t.mc)));
    } else { out.in_place.push(format!("Java {required_java}")); }

    if let Some(current) = read_options(game_dir) {
        let diff: Vec<_> = wanted_options(profile_id, hw).into_iter().filter(|(k, v)| current.get(*k).is_some_and(|c| c != v)).collect();
        if diff.is_empty() { out.in_place.push("Billedindstillinger".into()); } else {
            out.changes.push(Change {
                details: diff.iter().map(|(k, v)| format!("{}: {} → {}", option_name(k), show(k, &current[*k]), show(k, v))).collect(),
                options: diff.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
                ..Change::new("options", Kind::Options, "Billedindstillinger", "", "", "Ændrer kun disse linjer i options.txt.")
            });
        }
    } else { out.note = "Start spillet én gang, så kan launcheren også tilpasse billedindstillinger.".into(); }
    Ok(out)
}

/// En version, der skal ligge i mappen `dir`. `pinned` betyder netop denne udgave, også hvis en anden ligger der.
#[derive(Clone, Debug)]
pub struct Pick { pub version: Value, pub by: String, pub dir: &'static str, pub pinned: bool }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step { Nothing, Enable, Fetch, Replace }

/// Hvad der skal ske med en version, når `have` måske ligger der i forvejen.
pub fn step_for(p: &Pick, have: Option<&Have>) -> Step {
    match have {
        None => Step::Fetch,
        Some(h) if p.pinned && p.version["id"] != h.version["id"] => Step::Replace,
        Some(h) if h.enabled => Step::Nothing,
        Some(_) => Step::Enable,
    }
}

/// Henter alt først og rører kun de gamle filer, når det er lykkedes.
pub fn install_picks(game_dir: &Path, resolved: &[Pick], progress: &(dyn Fn(u64, u64) + Sync)) -> Res<()> {
    let installed = installed_projects(game_dir)?;
    let (mut tasks, mut replace, mut enable) = (vec![], vec![], vec![]);
    for p in resolved {
        let have = installed.get(p.version["project_id"].as_str().unwrap_or(""));
        let step = step_for(p, have);
        if let Some(h) = have { match step { Step::Replace => replace.push(game_dir.join(h.dir).join(&h.file)), Step::Enable => enable.push(h.file.clone()), _ => {} } }
        if matches!(step, Step::Fetch | Step::Replace) { tasks.push(modrinth::task(&p.version, &game_dir.join(p.dir))?); }
    }
    let kept: Vec<_> = tasks.iter().map(|t| t.dest.clone()).collect();
    download_all(tasks, &Cancel::new(), false, progress)?;
    for f in replace.iter().filter(|f| !kept.contains(f)) { fs::remove_file(f).map_err(io)?; }
    for f in enable { set_mod_enabled(game_dir, &f, true)?; }
    Ok(())
}

/// Finder de præcise versioner, også af mods som de valgte kræver.
pub fn resolve_mods(picked: Vec<Pick>, mc: &str, loader: &str) -> Res<Vec<Pick>> {
    let id = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut out: Vec<(String, Pick)> = vec![];
    let mut pins: HashMap<String, (String, String)> = HashMap::new();
    let mut queue: VecDeque<Pick> = picked.into();
    while let Some(item) = queue.pop_front() {
        let project = id(&item.version, "project_id");
        let at = out.iter().position(|o| o.0 == project);
        if !item.pinned && (at.is_some() || pins.contains_key(&project)) { continue; }
        match at { Some(i) => out[i].1 = item.clone(), None => out.push((project, item.clone())) }
        for d in item.version["dependencies"].as_array().into_iter().flatten().filter(|d| d["dependency_type"] == "required") {
            let Some(p) = d["project_id"].as_str() else { continue };
            if let Some(vid) = d["version_id"].as_str() {
                if let Some(old) = pins.get(p) {
                    if old.0 != vid { return Err(format!("{} og {} kræver hver sin version af samme mod. Fravælg en af dem.", old.1, item.by)); }
                    continue;
                }
                pins.insert(p.into(), (vid.into(), item.by.clone()));
                queue.push_back(Pick { version: modrinth::version(vid)?, by: item.by.clone(), dir: "mods", pinned: true });
            } else if !out.iter().any(|o| o.0 == p) {
                let v = modrinth::best_version(p, mc, loader)?.ok_or(format!("{} kræver en mod, der ikke findes til Minecraft {mc}", item.by))?;
                queue.push_back(Pick { version: v, by: item.by.clone(), dir: "mods", pinned: false });
            }
        }
    }
    Ok(out.into_iter().map(|o| o.1).collect())
}

/// Slår FPS, CPS og fullbright til i deres mods, hvis de ikke allerede er sat op.
pub fn first_look(game_dir: &Path, counters: bool, fullbright: bool) -> Res<()> {
    const HUD: &str = "org.polyfrost.evergreenhud.client.hud";
    let config = game_dir.join("config");
    if counters && !config.join("huds").exists() {
        for (n, id, class, y) in [(1000, "fps", "FpsHud", 6), (1001, "cps", "CpsHud", 26)] {
            write_json(&config.join("huds").join(format!("{n}-{id}.json")), &json!({ "hudClass": format!("{HUD}.{class}"), "x": 6, "y": y }))?;
        }
        // Ellers viser EvergreenHUD af sig selv den musik, der spiller på computeren.
        let known = config.join("hud-registry.json");
        if !known.exists() { write_json(&known, &json!({ "knownHuds": [format!("{HUD}.media.MediaHud")] }))?; }
    }
    let gamma = config.join("gammautils.json");
    if fullbright && !gamma.exists() { write_json(&gamma, &json!({ "gamma": { "value": 15 } }))?; }
    Ok(())
}

#[derive(Default, Debug)]
pub struct Applied { pub fabric: bool, pub memory_mb: Option<u64>, pub auto_java: bool }

/// Udfører de valgte ændringer. Kalderen har allerede taget en sikkerhedskopi.
pub fn apply(fabric: bool, mc: &str, game_dir: &Path, plan: &Plan, ids: &[String], progress: &(dyn Fn(u64, u64) + Sync)) -> Res<Applied> {
    let picked: Vec<&Change> = plan.changes.iter().filter(|c| ids.contains(&c.id)).collect();
    for c in &picked { if let Some(x) = c.excludes.filter(|x| ids.iter().any(|i| i == x)) { return Err(format!("Vælg enten {} eller {}, ikke begge", c.title, info(x).map_or(x, |m| m.name))); } }
    let mods: Vec<Pick> = picked.iter().filter(|c| c.kind == Kind::Mod && c.id != COUNTER).map(|c| Pick { version: c.version.clone(), by: c.title.clone(), dir: if info(&c.id).is_some_and(|m| m.shader) { "shaderpacks" } else { "mods" }, pinned: false }).collect();
    if mods.iter().any(|m| m.dir == "mods") && !fabric && !picked.iter().any(|c| c.kind == Kind::Loader) { return Err("Mods kræver, at du også vælger \"Skift til Fabric\"".into()); }

    let mods = resolve_mods(mods, mc, "fabric")?;
    // Før resten hentes, så en hjælpemod, det nye også bruger, kommer med igen.
    for f in picked.iter().flat_map(|c| &c.files).filter(|f| f.exists()) { fs::remove_file(f).map_err(io)?; }
    install_picks(game_dir, &mods, progress)?;
    // Tællerne og fullbright skal kunne ses fra første start. Egne indstillinger bliver ikke overskrevet.
    let has = |id: &str| ids.iter().any(|i| i == id);
    first_look(game_dir, has("evergreenhud"), has("gamma-utils"))?;
    // Kun én af de to tællere ad gangen.
    let off: &[&str] = if has(COUNTER) { &["evergreenhud", "oneconfig", "polycompose"] } else if has("evergreenhud") { &[COUNTER] } else { &[] };
    let now = list_mods(game_dir);
    if !has(COUNTER) || now.iter().any(|m| m.id == "evergreenhud") {
        for m in now.iter().filter(|m| m.enabled && off.contains(&m.id.as_str())) { set_mod_enabled(game_dir, &m.file, false)?; }
    }
    if has(COUNTER) {
        for m in now.iter().filter(|m| m.id == COUNTER) { fs::remove_file(game_dir.join("mods").join(&m.file)).map_err(io)?; }
        write_file(&game_dir.join("mods").join(format!("stenhugger-fps-cps-{COUNTER_VERSION}.jar")), counter(mc).ok_or("Tælleren findes ikke til denne version")?)?;
    }

    let mut done = Applied::default();
    for c in picked {
        match c.kind {
            Kind::Loader => done.fabric = true,
            Kind::Memory => done.memory_mb = Some(c.memory),
            Kind::Java => done.auto_java = true,
            Kind::Options => { let f = game_dir.join("options.txt"); let text = fs::read_to_string(&f).map_err(io)?; write_file(&f, edit_options(&text, &c.options).as_bytes())?; }
            Kind::Mod | Kind::Tidy => {}
        }
    }
    Ok(done)
}
