//! Velkomstens afkrydsningsliste: hver funktion er en eller flere mods fra Modrinth plus de indstillinger,
//! der gør den synlig fra første start.
use crate::catalog::{quarrel, Hit};
use crate::files::*;
use crate::modrinth;
use crate::optimize::{resolve_mods, Pick, CORE};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const HUD: &str = "org.polyfrost.evergreenhud.client.hud";
const SERVERS: &str = "Nogle servere forbyder den. Tjek reglerne, før du bruger den online.";
pub const ON_SCREEN: &str = "På skærmen";
const IN_GAME: &str = "I spillet";

pub struct Feature { pub id: &'static str, pub group: &'static str, pub name: &'static str, pub about: &'static str, pub note: &'static str, pub on: bool, mods: &'static [&'static str], hud: Option<(&'static str, i32)>, any: bool }

const fn f(id: &'static str, group: &'static str, name: &'static str, about: &'static str, on: bool, mods: &'static [&'static str]) -> Feature { Feature { id, group, name, about, note: "", on, mods, hud: None, any: false } }
const fn hud(id: &'static str, name: &'static str, about: &'static str, on: bool, class: &'static str, y: i32) -> Feature { Feature { hud: Some((class, y)), ..f(id, ON_SCREEN, name, about, on, &["evergreenhud"]) } }

pub static FEATURES: [Feature; 13] = [
    hud("fps", "FPS", "Billeder i sekundet.", true, "FpsHud", 6),
    hud("cps", "CPS", "Klik i sekundet, venstre og højre.", true, "CpsHud", 26),
    hud("ping", "Ping", "Forsinkelsen til serveren.", false, "PingHud", 46),
    hud("coords", "Koordinater", "Din position i verdenen.", false, "PositionHud", 66),
    hud("keys", "Tastevisning", "Viser WASD og museklik, når du trykker.", false, "keystrokes.KeystrokesHud", 130),
    hud("armor", "Rustning", "Hvor meget din rustning kan holde til endnu.", false, "ArmorHud", 206),
    Feature { note: SERVERS, ..f("fullbright", IN_GAME, "Fullbright", "Lyst overalt, også i huler. G slår den til og fra.", true, &["gamma-utils"]) },
    f("zoom", IN_GAME, "Zoom", "Hold C nede for at zoome.", true, &["ok-zoomer"]),
    f("sprint", IN_GAME, "Hold sprint", "Ét tryk på sprint bliver ved. Indbygget i Minecraft.", false, &[]),
    Feature { note: SERVERS, ..f("freelook", IN_GAME, "Freelook", "Hold venstre Alt for at se dig omkring uden at dreje.", false, &["freelook"]) },
    Feature { note: SERVERS, ..f("minimap", IN_GAME, "Minikort", "Kort i hjørnet med egne mærker.", false, &["xaeros-minimap"]) },
    f("blur", IN_GAME, "Bevægelsessløring", "Blødere bevægelser. Koster lidt FPS.", false, &["polyblur"]),
    Feature { any: true, ..f("boost", "Under motorhjelmen", "Flere FPS", "De samme mods som profilen Balanceret.", true, &CORE) },
];

