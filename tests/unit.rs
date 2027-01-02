//! De samme prøver som i den gamle udgave, oversat til Rust.
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use stenhugger::backup::{Backups, Make, Scope, Settings};
use stenhugger::files::*;
use stenhugger::version::*;
use stenhugger::{catalog, content, engine, folders, install, launch, names, optimize, system};

struct Tmp(PathBuf);
impl Tmp { fn new() -> Self { let p = std::env::temp_dir().join(format!("sh-{}", new_id())); fs::create_dir_all(&p).unwrap(); Tmp(p) } }
impl Drop for Tmp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
fn put(dir: &Path, rel: &str, text: &str) { let f = dir.join(rel); fs::create_dir_all(f.parent().unwrap()).unwrap(); fs::write(f, text).unwrap(); }
fn get(dir: &Path, rel: &str) -> Option<String> { fs::read_to_string(dir.join(rel)).ok() }
fn win() -> Host { Host { name: "windows", arch: "x64", version: "10.0.26300".into() } }
fn quiet(_: u64, _: u64) {}

#[test]
fn regler() {
    let ok = |r: Value, f: &[&str]| allowed(&r, f, &win());
    assert!(ok(Value::Null, &[]));
    assert!(ok(json!([{ "action": "allow" }, { "action": "disallow", "os": { "name": "osx" } }]), &[]));
    assert!(!ok(json!([{ "action": "allow", "os": { "name": "osx" } }]), &[]));
    assert!(!ok(json!([{ "action": "allow", "features": { "is_demo_user": true } }]), &[]));
    assert!(ok(json!([{ "action": "allow", "features": { "is_demo_user": true } }]), &["is_demo_user"]));
    assert!(ok(json!([{ "action": "allow", "os": { "versionRange": { "min": "10.0.17134" } } }]), &[]));
    assert!(!ok(json!([{ "action": "allow", "os": { "versionRange": { "max": "10.0.17134" } } }]), &[]));
}

#[test]
fn maven_stier() {
    assert_eq!(maven_path("net.fabricmc:fabric-loader:0.20.1"), "net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar");
    assert_eq!(maven_path("a.b:c:1:natives-windows@zip"), "a/b/c/1/c-1-natives-windows.zip");
}

#[test]
fn fabric_erstatter_vanillas_udgave() {
    let m = merge_versions(
        &json!({ "mainClass": "P", "libraries": [{ "name": "org.ow2.asm:asm:9.6" }, { "name": "x:y:1" }], "arguments": { "game": ["a"], "jvm": ["b"] } }),
        &json!({ "mainClass": "C", "libraries": [{ "name": "org.ow2.asm:asm:9.9" }], "arguments": { "game": [], "jvm": ["c"] } }),
    );
    assert_eq!(m["libraries"], json!([{ "name": "org.ow2.asm:asm:9.9" }, { "name": "x:y:1" }]));
    assert_eq!(m["mainClass"], "C");
    assert_eq!(m["arguments"]["jvm"], json!(["b", "c"]));
}

#[test]
fn argumenter_i_gammelt_format() {
    let vars = [("auth_player_name", "Alex".to_string()), ("game_directory", r"C:\mine spil".into()), ("natives_directory", "n".into()), ("classpath", "cp".into())];
    let v = json!({ "mainClass": "Main", "minecraftArguments": "--username ${auth_player_name} --gameDir ${game_directory}" });
    let o = ArgOptions { vars: &vars, memory_mb: 2048, extra_jvm: r#"-Da="b c" -XX:+UseG1GC"#, log_arg: None };
    assert_eq!(build_args(&v, &o, &win()), ["-Da=b c", "-XX:+UseG1GC", "-Xmx2048M", "-Djava.library.path=n", "-cp", "cp", "Main", "--username", "Alex", "--gameDir", r"C:\mine spil"]);
}

#[test]
fn aldrig_demo_og_aldrig_uden_konto() {
    let v = json!({ "mainClass": "M", "arguments": { "jvm": [], "game": ["a", { "rules": [{ "action": "allow", "features": { "is_demo_user": true } }], "value": "--demo" }] } });
    assert_eq!(build_args(&v, &ArgOptions { vars: &[], memory_mb: 1024, extra_jvm: "", log_arg: None }, &win()), ["-Xmx1024M", "M", "a"]);
    let t = Tmp::new();
    let e = engine::Engine::new(t.0.clone(), Box::new(|| {})).unwrap();
    let i = e.create_instance(&engine::Input { name: " Test ".into(), mc: "1.21.11".into(), ..Default::default() }).unwrap();
    assert_eq!(i.name, "Test");
    assert_eq!(e.play(&i.id, false).unwrap_err(), engine::LOGIN_FIRST);
    let prep = install::Prep { version: v, java: "findes-ikke".into(), natives: "n".into(), game_assets: "a".into(), assets: "a".into(), libraries: "l".into(), log_arg: None, classpath: vec![] };
    let tom = stenhugger::auth::Account { name: "X".into(), uuid: "1".into(), ..Default::default() };
    for account in [None, Some(&tom)] {
        assert_eq!(launch::arguments(&prep, &launch::LaunchOptions { game_dir: &t.0, account, memory_mb: 1024, extra_jvm: "" }).unwrap_err(), engine::LOGIN_FIRST);
    }
}

#[test]
fn log4j_over_flere_linjer() {
    let s = "hej\n<log4j:Event logger=\"x\" timestamp=\"1\" level=\"WARN\" thread=\"t\">\n  <log4j:Message><![CDATA[Linje 1\nLinje 2]]></log4j:Message>\n</log4j:Event>\nslut";
    let mut p = launch::LogParser::default();
    let out: Vec<_> = s.lines().filter_map(|l| p.line(l)).collect();
    assert_eq!(out.iter().map(|l| l.level).collect::<Vec<_>>(), [launch::Level::Info, launch::Level::Warn, launch::Level::Info]);
    assert!(out[1].text.ends_with("Linje 1\nLinje 2"), "{}", out[1].text);
}

fn make_zip(file: &Path, name: &str, data: &[u8]) {
    let mut z = zip::ZipWriter::new(fs::File::create(file).unwrap());
    z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(data).unwrap();
    z.finish().unwrap();
}

#[test]
fn zip_aldrig_uden_for_mappen() {
    let t = Tmp::new();
    let f = t.0.join("a.zip");
    make_zip(&f, "sub/a.dll", b"indhold");
    install::extract(&f, &t.0.join("ud"), &Lib::default(), false).unwrap();
    assert_eq!(get(&t.0, "ud/sub/a.dll").unwrap(), "indhold");
    make_zip(&f, "../ond.dll", b"x");
    assert!(install::extract(&f, &t.0.join("ud"), &Lib::default(), false).unwrap_err().contains("Ugyldig filsti"));
    assert!(!t.0.join("ond.dll").exists());
    let windows_only: &[&str] = if cfg!(windows) { &[r"..\x", r"\x"] } else { &[] };
    for bad in ["../x", r"C:\x", "/x", "a/../../x", "C:x"].iter().chain(windows_only) { assert!(safe_join(&t.0, bad).is_err(), "{bad}"); }
}

#[test]
fn options_kun_kendte_linjer() {
    let c = [("maxFps".to_string(), "260".to_string()), ("findesIkke".into(), "1".into())];
    assert_eq!(content::edit_options("version:1\r\nmaxFps:120\r\nx:a:b\r\n", &c), "version:1\r\nmaxFps:260\r\nx:a:b\r\n");
}

#[test]
fn hukommelse() {
    let r = optimize::recommend_memory;
    assert_eq!([r("", 16309, 5), r("", 16309, 60), r("quality", 16309, 5), r("fps", 4096, 0)], [4096, 6144, 6144, 2048]);
    assert_eq!([optimize::gb(4096), optimize::gb(7680)], ["4 GB", "7,5 GB"]);
}

fn s(mc: &str) -> Settings { Settings { mc: Some(mc.into()), ..Default::default() } }
fn make<'a>(reason: &'a str, auto: bool, settings: &'a Settings, keep: &'a [String]) -> Make<'a> { Make { reason, auto, settings, keep } }

