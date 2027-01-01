//! Find nye mods, shaders og ressourcepakker på Modrinth, og hold dem, der allerede ligger der, ved lige.
//! Intet her ændrer noget, før kalderen har vist planen og fået et ja.
use crate::content::list_mods;
use crate::files::*;
use crate::modrinth;
use crate::optimize::{install_picks, installed_projects, resolve_mods, step_for, Have, Pick, Step};
use crate::version::Loader;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Shelf { #[default] Mods, Shaders, Packs }
pub const SHELVES: [Shelf; 3] = [Shelf::Mods, Shelf::Shaders, Shelf::Packs];

impl Shelf {
    pub fn name(self) -> &'static str { match self { Shelf::Mods => "Mods", Shelf::Shaders => "Shaders", Shelf::Packs => "Ressourcepakker" } }
    pub fn dir(self) -> &'static str { match self { Shelf::Mods => "mods", Shelf::Shaders => "shaderpacks", Shelf::Packs => "resourcepacks" } }
    fn kind(self) -> &'static str { match self { Shelf::Mods => "mod", Shelf::Shaders => "shader", Shelf::Packs => "resourcepack" } }
}
fn loader_of(dir: &str, loader: Loader) -> &'static str { match dir { "shaderpacks" => "iris", "resourcepacks" => "minecraft", _ => loader.for_mods() } }

fn text(v: &Value) -> String { v.as_str().unwrap_or("").replace(|c: char| c.is_control(), " ").trim().to_string() }
fn id(v: &Value) -> &str { v["id"].as_str().unwrap_or("") }
fn number(v: &Value) -> String { v["version_number"].as_str().unwrap_or("?").into() }

#[derive(Clone, Debug, Default)]
pub struct Hit { pub project: String, pub title: String, pub author: String, pub about: String, pub downloads: u64 }

pub const PAGE: usize = 20;

/// Én side søgeresultater, der passer til instansens Minecraft-version, og hvor mange der er i alt.
/// `client` giver kun mods, der udelukkende kører hos spilleren.
pub fn search(query: &str, mc: &str, loader: Loader, shelf: Shelf, client: bool, offset: usize) -> Res<(Vec<Hit>, u64)> {
    let mut facets = vec![json!([format!("project_type:{}", shelf.kind())]), json!([format!("versions:{mc}")])];
    if shelf != Shelf::Packs { facets.push(json!([format!("categories:{}", loader_of(shelf.dir(), loader))])); }
    // Mods, der kun virker på en server, gør intet her.
    if shelf == Shelf::Mods { facets.push(json!(["client_side:required", "client_side:optional"])); }
    if shelf == Shelf::Mods && client { facets.push(json!(["server_side:unsupported"])); }
    let r = modrinth::search(query.trim(), &json!(facets), offset, PAGE)?;
    let hits = r["hits"].as_array().into_iter().flatten().map(|h| Hit {
        project: text(&h["project_id"]), title: text(&h["title"]), author: text(&h["author"]), about: text(&h["description"]), downloads: h["downloads"].as_u64().unwrap_or(0),
    }).filter(|h| !h.project.is_empty()).collect();
    Ok((hits, r["total_hits"].as_u64().unwrap_or(0)))
}

/// De projekter, der ligger i instansen og er slået til.
pub fn installed(game_dir: &Path) -> Res<HashSet<String>> { Ok(installed_projects(game_dir)?.into_iter().filter(|(_, h)| h.enabled).map(|(p, _)| p).collect()) }

/* ---------- Tilføj ---------- */

#[derive(Clone, Debug)]
pub struct Item { pub project: String, pub title: String, pub what: String }

#[derive(Clone, Debug)]
pub struct Adding { pub title: String, pub items: Vec<Item>, pub notes: Vec<String>, pub fabric: bool, picks: Vec<Pick> }

/// Alt, der sker, hvis `hit` bliver tilføjet, også det den trækker med sig.
pub fn prepare(hit: &Hit, shelf: Shelf, mc: &str, loader: Loader, game_dir: &Path) -> Res<Adding> {
    let v = modrinth::best_version(&hit.project, mc, loader_of(shelf.dir(), loader))?.ok_or(format!("{} findes ikke til Minecraft {mc}", hit.title))?;
    let have = installed_projects(game_dir)?;
    let mut notes = vec![];
    match v["version_type"].as_str() { Some(k) if k != "release" => notes.push(format!("Kun udgivet som {k} til {mc}, så den kan have fejl.")), _ => {} }
    if hit.downloads < 1000 { notes.push(format!("Kun hentet {} gange. Installér den kun, hvis du stoler på {}.", hit.downloads, if hit.author.is_empty() { "udgiveren" } else { &hit.author })); }
    let needed = if loader == Loader::Forge { "Oculus" } else { "Iris" };
    if shelf == Shelf::Shaders && !list_mods(game_dir).iter().any(|m| m.enabled && ["iris", "oculus"].contains(&m.id.as_str())) { notes.push(format!("Shaders virker først, når modden {needed} også er installeret.")); }

    let picks = resolve_mods(vec![Pick { version: v, by: hit.title.clone(), dir: shelf.dir(), pinned: false }], mc, loader.for_mods())?;
    let mut items = vec![];
    for p in &picks {
        let project = p.version["project_id"].as_str().unwrap_or("");
        let old = have.get(project);
        let what = match step_for(p, old) {
            Step::Nothing => continue,
            Step::Enable => "slås til igen".into(),
            Step::Fetch => number(&p.version),
            Step::Replace => format!("{} → {}", number(&old.unwrap().version), number(&p.version)),
        };
        items.push(Item { project: project.into(), title: if project == hit.project { hit.title.clone() } else { modrinth::title(project)? }, what });
    }
    if items.is_empty() { return Err(format!("{} er allerede installeret", hit.title)); }
    for (a, b) in clashes(&picks, &have) { notes.push(format!("{} passer ifølge udgiveren ikke sammen med {}.", title_of(&a, hit, game_dir, &have)?, title_of(&b, hit, game_dir, &have)?)); }
    let fabric = loader == Loader::None && picks.iter().any(|p| p.dir == "mods");
    Ok(Adding { title: hit.title.clone(), items, notes, fabric, picks })
}

fn title_of(project: &str, hit: &Hit, game_dir: &Path, have: &HashMap<String, Have>) -> Res<String> {
    if project == hit.project { return Ok(hit.title.clone()); }
    match have.get(project).and_then(|h| list_mods(game_dir).into_iter().find(|m| m.file == h.file)) { Some(m) => Ok(m.name), None => modrinth::title(project) }
}

/// Par, hvor den ene siger, at den ikke kan sammen med den anden.
fn clashes(picks: &[Pick], have: &HashMap<String, Have>) -> Vec<(String, String)> {
    let project = |v: &Value| v["project_id"].as_str().unwrap_or("").to_string();
    let new: HashMap<String, &Value> = picks.iter().map(|p| (project(&p.version), &p.version)).collect();
    let old: HashMap<String, &Value> = have.iter().filter(|(p, h)| h.enabled && !new.contains_key(*p)).map(|(p, h)| (p.clone(), &h.version)).collect();
    let mut out = vec![];
    for (from, to) in [(&new, &old), (&old, &new)] {
        for (p, v) in from {
            for d in v["dependencies"].as_array().into_iter().flatten().filter(|d| d["dependency_type"] == "incompatible") {
                let Some(q) = d["project_id"].as_str() else { continue };
                if to.get(q).is_some_and(|w| d["version_id"].as_str().is_none_or(|x| x == id(w))) { out.push((p.clone(), q.to_string())); }
            }
        }
    }
    out.sort();
    out
}

/// Det første par i en ny samling, hvor den ene siger, at den ikke kan sammen med den anden.
pub fn quarrel(picks: &[Pick]) -> Option<(String, String)> {
    let project = |p: &Pick| p.version["project_id"].as_str().unwrap_or("").to_string();
    picks.iter().find_map(|p| p.version["dependencies"].as_array().into_iter().flatten().filter(|d| d["dependency_type"] == "incompatible").find_map(|d| {
        let q = picks.iter().find(|q| d["project_id"] == q.version["project_id"] && d["version_id"].as_str().is_none_or(|x| x == id(&q.version)))?;
        (project(p) != project(q)).then(|| (project(p), project(q)))
    }))
}

pub fn add(plan: &Adding, game_dir: &Path, progress: &(dyn Fn(u64, u64) + Sync)) -> Res<()> { install_picks(game_dir, &plan.picks, progress) }

/* ---------- Opdatér ---------- */

#[derive(Clone, Debug)]
pub struct Update { pub project: String, pub name: String, pub from: String, pub to: String, pub about: String, pub old: String, pub dir: &'static str, pub version: Value }

/// `missing` findes ikke til instansens Minecraft. `unknown` ligger ikke på Modrinth.
#[derive(Clone, Debug, Default)]
pub struct Check { pub updates: Vec<Update>, pub missing: Vec<String>, pub unknown: Vec<String> }

/// Leder efter nyere udgaver af det, der er slået til. Ændrer ingenting.
pub fn check(mc: &str, loader: Loader, game_dir: &Path) -> Res<Check> {
    let have: Vec<(String, Have)> = installed_projects(game_dir)?.into_iter().filter(|(_, h)| h.enabled).collect();
    let mods = list_mods(game_dir);
    let name = |h: &Have| mods.iter().find(|m| h.dir == "mods" && m.file == h.file).map_or(h.file.clone(), |m| m.name.clone());
    let out: Mutex<Check> = Mutex::default();
    pool(&have, 8, &|| {}, |(project, h)| {
        let fits = h.version["game_versions"].as_array().is_some_and(|l| l.iter().any(|v| v == mc));
        let best = modrinth::best_version(project, mc, loader_of(h.dir, loader))?;
        let mut o = out.lock().unwrap();
        match best {
            None => if !fits { o.missing.push(name(h)); },
            Some(v) if newer(&h.version, &v, fits) => {
                let kind = v["version_type"].as_str().unwrap_or("release");
                let mut about = if fits { String::from("Nyere udgave.") } else { format!("Den nuværende er ikke lavet til {mc}.") };
                if kind != "release" { about += &format!(" Kun udgivet som {kind}."); }
                o.updates.push(Update { project: project.clone(), name: name(h), from: number(&h.version), to: number(&v), about, old: id(&h.version).into(), dir: h.dir, version: v });
            }
            _ => {}
        }
        Ok(())
    })?;
    let mut out = out.into_inner().unwrap();
    out.unknown = mods.iter().filter(|m| m.enabled && !have.iter().any(|(_, h)| h.dir == "mods" && h.file == m.file)).map(|m| m.name.clone()).collect();
    keep_pins(&have.into_iter().map(|(p, h)| (p, h.version)).collect(), &mut out.updates);
    out.updates.sort_by_key(|u| u.name.to_lowercase());
    out.missing.sort();
    Ok(out)
}

/// En ældre udgave tilbydes kun, hvis den nuværende slet ikke er lavet til denne Minecraft.
pub fn newer(old: &Value, new: &Value, fits: bool) -> bool {
    id(old) != id(new) && (!fits || new["date_published"].as_str().unwrap_or("") > old["date_published"].as_str().unwrap_or(""))
}

/// Fjerner opdateringer, som en anden mod ikke kan leve med, fordi den kræver en helt bestemt version.
pub fn keep_pins(have: &HashMap<String, Value>, updates: &mut Vec<Update>) {
    loop {
        let mut after = have.clone();
        for u in updates.iter() { after.insert(u.project.clone(), u.version.clone()); }
        let pins: Vec<(&str, &str)> = after.values().flat_map(|v| v["dependencies"].as_array().into_iter().flatten()).filter(|d| d["dependency_type"] == "required")
            .filter_map(|d| Some((d["project_id"].as_str()?, d["version_id"].as_str()?))).collect();
        let before = updates.len();
        updates.retain(|u| !pins.iter().any(|(p, v)| *p == u.project && *v != id(&u.version)));
        if updates.len() == before { return; }
    }
}

/// Skifter de valgte ud. Kalderen har allerede taget en sikkerhedskopi.
pub fn update(chosen: &[Update], mc: &str, loader: Loader, game_dir: &Path, progress: &(dyn Fn(u64, u64) + Sync)) -> Res<()> {
    let have = installed_projects(game_dir)?;
    if chosen.iter().any(|u| have.get(&u.project).is_none_or(|h| !h.enabled || id(&h.version) != u.old)) { return Err("Dine mods er ændret siden tjekket. Søg efter opdateringer igen.".into()); }
    let mut ok = chosen.to_vec();
    keep_pins(&have.iter().filter(|(_, h)| h.enabled).map(|(p, h)| (p.clone(), h.version.clone())).collect(), &mut ok);
    if let Some(u) = chosen.iter().find(|u| !ok.iter().any(|o| o.project == u.project)) { return Err(format!("{} kan kun opdateres sammen med de mods, der bruger den. Vælg dem alle.", u.name)); }
    let picks = ok.into_iter().map(|u| Pick { version: u.version, by: u.name, dir: u.dir, pinned: true }).collect();
    install_picks(game_dir, &resolve_mods(picks, mc, loader.for_mods())?, progress)
}
