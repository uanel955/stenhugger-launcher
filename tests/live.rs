//! Prøver mod de rigtige servere. Køres på GitHub med `cargo test --test live -- --ignored`.
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stenhugger::engine::{Engine, Input};
use stenhugger::files::*;
use stenhugger::install::{Installer, PrepOptions};
use stenhugger::version::*;
use stenhugger::{auth, features, launch};

fn dir(name: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("sh-{name}-{}", new_id())); std::fs::create_dir_all(&d).unwrap(); d }

/// Kommandolinjen skal være den samme som i Electron-udgaven, tegn for tegn.
#[test]
#[ignore]
fn samme_kommandolinje_som_electron() {
    let golden: Value = serde_json::from_str(include_str!("golden/launch.json")).unwrap();
    let inst = Installer::new(dir("golden"), None);
    let names = ["quickPlaySingleplayer", "auth_player_name", "auth_uuid", "auth_access_token", "auth_session", "auth_xuid", "clientid", "user_type", "user_properties", "version_name", "version_type", "game_directory", "assets_root", "game_assets", "assets_index_name", "natives_directory", "launcher_name", "launcher_version", "classpath", "classpath_separator", "library_directory"];
    let vars: Vec<(&str, String)> = names.iter().map(|n| (*n, format!("<{n}>"))).collect();
    for g in golden.as_array().unwrap() {
        let mc = g["mc"].as_str().unwrap();
        let mut v = inst.vanilla(mc, &Cancel::new()).unwrap();
        if let Some(l) = g["loader"].as_str() { v = merge_versions(&v, &get_json(&format!("https://meta.fabricmc.net/v2/versions/loader/{mc}/{l}/profile/json")).map_err(String::from).unwrap()); }
        let (cp, natives) = resolve_libraries(&v, &this_host()).unwrap();
        assert_eq!(json!(cp.iter().map(|l| json!([l.path, l.url, l.sha1])).collect::<Vec<_>>()), g["classpath"], "{mc}");
        assert_eq!(json!(natives.iter().map(|l| json!([l.path, l.exclude])).collect::<Vec<_>>()), g["natives"], "{mc}");
        let args = build_args(&v, &ArgOptions { vars: &vars, memory_mb: 4096, extra_jvm: "", log_arg: Some("LOG"), quick_play: g["quickPlay"] == true }, &this_host());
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
    let game = root.join("instances").join("x");
    let loader = inst.fabric_loader("1.21.11").unwrap();
    let t = Instant::now();
    let prep = inst.prepare(PrepOptions { mc: "1.21.11", loader: Some(&loader), own_java: None, game_dir: &game, cancel: &Cancel::new(), full: false, status: &|_, _, _| {} }).unwrap();
    println!("hentet på {:?}", t.elapsed());
    let t = Instant::now();
    inst.prepare(PrepOptions { mc: "1.21.11", loader: Some(&loader), own_java: None, game_dir: &game, cancel: &Cancel::new(), full: true, status: &|_, _, _| {} }).unwrap();
    println!("fuldt tjek på {:?}", t.elapsed());
    let tester = auth::Account { name: "Demo".into(), uuid: "0".repeat(32), access_token: "ingen-konto".into(), ..Default::default() };
    let mut args = launch::arguments(&prep, &launch::LaunchOptions { game_dir: &game, account: Some(&tester), memory_mb: 2048, extra_jvm: "", world: None }).unwrap();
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

/// Velkomst, ydelsesprofil, fortryd og eksport mod Modrinth.
#[test]
#[ignore]
fn velkomst_og_ydelse() {
    let root = dir("ydelse");
    let e = Engine::new(root.clone(), Box::new(|| {})).unwrap();
    let mc = "1.21.11";
    let offers = features::offers(mc).unwrap();
    for o in &offers { println!("{} {} {:?}", o.feature().id, o.ok, o.mods); }
    assert!(offers.iter().all(|o| o.ok));
    let ids: Vec<String> = offers.iter().map(|o| o.feature().id.to_string()).collect();
    let i = e.create_starter("Alt", mc, &ids, &|_, _| {}).unwrap();
    assert!(i.fabric() && i.profile.as_deref() == Some("balanced"));
    println!("{} mods", e.mods(&i.id).len());
    assert!(e.mods(&i.id).iter().any(|m| m.id == "sodium"));
    assert!(e.create_starter("Fejl", mc, &["findes-ikke".into()], &|_, _| {}).is_err());
    assert_eq!(std::fs::read_dir(root.join("instances")).unwrap().count(), 1); // intet efterladt

    let i = e.create_instance(&Input { name: "Tom".into(), mc: mc.into(), memory_mb: 2048, ..Default::default() }).unwrap();
    let (plan, basis) = e.plan(&i.id, "quality").unwrap();
    for c in &plan.changes { println!("{:?} {} {} -> {} {}", c.kind, c.title, c.from, c.to, c.experimental); }
    let ids: Vec<String> = plan.changes.iter().filter(|c| !c.experimental).map(|c| c.id.clone()).collect();
    e.apply_plan(&i.id, &plan, &basis, &ids).unwrap();
    let after = e.instance(&i.id).unwrap();
    assert!(after.fabric() && after.undo.is_some());
    assert!(e.mods(&i.id).iter().any(|m| m.id == "iris"));
    assert!(e.plan(&i.id, "quality").unwrap().0.in_place.iter().any(|n| n == "Sodium"));
    let pack = root.join("ud.mrpack");
    println!("{}", e.export_instance(&i.id, &pack, false).unwrap());
    let mut z = zip::ZipArchive::new(std::fs::File::open(&pack).unwrap()).unwrap();
    let index: Value = serde_json::from_reader(z.by_name("modrinth.index.json").unwrap()).unwrap();
    assert!(index["files"].as_array().unwrap().len() >= 6 && index["dependencies"]["fabric-loader"].is_string());
    e.undo_plan(&i.id).unwrap();
    let back = e.instance(&i.id).unwrap();
    assert_eq!((back.fabric(), back.memory_mb, e.mods(&i.id).len()), (false, 2048, 0));
}

/// Microsoft skal give en kode til vores app. Selve login kræver et menneske.
#[test]
#[ignore]
fn microsoft_giver_en_kode() {
    let c = auth::start_login(stenhugger::engine::CLIENT_ID).unwrap();
    assert!(c.user.len() >= 6);
}
