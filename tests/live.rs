//! Prøver mod de rigtige servere. Køres på GitHub med `cargo test --test live -- --ignored`.
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stenhugger::engine::{Engine, Input};
use stenhugger::files::*;
use stenhugger::install::{Installer, PrepOptions};
use stenhugger::version::*;
use stenhugger::catalog::{Shelf, SHELVES};
use stenhugger::{auth, launch, modrinth};

fn dir(name: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("sh-{name}-{}", new_id())); std::fs::create_dir_all(&d).unwrap(); d }

/// Kommandolinjen skal være den samme som i Electron-udgaven, tegn for tegn.
#[test]
#[ignore]
fn kommandolinjen_er_den_rigtige() {
    let golden: Value = serde_json::from_str(include_str!("golden/launch.json")).unwrap();
    let inst = Installer::new(dir("golden"), None);
    let names = ["auth_player_name", "auth_uuid", "auth_access_token", "auth_session", "auth_xuid", "clientid", "user_type", "user_properties", "version_name", "version_type", "game_directory", "assets_root", "game_assets", "assets_index_name", "natives_directory", "launcher_name", "launcher_version", "classpath", "classpath_separator", "library_directory"];
    let vars: Vec<(&str, String)> = names.iter().map(|n| (*n, format!("<{n}>"))).collect();
    for g in golden.as_array().unwrap() {
        let mc = g["mc"].as_str().unwrap();
        let mut v = inst.vanilla(mc, &Cancel::new()).unwrap();
        if let Some(l) = g["loader"].as_str() { v = merge_versions(&v, &get_json(&format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{l}/profile/json")).map_err(String::from).unwrap()); }
        let (cp, natives) = resolve_libraries(&v, &this_host()).unwrap();
        assert_eq!(json!(cp.iter().map(|l| json!([l.path, l.url, l.sha1])).collect::<Vec<_>>()), g["classpath"], "{mc}");
        assert_eq!(json!(natives.iter().map(|l| json!([l.path, l.exclude])).collect::<Vec<_>>()), g["natives"], "{mc}");
        let args = build_args(&v, &ArgOptions { vars: &vars, memory_mb: 4096, extra_jvm: "", log_arg: Some("LOG") }, &this_host());
        assert_eq!(json!(args), g["args"], "{mc}");
    }
}

/// Henter en hel version med Fabric og Java og ser spillet begynde at starte. Maskinen har intet grafikkort,
/// så det kan ikke nå hovedmenuen. Bruger Minecrafts egen demo; launcheren selv kan ikke starte den.
#[test]
#[ignore]
fn henter_og_starter_spillet() {
    let root = dir("spil");
    let inst = Installer::new(root.clone(), None);
    let game = root.join("instances").join(stenhugger::folders::name_for("Ærø & co, #1 (2)!")); // den slags navne skal Java kunne finde
    let loader = inst.fabric_loader("1.21.11").unwrap();
    let t = Instant::now();
    let prep = inst.prepare(PrepOptions { mc: "1.21.11", loader: Some((Loader::Fabric, &loader)), own_java: None, game_dir: &game, cancel: &Cancel::new(), full: false, status: &|_, _, _| {} }).unwrap();
    println!("hentet på {:?}", t.elapsed());
    let t = Instant::now();
    inst.prepare(PrepOptions { mc: "1.21.11", loader: Some((Loader::Fabric, &loader)), own_java: None, game_dir: &game, cancel: &Cancel::new(), full: true, status: &|_, _, _| {} }).unwrap();
    println!("fuldt tjek på {:?}", t.elapsed());
    let tester = auth::Account { name: "Demo".into(), uuid: "0".repeat(32), access_token: "ingen-konto".into(), ..Default::default() };
    let mut args = launch::arguments(&prep, &launch::LaunchOptions { game_dir: &game, account: Some(&tester), memory_mb: 2048, extra_jvm: "" }).unwrap();
    args.push("--demo".into());
    let lines = Arc::new(Mutex::new(vec![]));
    let to = lines.clone();
    let mut child = launch::spawn(&prep.java, &args, &game, "ingen-konto".into(), Arc::new(move |l| to.lock().unwrap().push(l.text))).unwrap();
    let end = Instant::now() + Duration::from_secs(90);
    while Instant::now() < end && child.try_wait().unwrap().is_none() && !lines.lock().unwrap().iter().any(|l| l.contains("Backend library")) { std::thread::sleep(Duration::from_millis(200)); }
    let _ = child.kill();
    let log = lines.lock().unwrap().join("\n");
    println!("{}", log.chars().take(3000).collect::<String>());
    assert!(log.contains("Loading Minecraft 1.21.11 with Fabric Loader"), "spillet kom ikke i gang");
}

/// Forge fra hver af de tre tidsaldre: det gamle format, modulerne og den nyeste opbygning. Så langt ind i starten, som en maskine uden grafikkort kan nå.
#[test]
#[ignore]
fn forge_installerer_og_starter() {
    let root = dir("forge Ærø");
    let inst = Installer::new(root.clone(), None);
    std::thread::scope(|s| for mc in ["1.8.9", "1.20.1", "1.21.11"] {
        let (inst, root) = (&inst, &root);
        s.spawn(move || {
            let v = inst.forge_loader(mc).unwrap();
            let game = root.join("instances").join(mc);
            let go_on = Cancel::new();
            let o = || PrepOptions { mc, loader: Some((Loader::Forge, &v)), own_java: None, game_dir: &game, cancel: &go_on, full: false, status: &|_, _, _| {} };
            let t = Instant::now();
            inst.prepare(o()).unwrap();
            let first = t.elapsed();
            let prep = inst.prepare(o()).unwrap(); // anden gang er alt på plads
            println!("{mc} med Forge {v}: {first:?}, så {:?}", t.elapsed() - first);
            // Forges eget indlæsningsvindue kræver et grafikkort, så det springes over her.
            write_file(&game.join("config").join("fml.toml"), b"earlyWindowControl = false\n").unwrap();
            let tester = auth::Account { name: "Demo".into(), uuid: "0".repeat(32), access_token: "ingen-konto".into(), ..Default::default() };
            let mut args = launch::arguments(&prep, &launch::LaunchOptions { game_dir: &game, account: Some(&tester), memory_mb: 2048, extra_jvm: "" }).unwrap();
            args.push("--demo".into());
            let lines = Arc::new(Mutex::new(vec![]));
            let to = lines.clone();
            let mut child = launch::spawn(&prep.java, &args, &game, "ingen-konto".into(), Arc::new(move |l| to.lock().unwrap().push(l.text))).unwrap();
            let end = Instant::now() + Duration::from_secs(150);
            let there = |l: &String| l.contains("Backend library") || l.contains("LWJGL Version");
            while Instant::now() < end && child.try_wait().unwrap().is_none() && !lines.lock().unwrap().iter().any(there) { std::thread::sleep(Duration::from_millis(200)); }
            std::thread::sleep(Duration::from_millis(500));
            let _ = child.kill();
            let log = lines.lock().unwrap().clone();
            println!("--- {mc}\n{}", log.iter().rev().take(25).rev().map(|l| l.chars().take(220).collect::<String>()).collect::<Vec<_>>().join("\n"));
            assert!(log.iter().any(there) && log.iter().any(|l| l.to_lowercase().contains("forge")), "{mc} kom ikke i gang");
        });
    });
    assert!(!root.join("launcher_profiles.json").exists());
}

/// Mods til Forge findes, hentes og genkendes, og Fabric bliver ikke blandet ind i det.
#[test]
#[ignore]
fn forge_mods_og_klientfilter() {
    let e = Engine::new(dir("forgemods"), Box::new(|| {})).unwrap();
    let i = e.create_instance(&Input { name: "F".into(), mc: "1.20.1".into(), loader: Loader::Forge, ..Default::default() }).unwrap();
    let (all, total) = e.find(&i.id, "", Shelf::Mods, false, 0).unwrap();
    let (client, some) = e.find(&i.id, "", Shelf::Mods, true, 0).unwrap();
    println!("{total} mods, {some} kun klient; først {} og {}", all[0].title, client[0].title);
    assert!(some > 20 && some < total);
    let hit = e.find(&i.id, "jei", Shelf::Mods, false, 0).unwrap().0.into_iter().find(|h| h.title.contains("Just Enough Items")).unwrap();
    let (plan, basis) = e.prepare_add(&i.id, &hit, Shelf::Mods).unwrap();
    assert!(!plan.fabric);
    e.add_found(&i.id, &plan, &basis).unwrap();
    let mods = e.mods(&i.id);
    println!("{mods:?}");
    assert!(mods.iter().any(|m| m.id == "jei" && !m.version.is_empty()) && e.instance(&i.id).unwrap().kind() == Loader::Forge);
    assert!(e.check_updates(&i.id).unwrap().0.updates.is_empty());
    assert!(e.plan(&i.id, "fps").unwrap_err().contains("Fabric"));
    let known = e.forge_versions().unwrap();
    assert!(known.contains("1.8.9") && known.contains("1.20.1") && !known.contains("1.6.4"));
}

/// Presets til og fra og eksport mod Modrinth.
#[test]
#[ignore]
fn presets_til_og_fra() {
    let root = dir("ydelse");
    let e = Engine::new(root.clone(), Box::new(|| {})).unwrap();
    let mc = "1.21.11";
    let i = e.create_instance(&Input { name: "Tom".into(), mc: mc.into(), memory_mb: 2048, ..Default::default() }).unwrap();
    let (plan, basis) = e.plan(&i.id, "quality").unwrap();
    for c in &plan.changes { println!("{:?} {} {} -> {} {}", c.kind, c.title, c.from, c.to, c.experimental); }
    let ids: Vec<String> = plan.changes.iter().filter(|c| c.chosen()).map(|c| c.id.clone()).collect();
    e.apply_plan(&i.id, &plan, &basis, &ids).unwrap();
    let after = e.instance(&i.id).unwrap();
    assert!(after.fabric() && after.undo.is_some());
    assert!(e.mods(&i.id).iter().any(|m| m.id == "iris"));
    let iris = e.mods(&i.id).into_iter().find(|m| m.id == "iris").unwrap();
    assert_eq!(e.mod_page(&i.id, &iris.file).unwrap().as_deref(), Some("https://modrinth.com/project/YL57xq9U"));
    let own = e.game_dir(&i.id).join("mods").join("min-egen.jar");
    std::fs::write(&own, b"ikke paa Modrinth").unwrap();
    assert_eq!(e.mod_page(&i.id, "min-egen.jar").unwrap(), None);
    std::fs::remove_file(own).unwrap();
    assert!(e.plan(&i.id, "quality").unwrap().0.in_place.iter().any(|n| n == "Sodium"));
    let pack = root.join("ud.mrpack");
    println!("{}", e.export_instance(&i.id, &pack, false).unwrap());
    let mut z = zip::ZipArchive::new(std::fs::File::open(&pack).unwrap()).unwrap();
    let index: Value = serde_json::from_reader(z.by_name("modrinth.index.json").unwrap()).unwrap();
    assert!(index["files"].as_array().unwrap().len() >= 6 && index["dependencies"]["fabric-loader"].is_string());
    e.undo_plan(&i.id).unwrap();
    let back = e.instance(&i.id).unwrap();
    assert_eq!((back.fabric(), back.memory_mb, e.mods(&i.id).len()), (false, 2048, 0));

    // Ens egen mod fra før presettet skal blive, selvom Founder's choice også bruger den.
    let (hits, _) = e.find(&i.id, "modmenu", stenhugger::catalog::Shelf::Mods, false, 0).unwrap();
    let menu = hits.iter().find(|h| h.title == "Mod Menu").unwrap();
    let (add, basis) = e.prepare_add(&i.id, menu, stenhugger::catalog::Shelf::Mods).unwrap();
    e.add_found(&i.id, &add, &basis).unwrap();
    let start = e.mods(&i.id).len();

    // Et skift rydder op efter det gamle. Slås det sidste fra, er alt som før det første.
    for p in ["founder", "lunar", "fps"] {
        let (plan, basis) = e.plan(&i.id, p).unwrap();
        assert!(plan.unavailable.is_empty(), "{:?}", plan.unavailable);
        let mut ids: Vec<String> = plan.changes.iter().filter(|c| c.chosen()).map(|c| c.id.clone()).collect();
        // Photon er kun med, hvis man selv vælger den til.
        assert!(!ids.iter().any(|i| i == "photon-shader"));
        if p == "founder" { ids.push("photon-shader".into()); }
        let picks = plan.changes.iter().map(|c| c.title.clone()).collect::<Vec<_>>();
        println!("{p}: {picks:?}");
        // Knappen skal love præcis det, der kommer ned.
        let all = plan.fetches(|id| ids.iter().any(|i| i == id));
        let shaders = all.iter().filter(|f| f.shader).count();
        let mods = all.len() - shaders;
        println!("   {mods} mods, {shaders} shaders, hjælpemods: {:?}", all.iter().filter(|f| f.helper).map(|f| f.title).collect::<Vec<_>>());
        let had: Vec<String> = e.mods(&i.id).into_iter().filter(|m| m.enabled).map(|m| m.file).collect();
        let packs = || e.packs(&i.id, stenhugger::catalog::Shelf::Shaders).into_iter().map(|x| x.file).collect::<Vec<_>>();
        let had_shaders = packs();
        e.apply_plan(&i.id, &plan, &basis, &ids).unwrap();
        assert_eq!(e.mods(&i.id).iter().filter(|m| m.enabled && !had.contains(&m.file)).count(), mods, "{p}");
        assert_eq!(packs().iter().filter(|f| !had_shaders.contains(f)).count(), shaders, "{p}");
        assert_eq!(packs().iter().any(|f| f.starts_with("photon")), p == "founder", "{p}: {:?}", packs());
        assert_eq!(e.instance(&i.id).unwrap().profile.as_deref(), Some(p));
        let ids: Vec<String> = e.mods(&i.id).into_iter().map(|m| m.id).collect();
        println!("   {ids:?}");
        let has = |id: &str| ids.iter().any(|x| x == id);
        assert_eq!(plan.changes.iter().any(|c| c.id == "tidy"), p != "founder");
        assert!(has("modmenu") && has("sodium") && has("fabric-api"));
        // malilib er kun en hjælper for Litematica og skal med ud.
        for id in ["freecam", "litematica", "malilib", "stenhugger-counter"] { assert_eq!(has(id), p == "founder", "{p}: {id}"); }
        for id in ["evergreenhud", "oneconfig"] { assert_eq!(has(id), p == "lunar", "{p}: {id}"); }
        assert_eq!(has("iris"), p != "fps");
        assert_eq!(has("betterblockentities"), p == "fps");
    }
    let game = e.game_dir(&i.id);
    assert_eq!(std::fs::read_dir(game.join("config").join("huds")).unwrap().count(), 2);
    assert!(game.join("config").join("gammautils.json").exists());
    e.undo_plan(&i.id).unwrap();
    let back = e.instance(&i.id).unwrap();
    assert_eq!((back.fabric(), back.memory_mb, back.profile, back.undo.is_none(), e.mods(&i.id).len()), (true, 2048, None, true, start));
    let known = e.fabric_versions().unwrap();
    assert!(known.contains("1.21.11") && !known.contains("1.8.9"));
}

/// Founder's choice har vores egen tæller, Lunar-stil har EvergreenHUD. Man får aldrig begge på én gang.
#[test]
#[ignore]
fn kun_en_taeller_ad_gangen() {
    let e = Engine::new(dir("taeller"), Box::new(|| {})).unwrap();
    let i = e.create_instance(&Input { name: "Ny".into(), mc: "26.4.1".into(), loader: Loader::Fabric, memory_mb: 2048, ..Default::default() }).unwrap();
    for (p, on, off) in [("founder", "stenhugger-counter", "evergreenhud"), ("lunar", "evergreenhud", "stenhugger-counter"), ("founder", "stenhugger-counter", "oneconfig")] {
        let (plan, basis) = e.plan(&i.id, p).unwrap();
        assert!(plan.unavailable.is_empty(), "{:?}", plan.unavailable);
        let ids: Vec<String> = plan.changes.iter().filter(|c| c.chosen()).map(|c| c.id.clone()).collect();
        e.apply_plan(&i.id, &plan, &basis, &ids).unwrap();
        let mods = e.mods(&i.id);
        let has = |id: &str| mods.iter().any(|m| m.enabled && m.id == id);
        if p == "founder" { assert!(has("freecam") && has("litematica") && !has("wwaypoints") && plan.changes.iter().all(|c| c.id != "wwaypoints" || !c.chosen())); }
        assert!(has(on) && !has(off), "{p}: {:?}", mods.iter().map(|m| (&m.id, m.enabled)).collect::<Vec<_>>());
    }
    assert!(e.plan(&i.id, "founder").unwrap().0.in_place.iter().any(|n| n == "FPS og CPS på skærmen"));
    // En ældre tæller bliver tilbudt som opdatering og erstattet, så der aldrig ligger to.
    let mods = e.game_dir(&i.id).join("mods");
    let old = e.mods(&i.id).into_iter().find(|m| m.id == "stenhugger-counter").unwrap();
    std::fs::remove_file(mods.join(&old.file)).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(mods.join("stenhugger-fps-cps-1.0.0.jar")).unwrap());
    z.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut z, br#"{"schemaVersion":1,"id":"stenhugger-counter","version":"1.0.0","name":"Stenhugger FPS & CPS"}"#).unwrap();
    z.finish().unwrap();
    let (plan, basis) = e.plan(&i.id, "founder").unwrap();
    assert!(plan.changes.iter().any(|c| c.id == "stenhugger-counter"));
    e.apply_plan(&i.id, &plan, &basis, &["stenhugger-counter".into()]).unwrap();
    let now: Vec<_> = e.mods(&i.id).into_iter().filter(|m| m.id == "stenhugger-counter").collect();
    assert!(now.len() == 1 && now[0].version != "1.0.0" && now[0].enabled);
}

/// Microsoft skal give en kode til vores app. Selve login kræver et menneske.
#[test]
#[ignore]
fn microsoft_giver_en_kode() {
    let c = auth::start_login(stenhugger::engine::CLIENT_ID).unwrap();
    assert!(c.user.len() >= 6);
}

/// Søg, tilføj, fortryd og opdatér på en rigtig instans.
#[test]
#[ignore]
fn find_og_opdater() {
    let root = dir("find");
    let e = Engine::new(root.clone(), Box::new(|| {})).unwrap();
    let mc = "1.21.11";
    let i = e.create_instance(&Input { name: "Find".into(), mc: mc.into(), ..Default::default() }).unwrap();
    for s in SHELVES {
        let (hits, total) = e.find(&i.id, "", s, false, 0).unwrap();
        println!("{s:?}: {total}, først {} ({} hentet)", hits[0].title, hits[0].downloads);
        assert!(hits.len() == 20 && total > 20);
    }
    let (next, _) = e.find(&i.id, "", Shelf::Mods, false, 20).unwrap();
    assert!(!e.find(&i.id, "", Shelf::Mods, false, 0).unwrap().0.iter().any(|h| h.project == next[0].project));
    assert_eq!(e.find(&i.id, "qqzzxxyyqq", Shelf::Mods, false, 0).unwrap().1, 0);

    // En mod trækker sine krav med sig og skifter instansen til Fabric.
    let hit = |q: &str, title: &str, s| e.find(&i.id, q, s, false, 0).unwrap().0.into_iter().find(|h| h.title.contains(title)).unwrap();
    let zoom = hit("zoomify", "Zoomify", Shelf::Mods);
    let (plan, basis) = e.prepare_add(&i.id, &zoom, Shelf::Mods).unwrap();
    println!("{:?} {:?}", plan.items, plan.notes);
    assert!(plan.fabric && plan.items.len() > 1 && e.mods(&i.id).is_empty());
    let snap = e.add_found(&i.id, &plan, &basis).unwrap();
    assert_eq!(e.mods(&i.id).len(), plan.items.len());
    assert!(e.instance(&i.id).unwrap().fabric() && e.installed(&i.id).unwrap().contains(&zoom.project));
    assert!(e.prepare_add(&i.id, &zoom, Shelf::Mods).unwrap_err().contains("allerede"));
    assert!(e.add_found(&i.id, &plan, &basis).unwrap_err().contains("ændret")); // planen er forældet
    e.restore_backup(&i.id, &snap, false).unwrap();
    assert!(e.mods(&i.id).is_empty() && !e.instance(&i.id).unwrap().fabric());

    // Shader og ressourcepakke lander i hver sin mappe.
    for (s, folder) in [(Shelf::Shaders, "shaderpacks"), (Shelf::Packs, "resourcepacks")] {
        let h = e.find(&i.id, "", s, false, 0).unwrap().0.remove(0);
        let (plan, basis) = e.prepare_add(&i.id, &h, s).unwrap();
        println!("{} {:?}", h.title, plan.notes);
        e.add_found(&i.id, &plan, &basis).unwrap();
        assert!(std::fs::read_dir(e.game_dir(&i.id).join(folder)).unwrap().count() >= 1);
        assert!(e.installed(&i.id).unwrap().contains(&h.project));
    }

    // Læg den ældste Lithium til denne version ind, og lad launcheren opdatere den.
    let list = get_json(&format!("https://api.modrinth.com/v2/project/lithium/version?loaders={}&game_versions={}", enc("[\"fabric\"]"), enc(&format!("[\"{mc}\"]")))).map_err(String::from).unwrap();
    let old = list.as_array().unwrap().last().unwrap().clone();
    let mods = e.game_dir(&i.id).join("mods");
    download_all(vec![modrinth::task(&old, &mods).unwrap()], &Cancel::new(), false, &|_, _| {}).unwrap();
    std::fs::write(mods.join("egen.jar"), b"ikke fra modrinth").unwrap();
    let (c, basis) = e.check_updates(&i.id).unwrap();
    println!("{:?}", c.updates.iter().map(|u| format!("{} {} -> {}", u.name, u.from, u.to)).collect::<Vec<_>>());
    assert!(c.updates.len() == 1 && c.unknown == ["egen"]);
    let snap = e.apply_updates(&i.id, &c.updates, &basis).unwrap();
    assert_eq!(e.mods(&i.id).iter().filter(|m| m.id == "lithium").count(), 1); // den gamle er væk
    assert!(e.check_updates(&i.id).unwrap().0.updates.is_empty());
    assert!(e.apply_updates(&i.id, &c.updates, &basis).unwrap_err().contains("ændret"));
    e.restore_backup(&i.id, &snap, false).unwrap();
    assert_eq!(e.check_updates(&i.id).unwrap().0.updates.len(), 1);
}