/// Gendanner og giver de indstillinger, kopien huskede.
fn back(b: &Backups, g: &Path, id: &str, scope: Scope, now: &Settings, keep: &[String]) -> Res<Settings> {
    let mut old = None;
    b.restore("i", g, id, scope, now, keep, &quiet, |s| { old = Some(s); Ok(()) })?;
    assert!(!g.join(".gendannelse").exists());
    Ok(old.unwrap())
}

#[test]
fn gendan_uden_at_roere_verdener_og_fortryd_igen() {
    let t = Tmp::new(); let g = t.0.join("g"); let b = Backups::new(t.0.join("b"));
    put(&g, "mods/a.jar", "A1"); put(&g, "config/a.cfg", "c1"); put(&g, "saves/V/level.dat", "v1"); put(&g, "saves/V/data/DistantHorizons.sqlite", "stor");
    let one = b.create("i", &g, make("før", true, &s("1"), &[]), &quiet).unwrap();
    put(&g, "mods/a.jar", "A2!"); put(&g, "mods/ny.jar", "N"); put(&g, "saves/V/level.dat", "v2!"); fs::remove_file(g.join("config/a.cfg")).unwrap();
    assert_eq!(back(&b, &g, &one, Scope::Setup, &s("2"), &[]).unwrap(), s("1"));
    let v = |r: &str| get(&g, r);
    assert_eq!((v("mods/a.jar").as_deref(), v("mods/ny.jar"), v("config/a.cfg").as_deref(), v("saves/V/level.dat").as_deref()), (Some("A1"), None, Some("c1"), Some("v2!")));
    back(&b, &g, &one, Scope::Worlds, &s("1"), &[]).unwrap();
    assert_eq!((v("saves/V/level.dat").as_deref(), v("saves/V/data/DistantHorizons.sqlite").as_deref()), (Some("v1"), Some("stor")));
    let before = b.list("i").unwrap().into_iter().filter(|x| x.reason == "Før gendannelse").next_back().unwrap();
    assert_eq!(back(&b, &g, &before.id, Scope::Worlds, &s("1"), &[]).unwrap(), s("2"));
    assert_eq!((v("mods/ny.jar").as_deref(), v("saves/V/level.dat").as_deref()), (Some("N"), Some("v2!")));
}

#[test]
fn oprydning_beholder_egne_og_beskyttede() {
    let t = Tmp::new(); let g = t.0.join("g"); let b = Backups::new(t.0.join("b"));
    put(&g, "mods/a.jar", "egen");
    let mine = b.create("i", &g, make("min", false, &s("1"), &[]), &quiet).unwrap();
    let mut keep = vec![];
    for n in 0..20 {
        put(&g, "mods/a.jar", &format!("auto nummer {n}{}", "x".repeat(n)));
        let id = b.create("i", &g, make("auto", true, &s("1"), &keep), &quiet).unwrap();
        if n == 0 { keep.push(id); }
    }
    let same = b.create("i", &g, make("uændret", true, &s("1"), &keep), &quiet).unwrap();
    let list = b.list("i").unwrap();
    assert_eq!((list[0].id.as_str(), list.len()), (same.as_str(), 17)); // 15 automatiske + den beskyttede + min egen
    let both = [mine.clone(), keep[0].clone()];
    for (id, text) in [(&mine, "egen"), (&keep[0], "auto nummer 0")] {
        back(&b, &g, id, Scope::Setup, &s("1"), &both).unwrap();
        assert_eq!(get(&g, "mods/a.jar").unwrap(), text);
    }
    b.remove_all("i").unwrap();
    assert_eq!(fs::read_dir(b.objects()).unwrap().flatten().flat_map(|d| fs::read_dir(d.path()).unwrap()).count(), 0);
}

#[test]
fn mange_filer_med_samme_indhold() {
    let t = Tmp::new(); let g = t.0.join("g"); let b = Backups::new(t.0.join("b"));
    for round in 0..15 {
        for n in 0..16 { put(&g, &format!("config/{n}.cfg"), &format!("ens {round}")); }
        b.create("i", &g, make("x", true, &s("1"), &[]), &quiet).unwrap();
    }
    assert_eq!(b.all("i").unwrap()[0].files.len(), 16);
}

#[test]
fn founder_overskriver_ikke_egne_indstillinger() {
    let t = Tmp::new();
    optimize::first_look(&t.0, true, true).unwrap();
    assert_eq!(fs::read_dir(t.0.join("config/huds")).unwrap().count(), 2);
    assert!(read_json(&t.0.join("config/huds/1000-fps.json")).unwrap()["hudClass"].as_str().unwrap().ends_with(".FpsHud"));
    assert_eq!(read_json(&t.0.join("config/gammautils.json")).unwrap()["gamma"]["value"], 15);
    write_json(&t.0.join("config/gammautils.json"), &json!({ "mine": 1 })).unwrap();
    fs::remove_file(t.0.join("config/huds/1001-cps.json")).unwrap();
    optimize::first_look(&t.0, true, true).unwrap();
    assert_eq!(read_json(&t.0.join("config/gammautils.json")).unwrap()["mine"], 1);
    assert!(!t.0.join("config/huds/1001-cps.json").exists());
    let bare = Tmp::new();
    optimize::first_look(&bare.0, false, false).unwrap();
    assert_eq!(fs::read_dir(&bare.0).unwrap().count(), 0);
}

/// Filer, som Electron-udgaven har skrevet, kan læses og gemmes igen uden at miste noget.
#[test]
fn laeser_den_gamle_udgaves_data() {
    let t = Tmp::new();
    let old = json!([
        { "id": "a", "name": "Én", "mc": "1.21.11", "loader": "fabric", "loaderVersion": "0.18.4", "memoryMb": 4096, "jvm": "", "java": "auto", "profile": "quality", "created": 1767000000000i64, "undo": { "snapshot": "s", "profile": "Flot grafik" }, "ukendt": 7 },
        { "id": "b", "name": "To", "mc": "1.8.9", "loader": "vanilla", "memoryMb": 2048, "jvm": "", "created": 1767000000001i64 }
    ]);
    write_json(&t.0.join("instances.json"), &old).unwrap();
    write_json(&t.0.join("backups/instances/a/s.json"), &json!({ "id": "s", "at": 1767000000000i64, "reason": "Før", "auto": true,
        "settings": { "mc": "1.21.11", "loader": "vanilla", "memoryMb": 2048, "jvm": "", "java": "auto" }, "files": { "mods/x.jar": { "sha1": "da39a3ee5e6b4b0d3255bfef95601890afd80709", "size": 0, "mtime": 1767000000000.1234 } } })).unwrap();
    let e = engine::Engine::new(t.0.clone(), Box::new(|| {})).unwrap();
    assert_eq!((e.backups("a").unwrap()[0].mods, e.instance("b").unwrap().java), (1, "auto".into()));
    e.create_backup("b").unwrap();
    e.rename_instance("b", "To igen").unwrap();
    let mut now = read_json(&t.0.join("instances.json")).unwrap();
    assert_eq!((now[0]["folder"].take(), now[1]["folder"].take()), (json!("Én"), json!("To igen")));
    now[0].as_object_mut().unwrap().remove("folder");
    assert_eq!(now[0], old[0]);
    assert_eq!(now[1]["name"], "To igen");
    // En ødelagt liste må aldrig blive overskrevet af en tom.
    fs::write(t.0.join("instances.json"), "[{").unwrap();
    let _ = fs::remove_file(t.0.join("instances-kopi.json"));
    assert!(engine::Engine::new(t.0.clone(), Box::new(|| {})).is_err());
    assert_eq!(get(&t.0, "instances.json").unwrap(), "[{");
}

