//! Går alle sider igennem på en maskine uden bruger og gemmer et billede af hver. Bygges kun med `--features selftest`.
use crate::app::{App, Ask, Dialog, Planning, Tab, Updates, Stage};
use eframe::egui::{self, *};
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use stenhugger::catalog::{Check, Update};
use stenhugger::engine::{Engine, Input, Phase, Status};
use stenhugger::files::{new_id, now_ms, write_json};
use stenhugger::launch::{Level, Line};
use stenhugger::system::Hardware;

/// En mappe med opdigtede instanser, så billederne ligner en rigtig brug.
pub fn prepare_home() {
    let home = std::env::temp_dir().join(format!("stenhugger-selvtest-{}", new_id()));
    std::env::set_var("STENHUGGER_HOME", &home);
    let e = Engine::new(home.clone(), Box::new(|| {})).unwrap();
    let make = |name: &str, mc: &str, fabric: bool, mb| e.create_instance(&Input { name: name.into(), mc: mc.into(), loader: if fabric { stenhugger::version::Loader::Fabric } else { stenhugger::version::Loader::None }, memory_mb: mb, ..Default::default() }).unwrap().id;
    make("Gammel PvP", "1.8.9", false, 2048);
    make("Et meget langt navn der ikke kan være her", "26.4.1", true, 2048);
    let a = make("Overlevelse", "1.21.11", true, 4096);
    let dir = e.game_dir(&a);
    for f in ["sodium", "lithium", "iris", "zoomer"] {
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        let mut z = zip::ZipWriter::new(std::fs::File::create(dir.join("mods").join(format!("{f}.jar"))).unwrap());
        z.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut z, json!({ "id": f, "name": f, "version": "1.2.3+mc1.21.11" }).to_string().as_bytes()).unwrap();
        z.finish().unwrap();
    }
    for (i, w) in ["Hjemmebasen", "Kreativ", "Øen mod nord"].iter().enumerate() {
        let d = dir.join("saves").join(w);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("level.dat"), b"x").unwrap();
        if i == 0 { std::fs::write(d.join("icon.png"), include_bytes!("../assets/icon.png")).unwrap(); }
    }
    std::fs::write(dir.join("options.txt"), "renderDistance:32\nmaxFps:120\nenableVsync:true\nparticles:2\nentityShadows:true\nbiomeBlendRadius:2\nsimulationDistance:12\n").unwrap();
    for n in 1..=9 { make(&format!("Server {n}"), "1.21.11", true, 4096); }
    e.create_backup(&a).unwrap();
    e.toggle_mod(&a, "zoomer.jar", false).unwrap();
    std::fs::write(home.join("backups").join("instances").join(&a).join("daarlig.json"), b"x").unwrap();
    let mut list = stenhugger::files::read_json(&home.join("instances.json")).unwrap();
    list[0]["favorite"] = true.into();
    list[1]["favorite"] = true.into();
    list[0]["loader"] = "forge".into();
    list[0]["loaderVersion"] = "11.15.1.2318-1.8.9".into();
    list[2]["lastPlayed"] = now_ms().into();
    list[2]["loaderVersion"] = "0.18.4".into();
    list[2]["profile"] = "fps".into();
    list[2]["undo"] = json!({ "snapshot": "x", "profile": "Maksimal FPS" });
    write_json(&home.join("instances.json"), &list).unwrap();
}

type Action = Box<dyn Fn(&mut App)>;
type Ready = Box<dyn Fn(&App) -> bool>;

fn click(a: &mut App, at: [f32; 2], button: PointerButton) {
    let pos = pos2(at[0], at[1]);
    a.mouse.push_back(Event::PointerMoved(pos));
    for pressed in [true, false] { a.mouse.push_back(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE }); }
}

fn shift_click(a: &mut App, at: [f32; 2]) {
    a.shift = true;
    click(a, at, PointerButton::Primary);
}