#[derive(Clone)]
pub struct Offer { pub index: usize, pub ok: bool, pub mods: Vec<String>, found: Vec<(&'static str, Value)> }
impl Offer { pub fn feature(&self) -> &'static Feature { &FEATURES[self.index] } }

/// "Hold sprint" kom i 1.15. Snapshots har ikke et nummer, der kan sammenlignes, og tæller ikke med.
fn has_toggle_sprint(mc: &str) -> bool {
    let mut p = mc.split('.').map(|n| n.parse::<u32>().ok());
    match (p.next().flatten(), p.next().flatten()) { (Some(a), Some(b)) => (a, b) >= (1, 15), _ => false }
}

/// Hvad der findes til versionen. Intet hentes eller ændres.
pub fn offers(mc: &str) -> Res<Vec<Offer>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Vec<Offer>>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    if let Some(o) = known.lock().unwrap().get(mc) { return Ok(o.clone()); }

    let mut slugs: Vec<&'static str> = FEATURES.iter().flat_map(|f| f.mods.iter().copied()).collect();
    slugs.sort();
    slugs.dedup();
    let versions: Mutex<HashMap<&str, Value>> = Mutex::default();
    pool(&slugs, 8, &|| {}, |s| { if let Some(v) = modrinth::best_version(s, mc, "fabric")? { versions.lock().unwrap().insert(s, v); } Ok(()) })?;
    let versions = versions.into_inner().unwrap();
    let titles: Mutex<HashMap<String, String>> = Mutex::default();
    let list: Mutex<Vec<Offer>> = Mutex::default();
    pool(&(0..FEATURES.len()).collect::<Vec<_>>(), 6, &|| {}, |&index| {
        let f = &FEATURES[index];
        let found: Vec<_> = f.mods.iter().filter_map(|s| Some((*s, versions.get(s)?.clone()))).collect();
        let mut ok = if f.any { !found.is_empty() } else { found.len() == f.mods.len() };
        if f.id == "sprint" { ok = has_toggle_sprint(mc); }
        let mut mods = vec![];
        if ok {
            // En påkrævet mod kan mangle til versionen.
            match resolve_mods(picks(&found), mc) {
                Err(e) if e == OFFLINE => return Err(e),
                Err(_) => ok = false,
                Ok(all) => for p in all {
                    let id = p.version["project_id"].as_str().unwrap_or("").to_string();
                    let known = titles.lock().unwrap().get(&id).cloned();
                    let title = match known { Some(t) => t, None => modrinth::title(&id)? };
                    titles.lock().unwrap().insert(id, title.clone());
                    mods.push(title);
                },
            }
        }
        list.lock().unwrap().push(Offer { index, ok, mods, found });
        Ok(())
    })?;
    let mut list = list.into_inner().unwrap();
    list.sort_by_key(|o| o.index);
    known.lock().unwrap().insert(mc.into(), list.clone());
    Ok(list)
}

fn picks(found: &[(&'static str, Value)]) -> Vec<Pick> { found.iter().map(|(s, v)| Pick { version: v.clone(), by: s.to_string(), dir: "mods", pinned: false }).collect() }

/// Skriver de indstillinger, der gør de valgte funktioner synlige fra første start.
pub fn write_settings(game_dir: &Path, ids: &[String]) -> Res<()> {
    let has = |id: &str| ids.iter().any(|i| i == id);
    let huds: Vec<_> = FEATURES.iter().filter(|f| has(f.id)).filter_map(|f| Some((f.id, f.hud?))).collect();
    for (i, (id, (class, y))) in huds.iter().enumerate() {
        write_json(&game_dir.join("config").join("huds").join(format!("{}-{id}.json", 1000 + i)), &json!({ "hudClass": format!("{HUD}.{class}"), "x": 6, "y": y }))?;
    }
    // Ellers viser EvergreenHUD af sig selv den musik, der spiller på computeren.
    if !huds.is_empty() { write_json(&game_dir.join("config").join("hud-registry.json"), &json!({ "knownHuds": [format!("{HUD}.media.MediaHud")] }))?; }
    if has("fullbright") { write_json(&game_dir.join("config").join("gammautils.json"), &json!({ "gamma": { "value": 15 } }))?; }
    if has("sprint") { write_file(&game_dir.join("options.txt"), b"toggleSprint:true\n")?; }
    Ok(())
}

/// Sætter en ny, tom instans op med de valgte funktioner og andre mods fra Modrinth.
/// Sand, hvis den fik mods og derfor skal bruge Fabric.
pub fn install(game_dir: &Path, mc: &str, ids: &[String], extras: &[Hit], cancel: &Cancel, progress: &(dyn Fn(u64, u64) + Sync)) -> Res<bool> {
    let available = if ids.is_empty() { vec![] } else { offers(mc)? };
    cancel.check()?;
    let mut found: Vec<(&'static str, Value)> = vec![];
    for id in ids {
        let o = available.iter().find(|o| o.feature().id == id).ok_or("Ukendt funktion")?;
        if !o.ok { return Err(format!("{} findes ikke til Minecraft {mc}", o.feature().name)); }
        for x in &o.found { if !found.iter().any(|y| y.0 == x.0) { found.push(x.clone()); } }
    }
    let others: Mutex<Vec<(usize, Pick)>> = Mutex::default();
    pool(&extras.iter().enumerate().collect::<Vec<_>>(), 8, &|| {}, |(n, h)| {
        cancel.check()?;
        let version = modrinth::best_version(&h.project, mc, "fabric")?.ok_or(format!("{} findes ikke til Minecraft {mc}. Fravælg den for at fortsætte.", h.title))?;
        others.lock().unwrap().push((*n, Pick { version, by: h.title.clone(), dir: "mods", pinned: false }));
        Ok(())
    })?;
    let mut others = others.into_inner().unwrap();
    others.sort_by_key(|o| o.0);
    let resolved = resolve_mods(picks(&found).into_iter().chain(others.into_iter().map(|o| o.1)).collect(), mc)?;
    cancel.check()?;
    if let Some((a, b)) = quarrel(&resolved) { return Err(format!("{} og {} passer ifølge udgiveren ikke sammen. Fravælg en af dem.", modrinth::title(&a)?, modrinth::title(&b)?)); }
    let tasks = resolved.iter().map(|p| modrinth::task(&p.version, &game_dir.join("mods"))).collect::<Res<Vec<_>>>()?;
    download_all(tasks, cancel, false, progress)?;
    write_settings(game_dir, ids)?;
    Ok(!resolved.is_empty())
}