#[test]
fn klon_mods_og_gendannelse_gennem_motoren() {
    let t = Tmp::new();
    let e = engine::Engine::new(t.0.clone(), Box::new(|| {})).unwrap();
    let i = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), loader: Loader::Fabric, memory_mb: 2048, ..Default::default() }).unwrap();
    let jar = t.0.join("min mod.jar");
    make_zip(&jar, "fabric.mod.json", "{\"id\":\"min\",\"name\":\"Min\nmod\",\"version\":\"1\"}".as_bytes());
    e.add_mods(&i.id, &[jar]).unwrap();
    assert_eq!(e.mods(&i.id)[0].name, "Min mod");
    let copy = e.clone_instance(&i.id).unwrap();
    // Favoritter huskes, men følger ikke med over i en klon.
    e.set_favorite(&i.id, true).unwrap();
    assert!(engine::Engine::new(t.0.clone(), Box::new(|| {})).unwrap().instance(&i.id).unwrap().favorite);
    assert!(!e.clone_instance(&i.id).unwrap().favorite);
    e.toggle_mod(&i.id, "min mod.jar", false).unwrap();
    assert_eq!((e.mods(&i.id)[0].enabled, e.mods(&copy.id)[0].enabled), (false, true)); // klonen er uafhængig
    let first = e.backups(&i.id).unwrap().pop().unwrap();
    e.restore_backup(&i.id, &first.id, false).unwrap();
    assert!(e.mods(&i.id).is_empty());
    assert_eq!(e.state().status(&i.id).phase, engine::Phase::Idle);
    for bad in ["", "../x", "a/b"] { assert!(e.create_instance(&engine::Input { name: "A".into(), mc: bad.into(), ..Default::default() }).is_err(), "{bad}"); }
}

#[cfg(windows)]
#[test]
fn loginnoegler_er_krypterede() {
    let closed = system::protect("hemmelig".as_bytes(), false).unwrap();
    assert!(!closed.windows(8).any(|w| w == b"hemmelig"));
    assert_eq!(system::protect(&closed, true).unwrap(), b"hemmelig");
    assert!(system::protect(b"noget andet", true).is_none());
}

#[test]
fn registreringsdatabasen() {
    let t = "\r\nHKEY_LOCAL_MACHINE\\X\\0001\r\n    DriverDesc    REG_SZ    NVIDIA GeForce RTX 4060\r\n\r\nHKEY_LOCAL_MACHINE\\X\\0002\r\n    Andet    REG_SZ    x\r\n";
    assert_eq!(system::parse_reg(t, "DriverDesc"), [("HKEY_LOCAL_MACHINE\\X\\0001".to_string(), "NVIDIA GeForce RTX 4060".to_string())]);
}

#[test]
fn opdateringer_respekterer_faste_krav() {
    let v = |p: &str, id: &str, date: &str, pin: Option<(&str, &str)>| json!({ "project_id": p, "id": id, "date_published": date, "dependencies": pin.map(|(p, v)| json!([{ "project_id": p, "version_id": v, "dependency_type": "required" }])).unwrap_or(json!([])) });
    let (old, new) = (v("a", "a1", "2026-01-01", None), v("a", "a2", "2026-02-01", None));
    assert!(catalog::newer(&old, &new, true) && !catalog::newer(&new, &old, true));
    assert!(catalog::newer(&new, &old, false)); // den nuværende passer slet ikke til spillet
    assert!(!catalog::newer(&old, &old, false));

    let up = |v: &Value| catalog::Update { project: v["project_id"].as_str().unwrap().into(), name: String::new(), from: String::new(), to: String::new(), about: String::new(), old: String::new(), dir: "mods", version: v.clone() };
    let names = |l: &[catalog::Update]| l.iter().map(|u| u.version["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    // b kræver netop a1, så a må ikke opdateres alene.
    let have = [("a".to_string(), old.clone()), ("b".to_string(), v("b", "b1", "2026-01-01", Some(("a", "a1"))))].into();
    let mut l = vec![up(&new)];
    catalog::keep_pins(&have, &mut l);
    assert!(l.is_empty());
    // Den nye b kræver a2, så sammen går det godt.
    let mut l = vec![up(&new), up(&v("b", "b2", "2026-02-01", Some(("a", "a2"))))];
    catalog::keep_pins(&have, &mut l);
    assert_eq!(names(&l), ["a2", "b2"]);
}

#[test]
fn hvad_der_sker_med_en_version() {
    use optimize::{step_for, Have, Pick, Step};
    let pick = |id: &str, pinned| Pick { version: json!({ "id": id }), by: String::new(), dir: "mods", pinned };
    let have = |id: &str, enabled| Have { dir: "mods", file: "x.jar".into(), enabled, version: json!({ "id": id }) };
    assert_eq!(step_for(&pick("1", false), None), Step::Fetch);
    assert_eq!(step_for(&pick("2", false), Some(&have("1", true))), Step::Nothing);
    assert_eq!(step_for(&pick("2", false), Some(&have("1", false))), Step::Enable);
    assert_eq!(step_for(&pick("2", true), Some(&have("1", true))), Step::Replace);
    assert_eq!(step_for(&pick("1", true), Some(&have("1", true))), Step::Nothing);
}

#[test]
fn fjern_flere_mods_og_fortryd() {
    let t = Tmp::new();
    let e = engine::Engine::new(t.0.clone(), Box::new(|| {})).unwrap();
    let i = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), loader: Loader::Fabric, ..Default::default() }).unwrap();
    let dir = e.game_dir(&i.id);
    for n in ["a.jar", "b.jar", "c.jar.disabled", "d.jar"] { put(&dir, &format!("mods/{n}"), n); }
    put(&dir, "options.txt", "x");
    let files = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let left = || { let mut l: Vec<_> = e.mods(&i.id).into_iter().map(|m| m.file).collect(); l.sort(); l };
    // Er blot én ukendt, eller peger den ud af mappen, sker der ingenting.
    for bad in ["findes-ikke.jar", "../options.txt"] { assert!(e.remove_mods(&i.id, &files(&["a.jar", bad])).is_err()); }
    assert_eq!((left().len(), get(&dir, "options.txt").as_deref()), (4, Some("x")));
    let snap = e.remove_mods(&i.id, &files(&["a.jar", "c.jar.disabled", "d.jar"])).unwrap();
    assert_eq!(left(), ["b.jar"]);
    e.restore_backup(&i.id, &snap, false).unwrap();
    assert_eq!(left(), ["a.jar", "b.jar", "c.jar.disabled", "d.jar"]);
}