pub struct Script { dir: PathBuf, steps: Vec<(&'static str, Option<[f32; 2]>, Action, Ready)>, at: usize, since: Option<Instant>, asked: bool, settled: u32 }

impl Script {
    pub fn new(dir: PathBuf) -> Self {
        let tab = |t: Tab| -> Action { Box::new(move |a| { a.dialog = None; a.show_tab(t); }) };
        let id = |a: &App| a.selected.clone().unwrap();
        let now: fn() -> Ready = || Box::new(|a| a.facts.is_some() && !a.versions.is_empty());
        let steps: Vec<(&'static str, Option<[f32; 2]>, Action, Ready)> = vec![
            ("1-overblik", None, Box::new(|a| a.eng.fake_hardware(Hardware { cpu: "AMD Ryzen 7 5700X".into(), threads: 16, ram_mb: 16309, os: "Windows 11 Pro".into(), gpu: "NVIDIA GeForce RTX 4060".into(), vram_mb: 8188, javas: vec![] })), now()),
            ("1-menu", None, Box::new(|a| click(a, [90.0, 266.0], PointerButton::Secondary)), Box::new(|a| a.mouse.is_empty())),
            ("1-omdoeb", None, Box::new(|a| click(a, [130.0, 318.0], PointerButton::Primary)), Box::new(|a| a.mouse.is_empty() && matches!(a.dialog, Some(Dialog::Rename { .. })))),
            ("1-omdoebt", None, Box::new(|a| {
                a.dialog = None;
                let id = a.selected.clone().unwrap();
                a.eng.rename_instance(&id, "Bygge: hus?").unwrap();
                assert!(a.eng.game_dir(&id).ends_with("Bygge hus") && a.eng.game_dir(&id).exists());
                a.advanced = true;
                a.form.jvm = "-XX:+UseZGC".into();
            }), now()),
            ("1-menu-igen", None, Box::new(|a| { a.advanced = false; click(a, [90.0, 266.0], PointerButton::Secondary) }), Box::new(|a| a.mouse.is_empty())),
            // Tryk på "Slet instans..." i menuen: Server 9 skal blive valgt, og dialogen skal spørge om netop den.
            ("1-menu-slet", None, Box::new(|a| click(a, [130.0, 350.0], PointerButton::Primary)), Box::new(|a| a.mouse.is_empty() && a.dialog.is_some())),
            ("2-mods", None, Box::new(|a| { a.dialog = None; let id = a.eng.state().instances[2].id.clone(); a.select(&id); a.show_tab(Tab::Mods); }), Box::new(|a| a.mods.is_some())),
            // Tryk på den første og så med Shift på den tredje: tre skal være valgt.
            ("2-valgt", None, Box::new(|a| { click(a, [450.0, 236.0], PointerButton::Primary); shift_click(a, [450.0, 304.0]); }), Box::new(|a| a.mouse.is_empty() && a.marked.len() == 3)),
            ("2-sorteret", Some([820.0, 560.0]), Box::new(|a| { a.marked.clear(); click(a, [780.0, 206.0], PointerButton::Primary); }), Box::new(|a| a.mouse.is_empty() && a.sort == (3, true))),
            ("2-mod-menu", Some([1024.0, 740.0]), Box::new(|a| { a.sort = (0, false); click(a, [450.0, 236.0], PointerButton::Secondary); }), Box::new(|a| a.mouse.is_empty())),
            ("2-opdateringer", None, Box::new(|a| {
                a.marked.clear();
                let u = |name: &str, from: &str, to: &str, about: &str| Update { project: name.into(), name: name.into(), from: from.into(), to: to.into(), about: about.into(), old: String::new(), dir: "mods", version: json!({}) };
                let check = Check { updates: vec![u("Lithium", "mc1.21.11-0.21.1-fabric", "mc1.21.11-0.21.4-fabric", "Nyere udgave."), u("Sodium", "mc1.21.10-0.7.3-fabric", "mc1.21.11-0.8.15-fabric", "Den nuværende er ikke lavet til 1.21.11.")], missing: vec!["Iris".into()], unknown: vec!["Min egen mod".into()] };
                a.updates = Updates::Ready { check, basis: Default::default(), picked: ["Sodium".to_string()].into() };
                a.undo = Some(("x".into(), "Zoomify er installeret.".into()));
            }), now()),
            ("2-find", None, Box::new(|a| { a.updates = Updates::None; a.undo = None; a.open_finder(stenhugger::catalog::Shelf::Mods); }), Box::new(|a| a.finder.as_ref().is_some_and(|f| !f.busy))),
            ("2-find-info", None, Box::new(|a| click(a, [362.0, 237.0], PointerButton::Primary)), Box::new(|a| a.mouse.is_empty() && a.dialog.is_none())),
            ("2-find-klient", None, Box::new(|a| { a.finder.as_mut().unwrap().client = true; a.search(false); }), Box::new(|a| a.finder.as_ref().is_some_and(|f| !f.busy))),
            ("2-find-lille", Some([820.0, 560.0]), Box::new(|a| { a.finder.as_mut().unwrap().client = false; a.finder.as_mut().unwrap().query = "zoom".into(); a.search(false); }), Box::new(|a| a.finder.as_ref().is_some_and(|f| !f.busy))),
            ("2-tilfoej", Some([1024.0, 740.0]), Box::new(|a| { let f = a.finder.as_ref().unwrap(); let h = f.hits.iter().find(|h| h.title.contains("Zoomify")).unwrap_or(&f.hits[0]).clone(); a.ask_add(h); }), Box::new(|a| a.dialog.is_some())),
            ("2-shaders", None, Box::new(|a| {
                a.dialog = None;
                let dir = a.eng.game_dir(&a.selected.clone().unwrap()).join("shaderpacks");
                std::fs::create_dir_all(&dir).unwrap();
                for (n, kb) in [("photon_v1.4.zip", 900), ("ComplementaryReimagined_r5.6.1.zip", 560)] { std::fs::write(dir.join(n), vec![0; kb * 1024]).unwrap(); }
                a.open_finder(stenhugger::catalog::Shelf::Shaders);
            }), Box::new(|a| a.finder.as_ref().is_some_and(|f| !f.busy && f.packs.len() == 2))),
            ("2-shaders-lille", Some([820.0, 560.0]), Box::new(|_| {}), now()),
            ("3-ydelse", Some([1024.0, 740.0]), Box::new(|a| { a.dialog = None; a.finder = None; a.show_tab(Tab::Perf); }), now()),
            ("3-ydelse-forslag", None, Box::new(|a| a.selftest_plan("quality")), Box::new(|a| matches!(a.planning, Planning::Ready { .. }))),
            ("3-skift", None, Box::new(|a| { a.dialog = None; if let Planning::Ready { plan, picked, .. } = &mut a.planning {
                let mut c = plan.changes[0].clone();
                (c.id, c.kind, c.title, c.from, c.to) = ("tidy".into(), stenhugger::optimize::Kind::Tidy, "Ryd op efter Maksimal FPS".into(), String::new(), "1 fil".into());
                c.why = "Fjerner Better Block Entities. Mods, du selv har installeret, bliver.".into();
                picked.insert(c.id.clone());
                plan.changes.insert(0, c);
            } }), now()),
            ("3-founder", Some([1120.0, 900.0]), Box::new(|a| a.selftest_plan("founder")), Box::new(|a| matches!(a.planning, Planning::Ready { .. }))),
            ("3-popup-photon", None, Box::new(|a| if let Planning::Ready { picked, .. } = &mut a.planning { picked.insert("photon-shader".into()); }), now()),
            ("3-popup-lille", Some([820.0, 560.0]), Box::new(|_| {}), Box::new(|a| matches!(a.dialog, Some(Dialog::Preset)))),
            ("3-founder-liste", Some([1120.0, 900.0]), Box::new(|a| a.dialog = None), now()),
            ("3-slaa-fra", None, Box::new(|a| { a.planning = Planning::None; a.dialog = Some(Dialog::Ask { what: Ask::PresetOff, check: false }); }), now()),
            ("3-hukommelse", Some([1024.0, 940.0]), Box::new(|a| { a.dialog = None; a.planning = Planning::None; a.form.memory_mb = 6144; }), now()),
            ("4-kopier", Some([1024.0, 740.0]), tab(Tab::Backups), Box::new(|a| a.snaps.is_some())),
            ("4-gendan", None, Box::new(|a| { let b = a.snaps.as_ref().unwrap().iter().find(|b| !b.damaged).unwrap().clone(); a.dialog = Some(Dialog::Ask { what: Ask::Restore(b), check: true }); }), now()),
            ("5-uden-fabric", None, Box::new(|a| { a.dialog = None; a.eng.state().instances[0].loader = "vanilla".into(); let id = a.eng.state().instances[0].id.clone(); a.select(&id); a.show_tab(Tab::Perf); }), Box::new(|a| a.fabric_versions.is_some() && a.forge_versions.is_some())),
            ("5-uden-fabric-mods", None, Box::new(|a| { a.show_tab(Tab::Mods); a.open_finder(stenhugger::catalog::Shelf::Mods); }), now()),
            ("5-stop", None, Box::new(move |a| { let i = id(a); a.eng.state().instances[0].loader = "forge".into(); a.select(&i); a.show_tab(Tab::Overview); a.eng.set_status(&i, Status { phase: Phase::Running, used_mb: Some(3100), ..Default::default() }); a.dialog = Some(Dialog::Ask { what: Ask::Stop(false), check: false }); }), now()),
            ("5-lukker", None, Box::new(move |a| { a.dialog = None; a.eng.set_status(&id(a), Status { phase: Phase::Running, label: "Lukker spillet, når verdenen er gemt".into(), closing: true, ..Default::default() }); }), now()),
            ("6-log", None, Box::new(move |a| {
                a.dialog = None;
                let i = id(a);
                a.eng.set_status(&i, Status { phase: Phase::Installing, label: "Henter lyde og sprog".into(), done: 212 << 20, total: 1410 << 20, ..Default::default() });
                let l = |level, text: &str| Line { level, text: text.into() };
                a.eng.state().logs.insert(i, [l(Level::Info, "22:10:01  Loading Minecraft 1.21.11 with Fabric Loader 0.18.4"), l(Level::Warn, "22:10:02  Mod har ingen signatur"), l(Level::Error, "22:10:03  Kunne ikke læse filen\n  at net.minecraft.x")].into());
                a.show_tab(Tab::Log);
            }), now()),
            ("7-opdatering", None, Box::new(|a| { a.show_tab(Tab::Overview); a.upgrade.ready = Some(stenhugger::update::Release { version: "1.0.0".into(), size: 1, sha256: String::new() }); a.upgrade.error = "Den hentede fil er ikke den rigtige.".into(); }), now()),
            ("7-fejl-lille", Some([820.0, 560.0]), Box::new(move |a| { a.upgrade.error.clear(); let i = id(a); a.eng.set_status(&i, Status::default()); a.show_tab(Tab::Overview); a.eng.set_error(&i, Some("Minecraft lukkede med fejlkode 1.".into())); }), now()),
            ("7-fortryd", Some([1120.0, 740.0]), Box::new(|a| { let id = a.eng.state().instances[2].id.clone(); a.select(&id); a.undo_last(); }), Box::new(|a| matches!(a.dialog, Some(Dialog::Ask { what: Ask::Restore(_), .. })))),
            // En fejl i baggrunden skal kunne ses og ligge i fejl.log.
            ("7-nedbrud", None, Box::new(move |a| { let i = id(a); a.dialog = None; a.eng.set_error(&i, None); a.selftest_crash(); }), Box::new(move |a| {
                a.eng.state().status(&id(a)).error.is_some_and(|e| e.starts_with("Noget gik galt")) && std::fs::read_to_string(stenhugger::engine::home().join("fejl.log")).is_ok_and(|t| t.contains("med vilje"))
            })),
            ("8-navn", Some([1120.0, 740.0]), Box::new(|a| a.open_welcome()), now()),
            ("8-terning", None, Box::new(|a| click(a, [813.0, 366.0], PointerButton::Primary)), Box::new(|a| a.mouse.is_empty() && !a.welcome.name.is_empty() && a.welcome.rolled.is_none())),
            ("8-version", None, Box::new(|a| a.welcome.stage = Stage::Version), Box::new(|a| !a.versions.is_empty() && !a.welcome.mc.is_empty())),
            ("8-version-aaben", None, Box::new(|a| click(a, [560.0, 322.0], PointerButton::Primary)), Box::new(|a| a.mouse.is_empty())),
            ("8-version-lille", Some([820.0, 560.0]), Box::new(|a| a.welcome.snapshots = true), now()),
            ("8-fabric", Some([1120.0, 740.0]), Box::new(|a| a.welcome.stage = Stage::Loader), Box::new(|a| a.fabric_versions.is_some() && a.forge_versions.is_some())),
            ("8-fabric-gammel", None, Box::new(|a| a.welcome.mc = "1.8.9".into()), Box::new(|a| a.fabric_versions.is_some())),
            ("8-oprettet", Some([1120.0, 740.0]), Box::new(|a| { a.welcome.name = "Mosskoven".into(); a.welcome.mc = "1.21.11".into(); a.create(); }), Box::new(|a| !a.welcome.open && a.facts.is_some())),
            ("8-ingen-mods", None, Box::new(|a| a.show_tab(Tab::Mods)), Box::new(|a| a.mods.is_some())),
            ("8-tom", None, Box::new(|a| { a.cancel_welcome(); a.selected = None; }), now()),
            ("9-start-menu", None, Box::new(|a| { a.open_welcome(); a.dialog = Some(Dialog::StartMenu { busy: false, error: String::new() }); }), now()),
            ("9-login-start", None, Box::new(|a| a.dialog = Some(Dialog::Login { code: None, busy: false, error: String::new() })), now()),
            ("9-login", None, Box::new(|a| a.dialog = Some(Dialog::Login { code: Some("ABCD1234".into()), busy: false, error: String::new() })), now()),
            // Et tryk ved siden af må ikke lukke et login, der er i gang.
            ("9-login-klik", None, Box::new(|a| click(a, [40.0, 500.0], PointerButton::Primary)), Box::new(|a| a.mouse.is_empty() && matches!(a.dialog, Some(Dialog::Login { code: Some(_), .. })))),
        ];
        std::fs::create_dir_all(&dir).unwrap();
        Script { dir, steps, at: 0, since: None, asked: false, settled: 0 }
    }

    pub fn step(&mut self, app: &mut App, ctx: &Context) {
        ctx.request_repaint_after(Duration::from_millis(50));
        let Some((name, size, action, ready)) = self.steps.get(self.at) else { return };
        let Some(since) = self.since else {
            if let Some(s) = size { ctx.send_viewport_cmd(ViewportCommand::InnerSize(vec2(s[0], s[1]))); }
            action(app);
            self.since = Some(Instant::now());
            return;
        };
        if self.asked {
            let shot = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None }));
            if let Some(img) = shot {
                let px: Vec<u8> = img.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
                image::save_buffer(self.dir.join(format!("{name}.png")), &px, img.size[0] as u32, img.size[1] as u32, image::ColorType::Rgb8).unwrap();
                println!("{name}: {}x{}", img.size[0], img.size[1]);
                (self.at, self.since, self.asked, self.settled) = (self.at + 1, None, false, 0);
                if self.at == self.steps.len() { println!("faerdig"); std::process::exit(0); }
            }
        } else if ready(app) || since.elapsed() > Duration::from_secs(40) {
            if !ready(app) && self.settled == 0 { println!("{name}: blev ikke klar"); }
            self.settled += 1;
            if self.settled > 12 && since.elapsed() > Duration::from_millis(600) { // menuer og dialoger toner frem
                self.asked = true; ctx.send_viewport_cmd(ViewportCommand::Screenshot(UserData::default())); }
        }
    }

}