#[test]
fn mappenavne() {
    for (name, want) in [("123", "123"), ("Hej: med? dig", "Hej med dig"), ("Ærø & co.", "Ærø & co"), ("../..\\x", "....x"), ("...", "instans"), ("日本", "instans"), ("Wow!; 😀 ja", "Wow ja"),
        ("con", "_con"), ("NUL.txt", "_NUL.txt"), ("com1", "_com1"), ("COM10", "COM10"), ("Console", "Console")] { assert_eq!(folders::name_for(name), want, "{name}"); }
    assert!(folders::fits("123", "123") && folders::fits("123 (12)", "123") && !folders::fits("123 (kopi)", "123") && !folders::fits("1234", "123"));
    for bad in ["", ".", "..", "a/b", "../x", "C:", "/x", "a/"] { assert!(!folders::valid(bad), "{bad}"); }
}

fn row(id: &str, name: &str) -> Value { json!({ "id": id, "name": name, "mc": "1.21.11", "loader": "fabric", "memoryMb": 2048 }) }
fn start(t: &Tmp) -> std::sync::Arc<engine::Engine> { engine::Engine::new(t.0.clone(), Box::new(|| {})).unwrap() }

/// Mapper, der hedder et id, får navn efter instansen. Verdener, mods og kopier følger med.
#[test]
fn gamle_mapper_faar_navne() {
    let t = Tmp::new();
    write_json(&t.0.join("instances.json"), &json!([row("id-1", "123"), row("id-2", "123"), row("id-3", "../../ude"), row("id-4", "optaget")])).unwrap();
    for n in 1..=4 { put(&t.0, &format!("instances/id-{n}/saves/Verden/level.dat"), &format!("verden {n}")); put(&t.0, &format!("instances/id-{n}/mods/m{n}.jar"), "x"); }
    put(&t.0, "instances/Optaget/fremmed.txt", "ikke vores");
    let e = start(&t);
    let names = |e: &engine::Engine| (1..=4).map(|n| e.game_dir(&format!("id-{n}")).file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
    let want = ["123", "123 (2)", "....ude", if cfg!(windows) { "optaget (2)" } else { "optaget" }];
    assert_eq!(names(&e), want);
    for n in 1..=4 {
        let d = e.game_dir(&format!("id-{n}"));
        assert_eq!((get(&d, "saves/Verden/level.dat").unwrap(), e.mods(&format!("id-{n}")).len(), t.0.join(format!("instances/id-{n}")).exists()), (format!("verden {n}"), 1, false));
    }
    assert_eq!(get(&t.0, "instances/Optaget/fremmed.txt").unwrap(), "ikke vores");
    // Næste start flytter ikke rundt på noget, og en kopi fra før et navneskift kan stadig gendannes.
    e.create_backup("id-1").unwrap();
    let snap = e.backups("id-1").unwrap()[0].id.clone();
    drop(e);
    let e = start(&t);
    assert_eq!(names(&e), want);
    e.rename_instance("id-1", "Nyt navn").unwrap();
    fs::remove_file(e.game_dir("id-1").join("saves/Verden/level.dat")).unwrap();
    e.restore_backup("id-1", &snap, true).unwrap();
    assert_eq!((get(&t.0, "instances/Nyt navn/saves/Verden/level.dat").unwrap(), e.instance("id-1").unwrap().name), ("verden 1".into(), "Nyt navn".into()));
}

#[test]
fn omdoeb_og_ens_navne() {
    let t = Tmp::new();
    let e = start(&t);
    let new = |name: &str| e.create_instance(&engine::Input { name: name.into(), mc: "1.21.11".into(), ..Default::default() }).unwrap().id;
    let at = |id: &str| e.game_dir(id).file_name().unwrap().to_string_lossy().into_owned();
    let (a, b) = (new("Hej"), new("Hej"));
    put(&e.game_dir(&a), "options.txt", "a");
    assert_eq!((at(&a), at(&b)), ("Hej".into(), "Hej (2)".into()));
    e.rename_instance(&a, "HEJ").unwrap(); // kun store bogstaver er nye
    assert_eq!((at(&a), get(&e.game_dir(&a), "options.txt").unwrap(), t.0.join("instances/HEJ").exists()), ("HEJ".into(), "a".into(), true));
    let copy = e.clone_instance(&a).unwrap();
    assert_eq!((at(&copy.id), get(&e.game_dir(&copy.id), "options.txt").unwrap(), at(&a)), ("HEJ (kopi)".into(), "a".into(), "HEJ".into()));
    assert!(e.rename_instance(&a, "  ").is_err());
    e.rename_instance(&a, "Væk").unwrap();
    e.rename_instance(&b, "Hej igen").unwrap();
    assert_eq!((at(&a), at(&b), fs::read_dir(t.0.join("instances")).unwrap().count()), ("Væk".into(), "Hej igen".into(), 3));
    // Hukommelse og Java kan rettes; versionen og loaderen er de samme.
    e.tune_instance(&a, &engine::Tuning { memory_mb: 1024, jvm: "-Dx=1".into(), java: "auto".into() }).unwrap();
    let i = e.instance(&a).unwrap();
    assert_eq!((i.memory_mb, i.jvm.as_str(), i.mc.as_str(), i.fabric()), (1024, "-Dx=1", "1.21.11", false));
}

/// Strømmen kan gå både før og efter, at mappen skifter navn. Verdenen skal findes begge gange.
#[test]
fn afbrudt_omdoebning_og_rettet_liste() {
    for done in [false, true] {
        let t = Tmp::new();
        let mut r = row("id", "Ny");
        (r["folder"], r["folderFrom"]) = (json!("Ny"), json!("Gammel"));
        write_json(&t.0.join("instances.json"), &json!([r])).unwrap();
        put(&t.0, if done { "instances/Ny/saves/V/level.dat" } else { "instances/Gammel/saves/V/level.dat" }, "verden");
        let e = start(&t);
        assert_eq!((get(&e.game_dir("id"), "saves/V/level.dat").unwrap(), e.game_dir("id")), ("verden".into(), t.0.join("instances").join("Ny")), "{done}");
        assert_eq!(e.instance("id").unwrap().folder_from, None);
    }
    // En liste, der peger ud af mappen, bliver ikke fulgt.
    let t = Tmp::new();
    put(&t.0, "vigtigt/fil.txt", "rør mig ikke");
    let mut r = row("id", "A");
    (r["folder"], r["folderFrom"]) = (json!("../vigtigt"), json!("../vigtigt"));
    write_json(&t.0.join("instances.json"), &json!([r])).unwrap();
    assert!(start(&t).game_dir("id").starts_with(t.0.join("instances")));
    assert_eq!(get(&t.0, "vigtigt/fil.txt").unwrap(), "rør mig ikke");
}

/// En mappe i brug beholder sit navn, og alt i den kan stadig findes. Næste start prøver igen.
#[cfg(windows)]
#[test]
fn mappe_i_brug() {
    let t = Tmp::new();
    write_json(&t.0.join("instances.json"), &json!([row("id", "Navn")])).unwrap();
    put(&t.0, "instances/id/saves/V/level.dat", "verden");
    let held = fs::File::open(t.0.join("instances/id/saves/V/level.dat")).unwrap();
    let e = start(&t);
    assert_eq!(get(&e.game_dir("id"), "saves/V/level.dat").unwrap(), "verden");
    let text = e.rename_instance("id", "Andet").unwrap();
    assert!(text.contains("i brug") && e.instance("id").unwrap().name == "Andet" && get(&e.game_dir("id"), "saves/V/level.dat").is_some(), "{text}");
    drop((held, e));
    assert_eq!(get(&start(&t).game_dir("id"), "saves/V/level.dat").unwrap(), "verden");
    assert!(t.0.join("instances/Andet").exists() && !t.0.join("instances/id").exists());
}

#[test]
fn terningens_navne() {
    let all: std::collections::HashSet<String> = (0..300).map(|_| names::random(|_| false)).collect();
    assert!(all.len() > 100 && all.iter().all(|n| n.chars().count() <= 40 && folders::name_for(n) == *n), "{}", all.len());
    let first = names::random(|_| false);
    assert!((0..300).all(|_| names::random(|n| n == first) != first));
    assert!((0..100).all(|_| (1..=6).contains(&names::die())));
}


/* ---------- Opdatering af launcheren ---------- */

#[test]
fn kun_nyere_versioner_tilbydes() {
    use stenhugger::update::newer;
    assert!(newer("0.9.1", "0.9.0") && newer("0.10.0", "0.9.9") && newer("1.0.0", "0.99.99"));
    for bad in ["0.9.0", "0.8.9", "1.0", "1.0.0.0", "+1.0.0", "v1.0.0", "", "1.0.0/../x"] { assert!(!newer(bad, "0.9.0"), "{bad}"); }
}

#[test]
fn opdatering_skal_vaere_underskrevet() {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let text = json!({ "version": "9.9.9", "size": 3, "sha256": "a".repeat(64) }).to_string();
    let sign = key.sign(text.as_bytes());
    let public = key.public_key().as_ref();
    assert_eq!(stenhugger::update::read(text.as_bytes(), sign.as_ref(), public).unwrap().version, "9.9.9");
    assert!(stenhugger::update::read(text.replace("9.9.9", "9.9.8").as_bytes(), sign.as_ref(), public).is_err());
    let other = Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap();
    assert!(stenhugger::update::read(text.as_bytes(), other.sign(text.as_bytes()).as_ref(), public).is_err());
    assert!(stenhugger::update::read(text.as_bytes(), &[], public).is_err());
    assert!(stenhugger::update::read(text.as_bytes(), sign.as_ref(), &stenhugger::update::Source::official().key).is_err());
}

#[test]
fn gammel_udgave_kommer_tilbage_hvis_den_nye_ikke_starter() {
    let t = Tmp::new();
    let (exe, new) = (t.0.join("Stenhugger.exe"), t.0.join("Stenhugger.exe.ny"));
    put(&t.0, "Stenhugger.exe", "gammel");
    put(&t.0, "Stenhugger.exe.ny", "ny");
    assert!(stenhugger::update::swap(&exe, &new, |_| Err("blokeret".into())).unwrap_err().contains("blokeret"));
    assert_eq!((get(&t.0, "Stenhugger.exe").as_deref(), fs::read_dir(&t.0).unwrap().count()), (Some("gammel"), 1));
    assert!(stenhugger::update::swap(&exe, &t.0.join("findes-ikke"), |_| Ok(())).is_err());
    assert_eq!(get(&t.0, "Stenhugger.exe").as_deref(), Some("gammel"));
    put(&t.0, "Stenhugger.exe.ny", "ny");
    stenhugger::update::swap(&exe, &new, |_| Ok(())).unwrap();
    assert_eq!(get(&t.0, "Stenhugger.exe").as_deref(), Some("ny"));
    stenhugger::update::tidy(&exe);
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 1);
}

#[test]
#[cfg(windows)]
fn laegger_sig_i_start_menuen() {
    use stenhugger::startmenu::Place;
    let t = Tmp::new();
    put(&t.0, "Hentet/fil.exe", "program");
    let (p, me) = (Place::new(&t.0.join("Local"), &t.0.join("Roaming")), t.0.join("Hentet").join("fil.exe"));
    assert!(!p.done(&me));
    p.install(&me).unwrap();
    assert_eq!(fs::read_to_string(&p.exe).unwrap(), "program");
    assert!(p.link.exists() && p.done(&p.exe) && !p.done(&me) && me.exists());
    p.install(&p.exe).unwrap(); // fra sit eget sted laves kun genvejen igen
    assert_eq!(fs::read_to_string(&p.exe).unwrap(), "program");
}

#[test]
fn data_flytter_samlet_til_appdata() {
    let t = Tmp::new();
    let (old, new) = (t.0.join(".stenhugger"), t.0.join("AppData").join(".stenhugger"));
    assert!(!engine::move_data(&old, &new)); // ny bruger: intet at flytte
    put(&old, "instances.json", "[]");
    put(&old, "instances/Hjem/saves/Ø/level.dat", "verden");
    // Ligger der noget ukendt på det nye sted, røres ingen af dem.
    put(&new, "noget.txt", "x");
    assert!(!engine::move_data(&old, &new) && old.join("instances.json").exists());
    fs::remove_file(new.join("noget.txt")).unwrap();
    assert!(engine::move_data(&old, &new) && !old.exists());
    assert_eq!(get(&new, "instances/Hjem/saves/Ø/level.dat").as_deref(), Some("verden"));
    // Er det nye sted i brug, bliver det aldrig overskrevet.
    put(&old, "instances.json", "[1]");
    assert!(!engine::move_data(&old, &new));
    assert_eq!(get(&new, "instances.json").as_deref(), Some("[]"));
}

/// En åben fil i mappen, fx fra et kørende spil, må ikke give en halv flytning.
#[test]
#[cfg(windows)]
fn data_bliver_liggende_hvis_den_er_i_brug() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Tmp::new();
    let (old, new) = (t.0.join("gammel"), t.0.join("ny"));
    put(&old, "instances.json", "[]");
    put(&old, "a.txt", "a");
    let held = fs::File::options().read(true).share_mode(1).open(old.join("a.txt")).unwrap();
    assert!(!engine::move_data(&old, &new) && get(&old, "a.txt").is_some() && !new.exists());
    drop(held);
    assert!(engine::move_data(&old, &new));
}

#[test]
fn forge_udgaver_og_gammelt_format() {
    use stenhugger::forge::{old_profile, pick, supported};
    let promos = json!({ "1.6.4-latest": "9", "1.7.10_pre4-latest": "10", "1.8.9-recommended": "11.15.1.2318", "1.8.9-latest": "11.15.1.2319", "26.4.1-latest": "68.0.4", "1.20.1-latest": "47.4.3" });
    let all = json!({ "1.8.9": ["1.8.9-11.15.1.23180-1.8.9", "1.8.9-11.15.1.2318-1.8.9"], "26.4.1": ["26.4.1-68.0.4"], "1.20.1": ["1.20.1-47.4.32"] });
    assert_eq!(pick(&promos, &all, "1.8.9").as_deref(), Some("11.15.1.2318-1.8.9"));
    assert_eq!(pick(&promos, &all, "26.4.1").as_deref(), Some("68.0.4"));
    assert_eq!(pick(&promos, &all, "1.20.1"), None); // 47.4.3 er ikke 47.4.32
    assert_eq!(pick(&promos, &all, "1.14"), None);
    let mut s: Vec<String> = supported(&promos).into_iter().collect();
    s.sort();
    assert_eq!(s, ["1.20.1", "1.8.9", "26.4.1"]);
    let v = old_profile(&json!({ "id": "x", "libraries": [{ "name": "a:b:1", "url": "http://maven.x/" }, { "name": "jline:jline:2", "clientreq": false }, { "name": "c:d:1", "clientreq": true }] }));
    assert_eq!(v["libraries"].as_array().unwrap().len(), 2);
    assert_eq!(v["libraries"][0]["url"], "https://maven.x/");
}

#[test]
fn forge_mods_kan_genkendes() {
    let t = Tmp::new();
    let toml = "modLoader=\"javafml\"\nversion=\"nej\"\n[[mods]]\n  modId = \"jei\"\nversion=\"${file.jarVersion}\"\ndisplayName='Just Enough Items'\n[[dependencies.jei]]\nmodId=\"forge\"\n";
    assert_eq!(content::forge_mod(toml, "Manifest-Version: 1.0\r\nImplementation-Version: 15.2\r\n"), Some(("jei".into(), "Just Enough Items".into(), "15.2".into())));
    fs::create_dir_all(t.0.join("mods")).unwrap();
    make_zip(&t.0.join("mods").join("ny.jar"), "META-INF/mods.toml", toml.as_bytes());
    make_zip(&t.0.join("mods").join("gammel.jar"), "mcmod.info", br#"[{"modid":"sba","name":"Skyblock Addons","version":"${version}"}]"#);
    let l = content::list_mods(&t.0);
    assert!(l.iter().all(|m| m.size == fs::metadata(t.0.join("mods").join(&m.file)).unwrap().len() && (now_ms() - m.added).abs() < 60_000));
    assert_eq!(l.iter().map(|m| (m.id.as_str(), m.name.as_str(), m.version.as_str())).collect::<Vec<_>>(), [("jei", "Just Enough Items", ""), ("sba", "Skyblock Addons", "")]);
}

#[test]
fn nyere_verdener_overlever_en_gendannelse() {
    let t = Tmp::new(); let g = t.0.join("g"); let b = Backups::new(t.0.join("b"));
    put(&g, "saves/Gammel/level.dat", "1"); put(&g, "servers.dat", "en"); put(&g, "mods/a.jar", "a");
    let one = b.create("i", &g, make("før", false, &s("1"), &[]), &quiet).unwrap();
    put(&g, "saves/Gammel/level.dat", "22"); put(&g, "saves/Gammel/ny.mca", "x"); put(&g, "saves/Ny/level.dat", "ny"); put(&g, "servers.dat", "to servere");
    back(&b, &g, &one, Scope::Worlds, &s("1"), &[]).unwrap();
    let v = |r: &str| get(&g, r);
    assert_eq!((v("saves/Gammel/level.dat").as_deref(), v("saves/Gammel/ny.mca"), v("saves/Ny/level.dat").as_deref(), v("servers.dat").as_deref()), (Some("1"), None, Some("ny"), Some("to servere")));
    fs::remove_file(g.join("servers.dat")).unwrap();
    back(&b, &g, &one, Scope::Setup, &s("1"), &[]).unwrap();
    assert_eq!(v("servers.dat").as_deref(), Some("en"));
    // Kopierne fra før gendannelsen bliver ikke skubbet ud af almindelige ændringer.
    for n in 0..20 { put(&g, "mods/a.jar", &"z".repeat(n + 2)); b.create("i", &g, make("auto", true, &s("1"), &[]), &quiet).unwrap(); }
    let list = b.list("i").unwrap();
    assert_eq!((list.iter().filter(|x| x.reason == "Før gendannelse").count(), list.iter().filter(|x| x.reason == "auto").count()), (2, 15));
}

#[test]
fn en_fejl_midt_i_gendannelsen_aendrer_intet() {
    let t = Tmp::new(); let g = t.0.join("g"); let b = Backups::new(t.0.join("b"));
    for n in 0..20 { put(&g, &format!("saves/V/region/{n}.mca"), &format!("gammel {n}")); }
    put(&g, "mods/skrivebeskyttet.jar", "gammel"); put(&g, "mods/vaek.jar", "v");
    let ro = |f: &str, on: bool| { let f = g.join(f); let mut p = fs::metadata(&f).unwrap().permissions(); p.set_readonly(on); fs::set_permissions(f, p).unwrap(); };
    ro("mods/skrivebeskyttet.jar", true);
    let one = b.create("i", &g, make("før", false, &s("1"), &[]), &quiet).unwrap();
    ro("mods/skrivebeskyttet.jar", false);
    for n in 0..20 { put(&g, &format!("saves/V/region/{n}.mca"), &format!("nyere udgave {n}")); }
    put(&g, "mods/skrivebeskyttet.jar", "nyere"); ro("mods/skrivebeskyttet.jar", true);
    fs::remove_file(g.join("mods/vaek.jar")).unwrap(); put(&g, "mods/ny.jar", "n");
    let all = |g: &Path| { let mut l: Vec<_> = stenhugger::backup::walk(g, &["mods", "saves"]).into_iter().map(|f| (get(g, &f.rel), f.rel)).collect(); l.sort(); l };
    let before = all(&g);

    // Filerne er skiftet ud, og så kan indstillingerne ikke gemmes: alt skal tilbage.
    let e = b.restore("i", &g, &one, Scope::Worlds, &s("1"), &[], &quiet, |_| Err("Disken er fuld.".into())).unwrap_err();
    assert!(e.contains("Alt er sat tilbage"), "{e}");
    assert_eq!(all(&g), before);
    assert!(!g.join(".gendannelse").exists());

    // Strømmen går midt i det: den næste handling retter op.
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| b.restore("i", &g, &one, Scope::Worlds, &s("1"), &[], &quiet, |_| panic!("med vilje"))));
    assert!(r.is_err() && g.join(".gendannelse/plan.json").exists());
    stenhugger::backup::settle(&g).unwrap();
    assert_eq!(all(&g), before);

    // En beskadiget kopi opdages, før noget røres, og efterlader ikke en dårlig fil til den næste kopi.
    let b = Backups::new(t.0.join("b"));
    let bad = b.all("i").unwrap().into_iter().find(|s| s.id == one).unwrap().files["saves/V/region/3.mca"].sha1.clone();
    let object = b.objects().join(&bad[..2]).join(&bad);
    fs::write(&object, vec![0; fs::metadata(&object).unwrap().len() as usize]).unwrap();
    assert!(back(&b, &g, &one, Scope::Worlds, &s("1"), &[]).unwrap_err().contains("Intet er ændret"));
    assert_eq!(all(&g), before);
    assert!(!object.exists());
    put(&g, "saves/V/region/3.mca", "gammel 3");
    b.create("i", &g, make("igen", false, &s("1"), &[]), &quiet).unwrap();
    back(&b, &g, &one, Scope::Worlds, &s("1"), &[]).unwrap();
    assert_eq!((get(&g, "saves/V/region/7.mca").as_deref(), get(&g, "mods/skrivebeskyttet.jar").as_deref(), get(&g, "mods/vaek.jar").as_deref(), get(&g, "mods/ny.jar")), (Some("gammel 7"), Some("gammel"), Some("v"), None));
}

/// Windows lader ikke en fil flytte, når et andet program har den åben uden at dele den.
#[cfg(windows)]
#[test]
fn en_laast_fil_stopper_gendannelsen_helt() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Tmp::new(); let g = t.0.join("g"); let b = Backups::new(t.0.join("b"));
    for n in 0..9 { put(&g, &format!("saves/V/{n}.mca"), "gammel"); }
    let one = b.create("i", &g, make("før", false, &s("1"), &[]), &quiet).unwrap();
    for n in 0..9 { put(&g, &format!("saves/V/{n}.mca"), "nyere"); }
    let held = fs::File::options().read(true).share_mode(1).open(g.join("saves/V/5.mca")).unwrap();
    let e = back(&b, &g, &one, Scope::Worlds, &s("1"), &[]).unwrap_err();
    assert!(e.contains("saves/V/5.mca er i brug") && e.contains("Alt er sat tilbage"), "{e}");
    for n in 0..9 { assert_eq!(get(&g, &format!("saves/V/{n}.mca")).as_deref(), Some("nyere")); }
    drop(held);
    back(&b, &g, &one, Scope::Worlds, &s("1"), &[]).unwrap();
    assert_eq!(get(&g, "saves/V/5.mca").as_deref(), Some("gammel"));
}

#[test]
fn en_beskadiget_kopi_spaerrer_ikke_for_resten() {
    let t = Tmp::new();
    let e = start(&t);
    let i = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), loader: Loader::Fabric, ..Default::default() }).unwrap();
    put(&e.game_dir(&i.id), "mods/a.jar", "a");
    e.create_backup(&i.id).unwrap();
    put(&t.0, &format!("backups/instances/{}/daarlig.json", i.id), "\0\0\0");
    e.toggle_mod(&i.id, "a.jar", false).unwrap();
    let list = e.backups(&i.id).unwrap();
    assert_eq!((list.len(), list.iter().filter(|b| b.damaged).count()), (2, 1)); // intet var ændret siden den første, så den genbruges
    e.delete_backup(&i.id, "daarlig").unwrap();
    assert!(e.backups(&i.id).unwrap().iter().all(|b| !b.damaged));
    assert!(e.delete_backup(&i.id, "../../../instances").is_err());
}

#[test]
fn beskadiget_liste_hentes_fra_kopien() {
    let t = Tmp::new();
    let id = { let e = start(&t); e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), ..Default::default() }).unwrap().id };
    let size = fs::metadata(t.0.join("instances.json")).unwrap().len();
    fs::write(t.0.join("instances.json"), vec![0; size as usize]).unwrap();
    let e = start(&t);
    assert!(e.instance(&id).is_ok() && e.notice.is_some());
    assert!(start(&t).notice.is_none());
    for f in ["instances.json", "instances-kopi.json"] { put(&t.0, f, "x"); }
    assert!(engine::Engine::new(t.0.clone(), Box::new(|| {})).is_err()); // hellere stoppe end at begynde forfra
    assert_eq!(get(&t.0, "instances.json").as_deref(), Some("x"));
}

#[test]
fn et_koerende_spil_huskes() {
    let t = Tmp::new();
    let id = { let e = start(&t); let i = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), ..Default::default() }).unwrap(); e.create_backup(&i.id).unwrap(); i.id };
    let mut game = if cfg!(windows) { std::process::Command::new(r"C:\Windows\System32\PING.EXE").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn() } else { std::process::Command::new("sleep").arg("60").spawn() }.unwrap();
    let p = system::Process::of(game.id()).unwrap();
    assert!(p.alive() && !system::Process { started: p.started + 1, ..p }.alive());
    write_json(&t.0.join("koerer.json"), &json!({ &id: p, "slettet": p })).unwrap();
    let e = start(&t);
    assert_eq!(e.state().status(&id).phase, engine::Phase::Running);
    let snap = e.backups(&id).unwrap()[0].id.clone();
    assert!(e.restore_backup(&id, &snap, true).unwrap_err().contains("Luk spillet") && e.rename_instance(&id, "B").is_err() && e.delete_instance(&id).is_err() && e.busy());
    e.stop(&id, true);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while e.busy() && std::time::Instant::now() < end { let _ = game.try_wait(); std::thread::sleep(std::time::Duration::from_millis(50)); }
    assert!(!e.busy() && !p.alive());
    let _ = game.wait();
    assert_eq!(e.state().status(&id).phase, engine::Phase::Idle);
    e.restore_backup(&id, &snap, true).unwrap();
    assert!(!start(&t).busy());
}

#[test]
fn preset_slaas_fra_uden_at_roere_servere_og_egne_pakker() {
    let t = Tmp::new();
    let (id, dir, snap) = {
        let e = start(&t);
        let i = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), loader: Loader::Fabric, ..Default::default() }).unwrap();
        let dir = e.game_dir(&i.id);
        put(&dir, "servers.dat", "en"); put(&dir, "mods/min.jar", "m"); put(&dir, "shaderpacks/mine.zip", "s");
        e.create_backup(&i.id).unwrap();
        (i.id.clone(), dir, e.backups(&i.id).unwrap()[0].id.clone())
    };
    put(&dir, "mods/sodium.jar", "x"); put(&dir, "shaderpacks/preset.zip", "p"); put(&dir, "servers.dat", "to servere"); put(&dir, "resourcepacks/egen.zip", "e");
    let set = |snap: &str| { let mut l = read_json(&t.0.join("instances.json")).unwrap(); l[0]["profile"] = "fps".into(); l[0]["undo"] = json!({ "snapshot": snap, "profile": "Maksimal FPS", "packs": ["shaderpacks/preset.zip"] }); write_json(&t.0.join("instances.json"), &l).unwrap(); };
    set(&snap);
    let e = start(&t);
    // En mod, der fortrydes, må ikke tage muligheden for at slå presettet fra med sig.
    e.toggle_mod(&id, "min.jar", false).unwrap();
    let last = e.backups(&id).unwrap()[0].id.clone();
    e.restore_backup(&id, &last, false).unwrap();
    assert!(e.instance(&id).unwrap().undo.is_some());
    assert!(e.undo_plan(&id).unwrap());
    let has = |r: &str| dir.join(r).exists();
    assert_eq!([has("mods/sodium.jar"), has("shaderpacks/preset.zip"), has("mods/min.jar"), has("shaderpacks/mine.zip"), has("resourcepacks/egen.zip")], [false, false, true, true, true]);
    assert_eq!(get(&dir, "servers.dat").as_deref(), Some("to servere"));
    drop(e);
    set("findes-ikke");
    let e = start(&t);
    assert!(!e.undo_plan(&id).unwrap());
    let i = e.instance(&id).unwrap();
    assert!(i.profile.is_none() && i.undo.is_none());
}

#[test]
fn reparation_og_eksport() {
    let t = Tmp::new();
    let f = t.0.join("a.zip");
    make_zip(&f, "a.dll", b"indhold");
    put(&t.0, "ud/a.dll", "skadet!");
    install::extract(&f, &t.0.join("ud"), &Lib::default(), false).unwrap();
    assert_eq!(get(&t.0, "ud/a.dll").unwrap(), "skadet!");
    install::extract(&f, &t.0.join("ud"), &Lib::default(), true).unwrap();
    assert_eq!(get(&t.0, "ud/a.dll").unwrap(), "indhold");

    put(&t.0, "g/options.txt", "fov:0.5\nlastServer:min.hemmelige.server\nlang:da_dk\n");
    let out = t.0.join("p.mrpack");
    stenhugger::pack::export("P", "1.21.11", None, &t.0.join("g"), &out, false, &quiet).unwrap();
    let mut z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut z.by_name("overrides/options.txt").unwrap(), &mut text).unwrap();
    assert_eq!(text, "fov:0.5\nlang:da_dk\n");
    assert_eq!(content::forge_mod("[[ mods ]]\nmodId='a'\ndisplayName=\"A\"\nversion=\"1\"\n [[dependencies.a]]\nmodId=\"b\"", "").unwrap().0, "a");
}

/// Stop skal virke som krydset: vinduet får besked om at lukke, og processen bliver ikke slået ihjel.
#[cfg(windows)]
#[test]
fn stop_beder_vinduet_om_at_lukke() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let me = system::Process::of(std::process::id()).unwrap();
    assert!(!system::Process { started: me.started + 1, ..me }.close()); // et genbrugt nummer røres ikke
    unsafe {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let w = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 80, 80, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        assert!(!w.is_null());
        assert!(me.close());
        let mut m: MSG = std::mem::zeroed();
        assert!(PeekMessageW(&mut m, w, WM_CLOSE, WM_CLOSE, PM_REMOVE) != 0);
        DestroyWindow(w);
    }
}

#[test]
fn hjaelpemods_ryger_kun_naar_ingen_bruger_dem() {
    use std::collections::{HashMap, HashSet};
    use stenhugger::optimize::{with_helpers, Have};
    let have = |needs: &[&str]| Have { dir: "mods", file: String::new(), enabled: true, version: serde_json::json!({ "dependencies": needs.iter().map(|n| serde_json::json!({ "dependency_type": "required", "project_id": n })).collect::<Vec<_>>() }) };
    let installed: HashMap<String, Have> = [("lite", have(&["mali", "delt", "P7dR8mSH"])), ("mali", have(&["dyb"])), ("dyb", have(&[])), ("delt", have(&[])), ("min", have(&["delt"])), ("P7dR8mSH", have(&[])), ("ny", have(&[]))].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let set = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
    assert_eq!(with_helpers(&installed, set(&["lite"]), &set(&[])), set(&["lite", "mali", "dyb"]));
    // Det, man havde i forvejen, bliver liggende.
    assert_eq!(with_helpers(&installed, set(&["lite"]), &set(&["mali"])), set(&["lite"]));
}

#[test]
fn egne_mods_bliver_naar_presettet_slaas_fra() {
    let t = Tmp::new();
    let jar = |dir: &Path, file: &str, id: &str, needs: &[&str]| { let d: serde_json::Map<String, Value> = needs.iter().map(|n| (n.to_string(), json!("*"))).collect(); fs::create_dir_all(dir.join("mods")).unwrap(); make_zip(&dir.join("mods").join(file), "fabric.mod.json", json!({ "id": id, "name": id, "version": "1", "depends": d }).to_string().as_bytes()) };
    let (id, dir, snap) = {
        let e = start(&t);
        let i = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), loader: Loader::None, ..Default::default() }).unwrap();
        let dir = e.game_dir(&i.id);
        jar(&dir, "min-1.jar", "min", &[]);
        e.create_backup(&i.id).unwrap();
        (i.id.clone(), dir, e.backups(&i.id).unwrap()[0].id.clone())
    };
    // Presettet lagde Sodium og Fabric API ind. Siden er en mod opdateret, og en ny er kommet til.
    fs::remove_file(dir.join("mods/min-1.jar")).unwrap();
    jar(&dir, "min-2.jar", "min", &[]); jar(&dir, "sodium.jar.disabled", "sodium", &[]); jar(&dir, "api.jar", "fabric-api", &[]); jar(&dir, "egen.jar", "egen", &["fabric-rendering-v1"]);
    let mut l = read_json(&t.0.join("instances.json")).unwrap();
    l[0]["loader"] = "fabric".into(); l[0]["profile"] = "fps".into();
    l[0]["undo"] = json!({ "snapshot": snap, "profile": "Maksimal FPS", "mods": ["sodium.jar", "api.jar"] });
    write_json(&t.0.join("instances.json"), &l).unwrap();
    let e = start(&t);
    assert!(e.undo_plan(&id).unwrap());
    let mut files: Vec<String> = e.mods(&id).into_iter().map(|m| m.file).collect();
    files.sort();
    assert_eq!(files, ["api.jar", "egen.jar", "min-2.jar"]);
    let i = e.instance(&id).unwrap();
    assert!(i.fabric() && i.profile.is_none() && i.undo.is_none());
}

#[test]
fn sidste_aendring_kan_findes() {
    let t = Tmp::new();
    let e = start(&t);
    let id = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.11".into(), loader: Loader::Fabric, ..Default::default() }).unwrap().id;
    let dir = e.game_dir(&id);
    put(&dir, "mods/a.jar", "a");
    assert!(e.before_last_change(&id).unwrap().is_none());
    // Kopien før ændringen er den, man selv lige har taget, for de to er ens.
    e.create_backup(&id).unwrap();
    assert!(e.before_last_change(&id).unwrap().is_none());
    e.toggle_mod(&id, "a.jar", false).unwrap();
    let first = e.before_last_change(&id).unwrap().unwrap();
    assert!(!first.auto);
    e.remove_mods(&id, &["a.jar.disabled".to_string()]).unwrap();
    let last = e.before_last_change(&id).unwrap().unwrap();
    assert!(last.auto && last.id != first.id);
    e.restore_backup(&id, &last.id, false).unwrap();
    assert!(dir.join("mods/a.jar.disabled").exists());
    // Er den fortrudt, er det næste skridt tilbage til det, der var før den.
    assert_eq!(e.before_last_change(&id).unwrap().unwrap().id, first.id);
}

#[test]
fn fjern_shader_og_ressourcepakke_og_fortryd() {
    use catalog::Shelf::{Mods, Packs, Shaders};
    let t = Tmp::new();
    let e = start(&t);
    let id = e.create_instance(&engine::Input { name: "A".into(), mc: "1.21.1".into(), loader: Loader::Fabric, ..Default::default() }).unwrap().id;
    let dir = e.game_dir(&id);
    for f in ["shaderpacks/photon.zip", "shaderpacks/photon.zip.txt", "shaderpacks/bsl.zip", "resourcepacks/mappe/pack.mcmeta", "resourcepacks/mappe/assets/a.png", "mods/a.jar"] { put(&dir, f, "1234"); }
    let names = |s| e.packs(&id, s).into_iter().map(|p| (p.name, p.size)).collect::<Vec<_>>();
    assert_eq!(names(Shaders), [("bsl".to_string(), 4), ("photon".to_string(), 4)]);
    assert_eq!(names(Packs), [("mappe".to_string(), 8)]);
    // Kun det, der står på listen, kan fjernes.
    for (s, bad) in [(Shaders, "../mods"), (Shaders, "photon.zip.txt"), (Packs, "photon.zip"), (Mods, "a.jar")] { assert!(e.remove_pack(&id, s, bad).is_err(), "{bad}"); }
    let snap = e.remove_pack(&id, Shaders, "photon.zip").unwrap();
    assert_eq!(names(Shaders).len(), 1);
    assert!(!dir.join("shaderpacks/photon.zip.txt").exists());
    e.restore_backup(&id, &snap, false).unwrap();
    assert!(dir.join("shaderpacks/photon.zip").exists() && dir.join("shaderpacks/photon.zip.txt").exists());
    let snap = e.remove_pack(&id, Packs, "mappe").unwrap();
    assert!(names(Packs).is_empty() && dir.join("mods/a.jar").exists());
    e.restore_backup(&id, &snap, false).unwrap();
    assert_eq!(names(Packs), [("mappe".to_string(), 8)]);
}

#[test]
fn forges_filer_kan_hentes_et_andet_sted() {
    assert_eq!(mirror("https://maven.minecraftforge.net/com/typesafe/akka/a/1/a-1.jar").as_deref(), Some("https://repo1.maven.org/maven2/com/typesafe/akka/a/1/a-1.jar"));
    for own in ["https://maven.minecraftforge.net/net/minecraftforge/forge/1/forge-1.jar", "https://libraries.minecraft.net/a/b.jar", "https://maven.minecraftforge.net.ondt.dk/a/b.jar"] { assert_eq!(mirror(own), None, "{own}"); }
}
