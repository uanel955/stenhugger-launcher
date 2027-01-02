//! Brugerfladen. Alt langsomt kører i `job`, og svaret kommer tilbage som en funktion, der udføres før næste tegning.
use crate::theme::*;
use eframe::egui::*;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use stenhugger::backup::{Settings, Summary};
use stenhugger::catalog::{Adding, Check, Hit, Shelf, PAGE, SHELVES};
use stenhugger::content::{Mod, Pack};
use stenhugger::engine::{home, Engine, Instance, Overview, Phase, Status, Tuning};
use stenhugger::files::{write_file, Res, VERSION};
use stenhugger::launch::Level;
use stenhugger::modrinth;
use stenhugger::version::Loader;
use stenhugger::startmenu::{self, Place};
use stenhugger::update::Release;
use stenhugger::optimize::{self, Change, Fetch, Kind, COUNTER, gb, recommend_memory, Plan, MEASURED, PROFILES};

type Done = Box<dyn FnOnce(&mut App) + Send>;
const DISCLAIMER: &str = "Ikke et officielt Minecraft-produkt. Ikke godkendt af eller tilknyttet Mojang eller Microsoft.";

#[path = "wizard.rs"]
mod wizard;
pub use wizard::Welcome;
#[cfg(feature = "selftest")]
pub use wizard::Stage;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab { Overview, Mods, Perf, Backups, Log }
pub const TABS: [(Tab, &str); 5] = [(Tab::Overview, "Overblik"), (Tab::Mods, "Mods"), (Tab::Perf, "Presets"), (Tab::Backups, "Tidligere versioner"), (Tab::Log, "Log")];
const FOLDERS: [(&str, &str); 6] = [("Instans", ""), ("Verdener", "saves"), ("Skærmbilleder", "screenshots"), ("Ressourcepakker", "resourcepacks"), ("Shaders", "shaderpacks"), ("Config", "config")];

pub enum Ask { Delete, PresetOff, Export, Restore(Summary), DeleteBackup(Summary), /** Sand, hvis spillet skal lukkes uden at gemme. */ Stop(bool) }

pub enum Dialog {
    StartMenu { busy: bool, error: String },
    Add { plan: Adding, basis: Settings },
    /// Viser alt, det valgte preset henter. Selve forslaget ligger i `planning`.
    Preset,
    Rename { name: String, error: String, focus: bool },
    Login { code: Option<String>, busy: bool, error: String },
    Ask { what: Ask, check: bool },
}

#[derive(Default)]
pub enum Planning { #[default] None, Loading(String), Ready { plan: Plan, basis: Settings, picked: HashSet<String> } }

/// En ny udgave af launcheren selv.
#[derive(Default)]
pub struct Upgrade { pub ready: Option<Release>, pub busy: bool, pub error: String, done: Arc<AtomicI64> }

#[derive(Default)]
pub enum Updates { #[default] None, Checking, Ready { check: Check, basis: Settings, picked: HashSet<String> } }

/// Hvor længe der ventes, efter man er holdt op med at skrive, før der søges.
const TYPING: Duration = Duration::from_millis(350);

#[derive(Default)]
pub struct Finder {
    pub query: String, pub shelf: Shelf, pub client: bool, pub hits: Vec<Hit>, pub installed: HashSet<String>, /** De shaders eller pakker, der ligger i instansen. */ pub packs: Vec<Pack>, pub busy: bool, pub preparing: Option<String>,
    /// Antallet på Modrinth, og om det gælder en søgning eller hele hylden.
    total: Option<(u64, bool)>, more: bool, seq: u32, typed: Option<Instant>, focus: bool, error: String,
}

impl Finder {
    /// Begynder en søgning og giver dens nummer, tekst, hvor den starter, og om der søges efter noget bestemt.
    fn begin(&mut self, more: bool) -> (u32, String, usize, bool) {
        self.typed = None;
        self.seq += 1;
        self.busy = true;
        self.error.clear();
        (self.seq, self.query.clone(), if more { self.hits.len() } else { 0 }, !self.query.trim().is_empty())
    }

    fn answer(&mut self, r: Res<(Vec<Hit>, u64)>, offset: usize, searched: bool) {
        self.busy = false;
        match r {
            Ok((hits, total)) => {
                if offset == 0 { self.hits.clear(); }
                for h in hits { if !self.hits.iter().any(|o| o.project == h.project) { self.hits.push(h); } }
                self.more = offset + PAGE < total as usize;
                self.total = Some((total, searched));
            }
            Err(e) => self.error = e,
        }
    }

    /// Om der skal søges nu: på Enter, eller når man er holdt op med at skrive.
    fn typing(&mut self, ui: &Ui, r: &Response) -> bool {
        if r.changed() { self.typed = Some(Instant::now()); }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { return true; }
        let Some(t) = self.typed else { return false };
        if t.elapsed() <= TYPING { ui.ctx().request_repaint_after(TYPING); }
        t.elapsed() > TYPING
    }
}

/// Sættes til sand, når Microsoft har godkendt ansøgningen om Minecraft-login.
const LOGIN_APPROVED: bool = false;

pub struct App {
    pub eng: Arc<Engine>,
    ctx: Context,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    pub selected: Option<String>,
    pub tab: Tab,
    pub notice: String,
    pub facts: Option<Overview>,
    pub mods: Option<Vec<Mod>>,
    pub snaps: Option<Vec<Summary>>,
    pub planning: Planning,
    pub fabric_versions: Option<HashSet<String>>, pub forge_versions: Option<HashSet<String>>,
    pub updates: Updates,
    pub upgrade: Upgrade,
    /// Launcheren ligger ikke i Start-menuen endnu.
    pub loose: bool,
    #[cfg(feature = "selftest")]
    pub auto_upgrade: bool,
    pub finder: Option<Finder>,
    /// Kopien fra før den seneste ændring af mods, og hvad der blev gjort.
    pub undo: Option<(String, String)>,
    pub advanced: bool,
    /// Valgte mods, og den, der sidst blev trykket på.
    pub marked: BTreeSet<String>,
    anchor: Option<String>,
    /// Kolonnen, de installerede mods er sorteret efter, og om det er omvendt.
    pub sort: (usize, bool),
    /// Hvad knappen nederst sidst betød, og siden hvornår.
    footer_was: Option<(String, Phase, bool, Instant)>,
    pub form: Tuning,
    pub versions: Vec<(String, bool)>,
    versions_error: String,
    pub welcome: Welcome,
    pub dialog: Option<Dialog>,
    blocks: HashMap<String, TextureHandle>,
    phases: HashMap<String, Phase>,
    #[cfg(feature = "selftest")]
    pub selftest: Option<crate::selftest::Script>,
    #[cfg(feature = "selftest")]
    pub mouse: std::collections::VecDeque<Event>,
    #[cfg(feature = "selftest")]
    pub shift: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext) -> Result<App, Box<dyn std::error::Error + Send + Sync>> {
        apply(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let eng = Engine::new(home(), Box::new(move || ctx.request_repaint()))?;
        let (tx, rx) = channel();
        let mut app = App {
            eng, ctx: cc.egui_ctx.clone(), tx, rx, selected: None, sort: (0, false), footer_was: None, tab: Tab::Overview, notice: String::new(), facts: None, mods: None, snaps: None, planning: Planning::None, fabric_versions: None, forge_versions: None, updates: Updates::None, upgrade: Upgrade::default(), loose: false, finder: None, undo: None, advanced: false, marked: BTreeSet::new(), anchor: None,
            form: Tuning::default(), versions: vec![], versions_error: String::new(), welcome: Welcome::default(), dialog: None, blocks: HashMap::new(), phases: HashMap::new(),
            #[cfg(feature = "selftest")]
            auto_upgrade: false,
            #[cfg(feature = "selftest")]
            selftest: None,
            #[cfg(feature = "selftest")]
            mouse: Default::default(),
            #[cfg(feature = "selftest")]
            shift: false,
        };
        let first = app.instances().first().map(|i| i.id.clone());
        match first { Some(id) => app.select(&id), None => app.open_welcome() }
        app.load_versions();
        if let Some(n) = app.eng.notice.clone() { app.notice = n; }
        if std::env::args().any(|a| a == startmenu::PLACED) { app.notice = "Stenhugger ligger nu i Start-menuen. Du kan slette den fil, du hentede.".into(); }
        app.loose = matches!((Place::of_user(), std::env::current_exe()), (Some(p), Ok(me)) if !p.done(&me));
        // Spørg kun én gang. Bagefter kan det gøres fra Overblik.
        let asked = home().join("spurgt-om-start-menu");
        if app.loose && !cfg!(feature = "selftest") && !asked.exists() && write_file(&asked, b"").is_ok() { app.dialog = Some(Dialog::StartMenu { busy: false, error: String::new() }); }
        // Går det galt, prøves der igen næste gang. Det er ikke noget, man skal forstyrres med.
        app.job(|e| e.check_update(), |a, r| if let Ok(Some(new)) = r { a.upgrade.ready = Some(new); });
        Ok(app)
    }

    fn job<T: Send + 'static>(&self, work: impl FnOnce(&Engine) -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        let (eng, tx, ctx) = (self.eng.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            // Går noget helt galt, skal brugeren have det at vide. Detaljerne ligger i fejl.log.
            let _ = tx.send(match catch_unwind(AssertUnwindSafe(|| work(&eng))) {
                Ok(r) => Box::new(move |a: &mut App| done(a, r)),
                Err(_) => Box::new(|a: &mut App| if let Some(id) = a.selected.clone() { a.eng.set_error(&id, Some("Noget gik galt i Stenhugger. Luk og åbn launcheren igen.".into())); }),
            });
            ctx.request_repaint();
        });
    }

    /// Nyligt brugte først.
    fn instances(&self) -> Vec<Instance> { let mut l = self.eng.state().instances.clone(); l.sort_by_key(|i| -i.used()); l }
    fn current(&self) -> Option<Instance> { self.eng.instance(self.selected.as_deref()?).ok() }
    fn is(&self, id: &str) -> bool { self.selected.as_deref() == Some(id) }
    fn status(&self, id: &str) -> Status { self.eng.state().status(id) }

    fn load_versions(&mut self) {
        self.job(|e| e.fabric_versions(), |a, r| if let Ok(v) = r { a.fabric_versions = Some(v); });
        self.job(|e| e.forge_versions(), |a, r| if let Ok(v) = r { a.forge_versions = Some(v); });
        self.job(|e| e.versions(), |a, r| match r {
            Ok(v) => { a.versions = v; a.versions_error.clear(); if a.welcome.mc.is_empty() { a.welcome.mc = a.newest(); } }
            Err(e) => a.versions_error = format!("Versionslisten kunne ikke hentes. {e}"),
        });
    }
    fn newest(&self) -> String { self.versions.iter().find(|v| v.1).map(|v| v.0.clone()).unwrap_or_default() }

    pub fn select(&mut self, id: &str) {
        self.welcome.open = false;
        if !self.is(id) { self.notice.clear(); self.planning = Planning::None; self.facts = None; self.mods = None; self.snaps = None; self.updates = Updates::None; self.finder = None; self.undo = None; self.marked.clear(); self.anchor = None; }
        self.selected = Some(id.into());
        self.fill_form();
        self.refresh();
    }

    fn fill_form(&mut self) {
        if let Some(i) = self.current() { self.form = tuning(&i); }
    }

    /// Henter tallene i toppanelet og den åbne fane. Svar til en instans, man har forladt, smides væk.
    pub fn refresh(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        let tab = self.tab;
        let me = id.clone();
        self.job(move |e| {
            let mods = (tab == Tab::Mods).then(|| e.mods(&id));
            let snaps = if tab == Tab::Backups { Some(e.backups(&id)?) } else { None };
            Ok::<_, String>((e.overview(&id)?, mods, snaps))
        }, move |a, r| {
            if !a.is(&me) { return; }
            match r {
                Ok((o, mods, snaps)) => {
                    a.facts = Some(o);
                    if mods.is_some() { a.mods = mods; }
                    if snaps.is_some() { a.snaps = snaps; }
                }
                Err(e) => a.eng.set_error(&me, Some(e)),
            }
        });
    }

    /// Mods-fanen begynder altid ved de installerede.
    pub fn show_tab(&mut self, t: Tab) { self.tab = t; self.finder = None; self.notice.clear(); self.refresh(); }

    /// Kører en ændring af den valgte instans og viser resultatet.
    fn act(&mut self, work: impl FnOnce(&Engine, &str) -> Res<String> + Send + 'static) { self.act_then(work, |a, text| a.notice = text); }

    fn act_then<T: Send + 'static>(&mut self, work: impl FnOnce(&Engine, &str) -> Res<T> + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        let Some(id) = self.selected.clone() else { return };
        self.notice.clear();
        self.eng.set_error(&id, None);
        let me = id.clone();
        self.job(move |e| work(e, &id), move |a, r| {
            if let Err(e) = &r { a.eng.set_error(&me, Some(e.clone())); }
            if !a.is(&me) { return; }
            // Forslag og fortryd gjaldt instansen, som den så ud før.
            a.undo = None;
            a.updates = Updates::None;
            a.marked.clear();
            if let Ok(v) = r { done(a, v); }
            if a.finder.is_some() { a.load_installed(); }
            a.planning = Planning::None;
            a.fill_form();
            a.refresh();
        });
    }

    /// Ændrer intet, så forslag og fortryd bliver stående.
    fn open_folder(&self, sub: &'static str) {
        let Some(id) = self.selected.clone() else { return };
        let me = id.clone();
        self.job(move |e| e.open_folder(&id, sub), move |a, r| if let Err(e) = r { a.eng.set_error(&me, Some(e)); });
    }

    fn logged_in(&self) -> bool { self.eng.state().account.is_some() }

    fn play(&mut self, repair: bool) {
        if !self.logged_in() { self.dialog = Some(Dialog::Login { code: None, busy: false, error: String::new() }); return; }
        let Some(id) = self.selected.clone() else { return };
        self.notice.clear();
        self.undo = None; // spillet skriver selv i config og indstillinger
        let me = id.clone();
        self.job(move |e| e.play(&id, repair), move |a, r| if let Err(e) = r { a.eng.set_error(&me, Some(e)) });
    }

    /// Efter et nedbrud: finder kopien fra før den seneste ændring og spørger, om den skal sættes tilbage.
    pub fn undo_last(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        let me = id.clone();
        self.job(move |e| e.before_last_change(&id), move |a, r| {
            if !a.is(&me) || a.dialog.is_some() { return; }
            match r {
                Ok(found) => match found {
                    Some(b) => a.dialog = Some(Dialog::Ask { what: Ask::Restore(b), check: false }),
                    None => a.eng.set_error(&me, Some("Der er ingen ændringer at fortryde. Prøv Reparér filer under Avanceret på Overblik.".into())),
                },
                Err(e) => a.eng.set_error(&me, Some(e)),
            }
        });
    }

    fn load_plan(&mut self, profile: &str) {
        let Some(id) = self.selected.clone() else { return };
        let (me, p) = (id.clone(), profile.to_string());
        self.planning = Planning::Loading(p.clone());
        self.eng.set_error(&id, None);
        self.job(move |e| e.plan(&id, &p), move |a, r| {
            let Planning::Loading(wanted) = &a.planning else { return };
            if !a.is(&me) { return; }
            match r {
                Ok((plan, _)) if plan.profile != *wanted => {} // et nyere valg er på vej
                Ok((plan, basis)) => { let picked = plan.changes.iter().filter(|c| c.chosen()).map(|c| c.id.clone()).collect(); a.show_plan(plan, basis, picked); }
                Err(e) => { a.planning = Planning::None; a.eng.set_error(&me, Some(e)); }
            }
        });
    }

    /// Et preset, man ikke har, viser først alt det, der bliver hentet.
    fn show_plan(&mut self, plan: Plan, basis: Settings, picked: HashSet<String>) {
        let new = self.current().is_some_and(|i| i.profile.as_deref() != Some(plan.profile.as_str()));
        let ask = new && self.tab == Tab::Perf && self.dialog.is_none() && !plan.fetches(|id| picked.contains(id)).is_empty();
        self.planning = Planning::Ready { plan, basis, picked };
        if ask { self.dialog = Some(Dialog::Preset); }
    }

    fn install_preset(&mut self, plan: Plan, basis: Settings, ids: Vec<String>) { self.act(move |e, id| e.apply_plan(id, &plan, &basis, &ids).map(|_| "Presettet er installeret. Du kan fjerne det igen her.".into())); }

    #[cfg(feature = "selftest")]
    pub fn selftest_plan(&mut self, p: &str) { self.load_plan(p); }
    #[cfg(feature = "selftest")]
    pub fn selftest_crash(&mut self) { self.job(|_| panic!("med vilje"), |_, _: ()| {}); }

    fn start_login(&mut self) {
        self.dialog = Some(Dialog::Login { code: None, busy: true, error: String::new() });
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        self.job(move |e| e.login(|code| {
            let _ = tx.send(Box::new(move |a: &mut App| if let Some(Dialog::Login { code: c, busy, .. }) = &mut a.dialog { *c = Some(code); *busy = false; }));
            ctx.request_repaint();
            let _ = open::that_detached("https://www.microsoft.com/link");
        }), |a, r| {
            if let Some(Dialog::Login { code, busy, error }) = &mut a.dialog {
                match r { Ok(true) => a.dialog = None, Ok(false) => {} Err(e) => { *code = None; *busy = false; *error = e; } }
            }
        });
    }

    pub fn to_start_menu(&mut self) {
        self.dialog = Some(Dialog::StartMenu { busy: true, error: String::new() });
        self.job(|e| {
            let me = std::env::current_exe().map_err(|e| e.to_string())?;
            let place = Place::of_user().ok_or("Start-menuen blev ikke fundet.")?;
            place.install(&me)?;
            // Er noget i gang, bliver denne kopi ved med at køre. Genvejen virker næste gang.
            if e.busy() { return Ok(false); }
            startmenu::start(&place.exe).map(|_| true)
        }, |a, r: Res<bool>| match r {
            Ok(true) => { a.dialog = None; a.ctx.send_viewport_cmd(ViewportCommand::Close); }
            Ok(false) => { a.dialog = None; a.loose = false; a.notice = "Stenhugger ligger nu i Start-menuen.".into(); }
            Err(error) => a.dialog = Some(Dialog::StartMenu { busy: false, error }),
        });
    }

    pub fn install_upgrade(&mut self) {
        let Some(r) = self.upgrade.ready.clone() else { return };
        self.upgrade.busy = true;
        self.upgrade.error.clear();
        self.upgrade.done.store(0, SeqCst);
        let (done, ctx) = (self.upgrade.done.clone(), self.ctx.clone());
        self.job(move |e| e.install_update(&r, &|n| { done.fetch_add(n, SeqCst); ctx.request_repaint(); }), |a, r| {
            a.upgrade.busy = false;
            match r { Ok(()) => a.ctx.send_viewport_cmd(ViewportCommand::Close), Err(e) => a.upgrade.error = e }
        });
    }

    /// "Version 0.9.1 er klar" over knappen til en ny instans. Vises kun, når der er en.
    fn upgrade_line(&mut self, ui: &mut Ui) {
        let Some(r) = &self.upgrade.ready else { return };
        let (free, busy) = (!self.eng.busy(), self.upgrade.busy);
        let done = (self.upgrade.done.load(SeqCst).max(0) as u64 * 100 / r.size).min(100);
        ui.add(Label::new(RichText::new(format!("Version {} er klar", r.version)).size(12.5).color(PATINA)).wrap());
        let text = if busy { format!("Henter... {done} %") } else { "Opdatér".into() };
        let b = sized_button(ui, &text, Look::Accent, free && !busy, SIZE, vec2(ui.available_width(), 0.0));
        if b.clicked() { self.install_upgrade(); }
        if !free && !busy { ui.add(Label::new(RichText::new("Luk spillet først.").size(12.5).color(DIM)).wrap()); }
        if !self.upgrade.error.is_empty() { ui.add(Label::new(RichText::new(format!("Opdateringen lykkedes ikke. {}", self.upgrade.error)).size(12.5).color(RED)).wrap()); }
        ui.add_space(4.0);
    }

    fn close_dialog(&mut self) {
        match self.dialog.take() {
            Some(Dialog::Login { .. }) => self.eng.cancel_login(),
            Some(Dialog::Preset) => self.planning = Planning::None,
            _ => {}
        }
    }

    /* ---------- Tegning ---------- */

    fn block(&mut self, id: &str) -> TextureId {
        let ctx = &self.ctx;
        self.blocks.entry(id.into()).or_insert_with(|| ctx.load_texture(id, block(id), TextureOptions::NEAREST)).id()
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        TopBottomPanel::bottom("konto").exact_height(64.0).frame(Frame::new().fill(PANEL)).show_separator_line(false).show_inside(ui, |ui| {
            let name = self.eng.state().account.as_ref().map(|a| a.name.clone());
            let (rect, r) = hit(ui, ui.available_size(), name.as_deref().unwrap_or("Ikke logget ind"), None);
            if r.hovered() { ui.painter().rect_filled(rect, 0.0, LIFT); }
            hline(ui, rect);
            let row = Rect::from_min_size(rect.min + vec2(14.0, 12.0), vec2(rect.width() - 28.0, 20.0));
            line(ui, row, name.as_deref().unwrap_or("Ikke logget ind"), font(SIZE), INK);
            line(ui, row.translate(vec2(0.0, 19.0)), if name.is_some() { "Microsoft-konto" } else { "Log ind for at spille" }, font(12.5), DIM);
            if r.clicked() { self.dialog = Some(Dialog::Login { code: None, busy: false, error: String::new() }); }
        });
        TopBottomPanel::bottom("ny").frame(Frame::new().fill(PANEL).inner_margin(Margin::symmetric(14, 12))).show_separator_line(false).show_inside(ui, |ui| {
            self.upgrade_line(ui);
            if sized_button(ui, "Ny instans", Look::Plain, true, SIZE, vec2(ui.available_width(), 0.0)).clicked() { self.open_welcome(); }
        });
        CentralPanel::default().frame(Frame::new().fill(PANEL)).show_inside(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(14.0);
            ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 0.0; ui.add_space(14.0); ui.label(bold("~/").color(PATINA)); ui.label(bold("stenhugger").color(INK)); });
            ui.add_space(8.0);
            let (liked, rest): (Vec<_>, Vec<_>) = self.instances().into_iter().partition(|i| i.favorite);
            // Favoritterne står fast øverst, mens resten af listen ruller. Er der mange, ruller de for sig selv.
            if !liked.is_empty() {
                side_title(ui, "Favoritter");
                ScrollArea::vertical().id_salt("favoritter").auto_shrink([false, true]).max_height(if rest.is_empty() { f32::INFINITY } else { (ui.available_height() * 0.55).max(96.0) }).show(ui, |ui| for i in &liked { self.instance_row(ui, i); });
                if !rest.is_empty() { side_title(ui, "Andre"); }
            }
            ScrollArea::vertical().id_salt("instanser").auto_shrink(false).show(ui, |ui| for i in &rest { self.instance_row(ui, i); });
        });
    }

    fn toggle_favorite(&self, i: &Instance) { if let Err(e) = self.eng.set_favorite(&i.id, !i.favorite) { self.eng.set_error(&i.id, Some(e)); } }

    fn instance_menu(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        ui.set_min_width(190.0);
        if ui.button(if i.favorite { "Fjern fra favoritter" } else { "Gør til favorit" }).clicked() { ui.close_menu(); self.toggle_favorite(i); }
        if ui.add_enabled(idle, Button::new("Omdøb...")).on_disabled_hover_text("Vent, til instansen er færdig, eller luk spillet").clicked() {
            ui.close_menu();
            self.select(&i.id);
            if self.is(&i.id) { self.dialog = Some(Dialog::Rename { name: i.name.clone(), error: String::new(), focus: true }); }
        }
        if ui.add_enabled(idle, Button::new(RichText::new("Slet instans...").color(RED))).on_disabled_hover_text("Vent, til instansen er færdig, eller luk spillet").clicked() {
            ui.close_menu();
            self.select(&i.id);
            // Dialogen sletter den valgte instans, så det skal være den her.
            if self.is(&i.id) { self.dialog = Some(Dialog::Ask { what: Ask::Delete, check: false }); }
        }
    }

    fn instance_row(&mut self, ui: &mut Ui, i: &Instance) {
        let s = self.status(&i.id);
        let on = !self.welcome.open && self.is(&i.id);
        let (rect, r) = hit(ui, vec2(ui.available_width(), 48.0), &i.name, Some(on));
        if on || r.contains_pointer() { ui.painter().rect_filled(rect, 0.0, LIFT); }
        if on { ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), 0.0, COPPER); }
        let pic = Rect::from_min_size(pos2(rect.left() + 14.0, rect.center().y - 13.5), vec2(27.0, 27.0));
        ui.painter().image(self.block(&i.id), pic, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let row = Rect::from_min_max(pos2(pic.right() + 10.0, rect.top() + 6.0), pos2(rect.right() - 12.0, rect.top() + 25.0));
        line(ui, row, &i.name, bold_font(SIZE), INK);
        let sub = match s.phase { Phase::Running => "Kører".into(), Phase::Installing => "Henter filer".into(), Phase::Working => "Arbejder".into(), Phase::Idle => describe(i) };
        line(ui, row.translate(vec2(0.0, 17.0)), &sub, font(12.5), if s.phase == Phase::Idle { DIM } else { PATINA });
        r.context_menu(|ui| self.instance_menu(ui, i, s.phase == Phase::Idle));
        if r.clicked() { self.select(&i.id); }
    }

    /// Bjælken nederst: hvad der sker lige nu, og knappen, der starter eller stopper det.
    fn footer(&mut self, ui: &mut Ui, i: &Instance, s: &Status) {
        let rect = ui.max_rect();
        hline(ui, rect);
        let (text, look) = match s.phase { Phase::Idle => (if self.logged_in() { "Spil" } else { "Log ind" }, Look::Primary), Phase::Installing => ("Annullér", Look::Plain), Phase::Running if s.closing => ("Tving luk", Look::Danger), Phase::Running => ("Stop", Look::Plain), Phase::Working => ("Vent", Look::Plain) };
        let size = vec2(136.0, 42.0);
        let spot = Rect::from_min_size(pos2(rect.right() - 24.0 - size.x, rect.center().y - size.y / 2.0), size);
        let r = ui.allocate_new_ui(UiBuilder::new().max_rect(spot), |ui| sized_button(ui, text, look, s.phase != Phase::Working, 17.0, size)).inner;
        // Skifter knappen betydning, gælder et tryk først lidt efter. Ellers ville et dobbeltklik på Spil også annullere.
        if self.footer_was.as_ref().is_none_or(|w| w.0 != i.id) { self.footer_was = Some((i.id.clone(), s.phase, s.closing, Instant::now() - Duration::from_secs(1))); }
        if let Some(w) = self.footer_was.as_mut().filter(|w| (w.1, w.2) != (s.phase, s.closing)) { (w.1, w.2, w.3) = (s.phase, s.closing, Instant::now()); }
        if r.clicked() && self.footer_was.as_ref().is_some_and(|w| w.3.elapsed() >= Duration::from_secs(1)) {
            match s.phase {
                Phase::Idle => self.play(false),
                Phase::Running => self.dialog = Some(Dialog::Ask { what: Ask::Stop(s.closing), check: false }),
                _ => self.eng.stop(&i.id, false),
            }
        }

        let step = match s.phase {
            _ if !s.label.is_empty() => s.label.clone(),
            Phase::Running => format!("Spillet kører{}", s.used_mb.map(|m| format!(" og bruger {}", gb(m))).unwrap_or_default()),
            _ if self.logged_in() => "Klar til at spille".into(),
            _ => "Log ind for at spille".into(),
        };
        let left = Rect::from_min_max(rect.min + vec2(24.0, 0.0), pos2(spot.left() - 24.0, rect.bottom()));
        if s.total == 0 { line(ui, left, &step, font(SIZE), if s.phase == Phase::Idle { DIM } else { INK }); return; }
        let amount = if s.files { format!("{} af {} filer", s.done, s.total) } else { format!("{} af {}", mb(s.done), mb(s.total)) };
        let top = Rect::from_min_size(left.min + vec2(0.0, 12.0), vec2(left.width(), 20.0));
        let w = line(ui, top, &step, font(SIZE), INK);
        line(ui, Rect::from_min_max(top.min + vec2(w + 16.0, 0.0), top.max), &amount, font(13.0), DIM);
        let letter = ui.fonts(|f| f.glyph_width(&font(SIZE), '#')).max(1.0);
        line(ui, top.translate(vec2(0.0, 20.0)), &meter(s.done as f64 / s.total as f64, ((left.width() / letter) as usize).saturating_sub(3).clamp(8, 64)), font(SIZE), PATINA);
    }

    /// Én linje med det vigtigste. Resten står på Overblik.
    fn header(&mut self, ui: &mut Ui, i: &Instance) {
        let rect = ui.max_rect();
        let pic = Rect::from_min_size(pos2(rect.left() + 24.0, rect.center().y - 16.0), vec2(32.0, 32.0));
        ui.painter().image(self.block(&i.id), pic, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let about = format!("{} · {}", describe(i), gb(i.memory_mb));
        let wide = ui.fonts(|f| f.layout_no_wrap(about.clone(), font(SIZE), DIM).size().x);
        let row = Rect::from_min_max(pos2(pic.right() + 14.0, rect.top()), pos2(rect.right() - 24.0, rect.bottom()));
        line(ui, Rect::from_min_max(pos2(row.right() - wide - 1.0, row.top()), row.max + vec2(4.0, 0.0)), &about, font(SIZE), DIM);
        let free = row.width() - wide - 24.0;
        let w = line(ui, Rect::from_min_size(row.min, vec2(free, row.height())), &i.name, bold_font(18.0), INK);
        if free - w > 110.0 { line(ui, Rect::from_min_size(row.min + vec2(w, 0.0), vec2(free - w, row.height())), "@stenhugger", bold_font(18.0), PATINA); }
    }

    fn facts_table(&mut self, ui: &mut Ui, i: &Instance) {
        let hw = self.eng.hardware_now();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 24.0;
            if ui.available_width() > 640.0 { ui.image((self.block(&i.id), vec2(144.0, 144.0))); }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let f = self.facts.as_ref();
                let more = |o: &Overview| if o.off > 0 { format!("{} ({} slået fra)", o.mods, o.off) } else { o.mods.to_string() };
                let bar = hw.as_ref().map(|h| meter(i.memory_mb as f64 / h.ram_mb.max(1) as f64, 16) + " ").unwrap_or_default();
                for (k, v, to) in [
                    ("Minecraft", i.mc.clone(), None),
                    ("Loader", if i.kind() != Loader::None { format!("{} {}", i.kind().name(), i.loader_version.as_deref().unwrap_or("").split('-').next().unwrap_or("")) } else { "ingen".into() }, None),
                    ("Mods", f.map_or("...".into(), more), Some(Tab::Mods)),
                    ("Java", f.map_or("...".into(), |o| o.java.clone()), None),
                    ("Hukommelse", format!("{bar}op til {}", gb(i.memory_mb)), Some(Tab::Perf)),
                    ("Preset", preset(i).unwrap_or("intet").into(), Some(Tab::Perf)),
                ] {
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.5), if to.is_some() { Sense::click() } else { Sense::hover() });
                    line(ui, rect, k, bold_font(SIZE), PATINA);
                    let w = line(ui, Rect::from_min_max(rect.min + vec2(96.0, 0.0), rect.max), &v, font(SIZE), INK);
                    r.widget_info(|| WidgetInfo::labeled(if to.is_some() { WidgetType::Button } else { WidgetType::Label }, true, format!("{k}: {v}")));
                    // Det, der kan ændres, fører hen til siden, hvor man gør det.
                    let Some(to) = to else { continue };
                    focus_ring(ui, &r);
                    line(ui, Rect::from_min_max(rect.min + vec2(96.0 + w + 10.0, 0.0), rect.max), "→", font(SIZE), if r.hovered() { COPPER } else { DIM });
                    if r.on_hover_cursor(CursorIcon::PointingHand).clicked() { self.show_tab(to); }
                }
            });
        });
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, PANEL);
        hline(ui, rect);
        hline(ui, rect.translate(vec2(0.0, rect.height() - 1.0)));
        let gap = if rect.width() > 720.0 { 13.0 } else { 8.0 };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(if rect.width() > 720.0 { 24.0 } else { 12.0 });
            for (n, (tab, name)) in TABS.iter().enumerate() {
                let (num, on) = (format!("{}:", n + 1), *tab == self.tab);
                let size = |t: &str| ui.fonts(|f| f.layout_no_wrap(t.into(), font(SIZE), INK).size().x);
                let (a, b) = (size(&num), size(name));
                let (r, res) = hit(ui, vec2(a + b + gap * 2.0, rect.height()), name, Some(on));
                if on { ui.painter().rect_filled(r, 0.0, COPPER); } else if res.hovered() { ui.painter().rect_filled(r, 0.0, LIFT); }
                line(ui, r.translate(vec2(gap, 0.0)), &num, font(SIZE), if on { ON_COPPER } else { DIM });
                line(ui, r.translate(vec2(gap + a, 0.0)), name, font(SIZE), if on { ON_COPPER } else { INK });
                if res.on_hover_text(format!("Ctrl+{}", n + 1)).clicked() { self.show_tab(*tab); }
            }
        });
    }

    fn overview(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        self.facts_table(ui, i);
        self.manage(ui, i, idle);
        let facts = self.facts.clone().unwrap_or_default();
        if !facts.warnings.is_empty() {
            ui.add_space(16.0);
            heading(ui, "Værd at rette", INK);
            for text in &facts.warnings { ui.horizontal_wrapped(|ui| { ui.spacing_mut().interact_size.y = 18.0; ui.label(bold("[ !! ]").color(AMBER)); ui.label(RichText::new(text).color(INK)); }); }
        }
        ui.add_space(24.0);
        ui.add(Label::new(RichText::new(DISCLAIMER).size(12.5).color(DIM)).wrap());
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Stenhugger {VERSION}")).size(12.5).color(DIM));
            if ui.link(RichText::new("Licenser").size(12.5)).clicked() { show_licenses(); }
            if self.loose && ui.link(RichText::new("Læg i Start-menuen").size(12.5)).clicked() { self.dialog = Some(Dialog::StartMenu { busy: false, error: String::new() }); }
        });
    }

    fn mods_tab(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        self.mods_nav(ui);
        if self.finder.is_some() { self.find_page(ui, i, idle); return; }
        let sorted = self.mods.clone().map(|mut l| {
            match self.sort.0 { 1 => l.sort_by_key(|m| m.version.to_lowercase()), 2 => l.sort_by_key(|m| m.added), 3 => l.sort_by_key(|m| m.size), _ => {} }
            if self.sort.1 { l.reverse(); }
            l
        });
        let names: Vec<String> = sorted.iter().flatten().map(|m| m.file.clone()).collect();
        self.marked.retain(|f| names.contains(f));
        if !self.marked.is_empty() { self.marked_bar(ui, &names, idle); } else { self.mods_bar(ui, idle); }
        self.undo_line(ui, idle);
        self.updates_list(ui, i, idle);
        let Some(mods) = sorted else { hint(ui, "Læser..."); return };
        if let Some(why) = self.no_fabric(i) { hint(ui, &why); }
        else if i.kind() == Loader::None { hint(ui, "Instansen kører uden mod-loader, så mods bliver ikke indlæst. Installér en under \"Find mods\", så skifter den til Fabric."); }
        else if mods.is_empty() {
            hint(ui, if i.fabric() { "Ingen mods endnu. Et preset giver dig en færdig pakke, eller du kan vælge dem selv." } else { "Ingen mods endnu." });
            ui.horizontal(|ui| {
                if i.fabric() && button(ui, "Vælg et preset", Look::Accent, true).clicked() { self.show_tab(Tab::Perf); }
                if button(ui, "Find mods", if i.fabric() { Look::Plain } else { Look::Accent }, true).clicked() { self.undo = None; self.open_finder(Shelf::Mods); }
            });
        }
        if mods.is_empty() { return; }
        ui.spacing_mut().item_spacing.y = 0.0;
        self.mods_head(ui);
        for m in &mods {
            row(ui, 34.0, |ui, rect| {
                let marked = self.marked.contains(&m.file);
                let r = ui.interact(rect, Id::new(("mod", &m.file)), Sense::click());
                r.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, marked, format!("Vælg {}", m.name)));
                if marked { ui.painter().rect_filled(rect, 0.0, CHOSEN); ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), 0.0, COPPER); hline(ui, rect); }
                focus_ring(ui, &r);
                if r.clicked() { r.surrender_focus(); let range = ui.input(|i| i.modifiers.shift); self.mark(&m.file, &names, range); }
                let mut on = m.enabled;
                if check(ui, &mut on, &format!("{} slået til", m.name), idle) { let f = m.file.clone(); self.act(move |e, id| e.toggle_mod(id, &f, on).map(|_| String::new())); }
                let [name, version, added, size] = columns(rect);
                let at = name.with_max_x(name.right() - INFO);
                let w = line(ui, at, &m.name, bold_font(SIZE), if m.enabled { INK } else { DIM });
                if !m.enabled { ui.painter().hline(at.left()..=at.left() + w, at.center().y, Stroke::new(1.0_f32, DIM)); }
                if info(ui, at, w, &m.name) { self.open_mod(&m.file, &m.name); }
                line(ui, version, if m.version.is_empty() { "ukendt" } else { &m.version }, font(13.0), DIM);
                line(ui, added, &date(m.added), font(13.0), DIM);
                ui.painter().text(size.right_center(), Align2::RIGHT_CENTER, crate::theme::size(m.size), font(13.0), INK);
                r.context_menu(|ui| {
                    ui.set_min_width(180.0);
                    if ui.add_enabled(idle, Button::new(if m.enabled { "Slå fra" } else { "Slå til" })).clicked() { ui.close_menu(); let (f, on) = (m.file.clone(), !m.enabled); self.act(move |e, id| e.toggle_mod(id, &f, on).map(|_| String::new())); }
                    if ui.button("Åbn på Modrinth").clicked() { ui.close_menu(); self.open_mod(&m.file, &m.name); }
                    if ui.add_enabled(idle, Button::new(RichText::new("Fjern").color(RED))).clicked() { ui.close_menu(); self.remove_mods(vec![m.file.clone()]); }
                });
            });
        }
    }

    /// Fanerne øverst på Mods: det, man har, og det, man kan hente.
    fn mods_nav(&mut self, ui: &mut Ui) {
        let open = self.finder.as_ref().map(|f| f.shelf);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let look = |on| if on { Look::Accent } else { Look::Plain };
            if button(ui, "Installerede mods", look(open.is_none()), true).clicked() && open.is_some() { self.finder = None; self.refresh(); }
            for s in SHELVES {
                let on = open == Some(s);
                if button(ui, if s == Shelf::Mods { "Find mods" } else { s.name() }, look(on), true).clicked() && !on { self.undo = None; self.open_finder(s); }
            }
        });
    }

    /// Tabellens overskrifter. Et tryk sorterer, og et til vender rækkefølgen.
    fn mods_head(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        for (n, (at, name)) in columns(rect).into_iter().zip(["Navn", "Version", "Installeret", "Størrelse"]).enumerate() {
            let r = ui.interact(at, Id::new(("kolonne", n)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, format!("Sortér efter {}", name.to_lowercase())));
            focus_ring(ui, &r);
            // Nyeste og største først.
            if r.clicked() { self.sort = (n, if self.sort.0 == n { !self.sort.1 } else { n > 1 }); }
            let on = self.sort.0 == n;
            let text = if on { format!("{name} {}", if self.sort.1 { "↓" } else { "↑" }) } else { name.into() };
            let (spot, align) = if n == 3 { (at.right_center(), Align2::RIGHT_CENTER) } else { (at.left_center(), Align2::LEFT_CENTER) };
            ui.painter().text(spot, align, text, font(12.5), if on || r.hovered() { INK } else { DIM });
        }
    }

    /// Åbner Modrinths side om en installeret mod.
    fn open_mod(&mut self, file: &str, name: &str) {
        let Some(id) = self.selected.clone() else { return };
        let (me, file, name) = (id.clone(), file.to_string(), name.to_string());
        self.job(move |e| e.mod_page(&id, &file), move |a, r| match r {
            Ok(Some(url)) => browse(&url),
            Ok(None) => if a.is(&me) { a.notice = format!("{name} findes ikke på Modrinth."); },
            Err(e) => a.eng.set_error(&me, Some(e)),
        });
    }

    fn mods_bar(&mut self, ui: &mut Ui, idle: bool) {
        let mut from_pc = false;
        ui.horizontal_wrapped(|ui| {
            let checking = matches!(self.updates, Updates::Checking);
            if button(ui, if checking { "Søger..." } else { "Opdateringer" }, Look::Plain, idle && !checking).clicked() { self.check_updates(); }
            ui.menu_button("Mere", |ui| {
                ui.set_min_width(180.0);
                if ui.add_enabled(idle, Button::new("Tilføj fil fra pc'en")).clicked() { ui.close_menu(); from_pc = true; }
                if ui.button("Åbn mappe").clicked() { ui.close_menu(); self.open_folder("mods"); }
            }).response.on_hover_cursor(CursorIcon::PointingHand);
            if let Some(l) = self.mods.as_ref().filter(|l| !l.is_empty()) {
                let total = crate::theme::size(l.iter().map(|m| m.size).sum());
                ui.label(dim(format!("{} fylder {total}.", if l.len() == 1 { "1 mod".into() } else { format!("{} mods", l.len()) }))).on_hover_text("Tryk på mods for at vælge dem, eller højreklik på en.");
            }
            if from_pc {
                self.act(|e, id| {
                    let files = rfd::FileDialog::new().set_title("Tilføj mods").add_filter("Mods", &["jar"]).pick_files().unwrap_or_default();
                    if files.is_empty() { Ok(String::new()) } else { e.add_mods(id, &files).map(|_| String::new()) }
                });
            }
        });
    }

    /// Står på knappernes plads, så listen ikke hopper, når man vælger den første.
    fn marked_bar(&mut self, ui: &mut Ui, all: &[String], idle: bool) {
        let n = self.marked.len();
        let mut remove = false;
        ui.horizontal_wrapped(|ui| {
            remove = button(ui, &if n == 1 { "Fjern 1 mod".into() } else { format!("Fjern {n} mods") }, Look::Danger, idle).clicked();
            if n < all.len() && button(ui, "Vælg alle", Look::Plain, true).clicked() { self.marked = all.iter().cloned().collect(); }
            if button(ui, "Ryd valg", Look::Plain, true).clicked() { self.marked.clear(); }
        });
        // Kun når tastaturet ikke er i brug et andet sted.
        if self.dialog.is_none() && ui.memory(|m| m.focused().is_none()) {
            if ui.input(|i| i.key_pressed(Key::Escape)) { self.marked.clear(); }
            remove |= idle && ui.input(|i| i.key_pressed(Key::Delete));
        }
        if remove && !self.marked.is_empty() { let files = self.marked.iter().cloned().collect(); self.remove_mods(files); }
    }

    fn remove_mods(&mut self, files: Vec<String>) {
        let name = self.mods.iter().flatten().find(|m| files.len() == 1 && m.file == files[0]).map(|m| m.name.clone());
        let text = name.map_or(format!("{} mods er fjernet.", files.len()), |n| format!("{n} er fjernet."));
        self.act_then(move |e, id| e.remove_mods(id, &files), move |a, snap| a.undo = Some((snap, text)));
    }

    /// Et tryk vælger eller fravælger. Med Shift følger alle imellem med.
    fn mark(&mut self, file: &str, all: &[String], range: bool) {
        let at = |f: &str| all.iter().position(|x| x == f);
        match (range, self.anchor.as_deref().and_then(at), at(file)) {
            (true, Some(a), Some(b)) => self.marked.extend(all[a.min(b)..=a.max(b)].iter().cloned()),
            _ => if !self.marked.remove(file) { self.marked.insert(file.into()); },
        }
        self.anchor = Some(file.into());
    }

    /// "Zoomify er installeret. [Fortryd]", indtil man laver noget andet ved instansen.
    fn undo_line(&mut self, ui: &mut Ui, idle: bool) {
        let Some((snap, text)) = self.undo.clone() else { return };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(text).color(PATINA));
            if button(ui, "Fortryd", Look::Plain, idle).clicked() { self.act(move |e, id| e.restore_backup(id, &snap, false).map(|_| "Ændringen er fortrudt.".into())); }
        });
    }

    fn updates_list(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        let mut go = false;
        let mut hide = false;
        if let Updates::Ready { check: c, picked, .. } = &mut self.updates {
            heading(ui, "Opdateringer", INK);
            if c.updates.is_empty() { hint(ui, "Der er ingen nyere udgaver at hente."); }
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for u in &c.updates {
                    let mut on = picked.contains(&u.project);
                    if choice(ui, &mut on, &u.project, &u.name, &format!("{} → {}", u.from, u.to), &u.about, idle) { if on { picked.insert(u.project.clone()); } else { picked.remove(&u.project); } }
                }
            });
            if !c.missing.is_empty() { hint(ui, &format!("Findes ikke til Minecraft {}: {}.", i.mc, c.missing.join(", "))); }
            if !c.unknown.is_empty() { hint(ui, &format!("Ikke fundet på Modrinth, så dem holder du selv øje med: {}.", c.unknown.join(", "))); }
            ui.horizontal(|ui| {
                if !c.updates.is_empty() { go = button(ui, &format!("Opdatér {} valgte", picked.len()), Look::Accent, idle && !picked.is_empty()).clicked(); }
                hide = button(ui, "Skjul", Look::Plain, true).clicked();
            });
            if !c.updates.is_empty() { hint(ui, "Launcheren tager en kopi først, så du kan fortryde."); }
            ui.add_space(8.0);
        }
        if hide { self.updates = Updates::None; }
        if go {
            if let Updates::Ready { check, basis, picked } = std::mem::take(&mut self.updates) {
                let chosen: Vec<_> = check.updates.into_iter().filter(|u| picked.contains(&u.project)).collect();
                let text = if chosen.len() == 1 { format!("{} er opdateret.", chosen[0].name) } else { format!("{} mods er opdateret.", chosen.len()) };
                self.act_then(move |e, id| e.apply_updates(id, &chosen, &basis), move |a, snap| a.undo = Some((snap, text)));
            }
        }
    }

    fn check_updates(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        self.updates = Updates::Checking;
        self.notice.clear();
        self.eng.set_error(&id, None);
        let me = id.clone();
        self.job(move |e| e.check_updates(&id), move |a, r| {
            if !a.is(&me) || !matches!(a.updates, Updates::Checking) { return; }
            a.updates = match r {
                Ok((check, basis)) => { let picked = check.updates.iter().map(|u| u.project.clone()).collect(); Updates::Ready { check, basis, picked } }
                Err(e) => { a.eng.set_error(&me, Some(e)); Updates::None }
            };
        });
    }

    /* ---------- Find mods ---------- */

    pub fn open_finder(&mut self, shelf: Shelf) {
        self.finder = Some(Finder { shelf, focus: true, ..Default::default() });
        self.load_installed();
        self.search(false);
    }

    fn load_installed(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        if let Some(shelf) = self.finder.as_ref().map(|f| f.shelf).filter(|s| *s != Shelf::Mods) {
            let (id, me) = (id.clone(), id.clone());
            self.job(move |e| e.packs(&id, shelf), move |a, l| if a.is(&me) { if let Some(f) = a.finder.as_mut().filter(|f| f.shelf == shelf) { f.packs = l; } });
        }
        let me = id.clone();
        self.job(move |e| e.installed(&id), move |a, r| if a.is(&me) { if let (Some(f), Ok(l)) = (&mut a.finder, r) { f.installed = l; } });
    }

    /// `more` henter næste side; ellers begynder søgningen forfra.
    pub fn search(&mut self, more: bool) {
        let (Some(id), Some(f)) = (self.selected.clone(), &mut self.finder) else { return };
        let (shelf, client) = (f.shelf, f.client);
        let (seq, query, offset, searched) = f.begin(more);
        self.job(move |e| e.find(&id, &query, shelf, client, offset), move |a, r| {
            // Et svar på en søgning, der siden er ændret, bruges ikke.
            if let Some(f) = a.finder.as_mut().filter(|f| f.seq == seq) { f.answer(r, offset, searched); }
        });
    }

    pub fn ask_add(&mut self, hit: Hit) {
        let (Some(id), Some(f)) = (self.selected.clone(), &mut self.finder) else { return };
        f.preparing = Some(hit.project.clone());
        f.error.clear();
        let (me, shelf, project) = (id.clone(), f.shelf, hit.project.clone());
        self.job(move |e| e.prepare_add(&id, &hit, shelf), move |a, r| {
            if !a.is(&me) { return; }
            let Some(f) = a.finder.as_mut().filter(|f| f.preparing.as_ref() == Some(&project)) else { return };
            f.preparing = None;
            match r { Ok((plan, basis)) => if a.dialog.is_none() { a.dialog = Some(Dialog::Add { plan, basis }); }, Err(e) => f.error = e }
        });
    }

    fn find_page(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        let (mut again, mut more, mut add, mut remove) = (false, false, None, None);
        self.undo_line(ui, idle);
        let blocked = self.no_fabric(i);
        let Some(f) = &mut self.finder else { return };
        if let Some(why) = blocked.filter(|_| f.shelf == Shelf::Mods) { hint(ui, &why); return; }
        if !f.packs.is_empty() {
            heading(ui, "Installeret", INK);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for p in &f.packs {
                    row(ui, 40.0, |ui, rect| {
                        line(ui, Rect::from_min_max(rect.min + vec2(6.0, 0.0), pos2(rect.right() - 200.0, rect.bottom())), &p.name, bold_font(SIZE), INK);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.push_id(&p.file, |ui| if button(ui, "Fjern", Look::Plain, idle).clicked() { remove = Some(p.clone()); });
                            ui.add_space(8.0);
                            ui.label(RichText::new(crate::theme::size(p.size)).size(13.0).color(DIM));
                        });
                    });
                }
            });
            ui.add_space(12.0);
            heading(ui, if f.shelf == Shelf::Shaders { "Find shaders" } else { "Find ressourcepakker" }, INK);
        }
        let shelf = f.shelf;
        let what = if f.shelf == Shelf::Mods && f.client { "klient-mods".into() } else { f.shelf.name().to_lowercase() };
        let r = ui.horizontal(|ui| {
            let filter = if f.shelf == Shelf::Mods { 176.0 } else { 0.0 };
            let r = ui.add(TextEdit::singleline(&mut f.query).desired_width(ui.available_width() - filter).hint_text(format!("Søg efter {what} til Minecraft {}", i.mc)).margin(Margin::symmetric(8, 6)).text_color(INK));
            if f.shelf == Shelf::Mods {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (client, name, about) in [(false, "Alle", "Alle mods, der virker i spillet"), (true, "Kun klient", "Kører kun hos dig. Serveren skal ikke have dem")] {
                    if button(ui, name, if client == f.client { Look::Accent } else { Look::Plain }, true).on_hover_text(about).clicked() && client != f.client { f.client = client; f.hits.clear(); f.total = None; again = true; }
                }
            }
            r
        }).inner;
        if std::mem::take(&mut f.focus) { r.request_focus(); }
        again |= f.typing(ui, &r);
        if !f.error.is_empty() { ui.add(Label::new(RichText::new(f.error.as_str()).color(RED)).wrap()); }
        match f.total {
            _ if f.busy && f.hits.is_empty() => hint(ui, "Søger..."),
            Some((0, _)) => hint(ui, &format!("Ingen {what} passer til søgningen og Minecraft {}.", i.mc)),
            Some((1, true)) => hint(ui, "1 resultat."),
            Some((n, true)) => hint(ui, &format!("{} {what} passer til søgningen.", count(n))),
            Some((n, false)) => hint(ui, &format!("{} {what} at vælge imellem til Minecraft {}. De mest hentede står øverst.", count(n), i.mc)),
            None => {}
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for h in &f.hits {
            row(ui, 56.0, |ui, rect| {
                let text = Rect::from_min_max(rect.min + vec2(6.0, 8.0), pos2(rect.right() - 128.0, rect.top() + 28.0));
                let w = hit_text(ui, text, h);
                if info(ui, text, w, &h.title) { open_page(&h.project); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if f.installed.contains(&h.project) { ui.label(RichText::new("Installeret").color(PATINA)).on_hover_text("Ligger allerede i instansen"); }
                    else if f.preparing.as_ref() == Some(&h.project) { ui.label(dim("Ser efter...")); }
                    else { ui.push_id(&h.project, |ui| if button(ui, "Download", Look::Plain, idle && f.preparing.is_none()).on_hover_text(format!("Se, hvad {} trækker med sig", h.title)).clicked() { add = Some(h.clone()); }); }
                });
            });
        }
        if f.more && !f.hits.is_empty() { ui.add_space(10.0); more = button(ui, if f.busy { "Henter..." } else { "Vis flere" }, Look::Plain, !f.busy).clicked(); }
        if again || more { self.search(more && !again); }
        if let Some(h) = add { self.ask_add(h); }
        if let Some(p) = remove { self.act_then(move |e, id| e.remove_pack(id, shelf, &p.file).map(|snap| (snap, p.name)), |a, (snap, name)| a.undo = Some((snap, format!("{name} er fjernet.")))); }
    }

    /// Hvorfor en instans uden mod-loader ikke kan få mods. Fabric findes ikke til de gamle versioner.
    fn no_fabric(&self, i: &Instance) -> Option<String> {
        if i.kind() != Loader::None || self.fabric_versions.as_ref()?.contains(&i.mc) { return None; }
        let forge = self.forge_versions.as_ref().is_some_and(|v| v.contains(&i.mc));
        Some(format!("Fabric findes ikke til Minecraft {}.{}", i.mc, if forge { " Vil du bruge mods, så opret en ny instans med Forge." } else { "" }))
    }

    fn perf_tab(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        if let Some(why) = self.no_fabric(i) { hint(ui, &format!("Presets kræver Fabric. {why}")); return self.memory(ui, i, idle); }
        if i.kind() == Loader::Forge { hint(ui, "Presets er lavet til Fabric. Til denne instans finder du selv mods under Mods."); return self.memory(ui, i, idle); }
        let open = match &self.planning { Planning::Loading(p) => Some(p.clone()), Planning::Ready { plan, .. } => Some(plan.profile.clone()), Planning::None => None };
        let active = i.profile.as_deref().filter(|_| preset(i).is_some());
        let columns = 2;
        let width = (ui.available_width() - 8.0 * (columns - 1) as f32) / columns as f32;
        // "Intet preset" står først, så der altid er en vej ud.
        let cards: Vec<(Option<&'static str>, &str, &str)> = [(None, "Intet preset", "Du bestemmer selv det hele.")].into_iter().chain(PROFILES.iter().map(|p| (Some(p.id), p.name, p.about))).collect();
        let mut pick = None;
        for part in cards.chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (id, name, about) in part {
                    let title = if id.is_some() && *id == active { format!("{name} (installeret)") } else { name.to_string() };
                    if card(ui, vec2(width, 58.0), *id == active, open.is_some() && *id == open.as_deref(), *id == Some("founder"), &title, about, true).clicked() { pick = Some(*id); }
                }
                if part.len() < columns { chart(ui, vec2(width, 58.0)); }
            });
        }
        match pick {
            // Et tryk mere på det åbne lukker det igen.
            Some(Some(p)) if open.as_deref() == Some(p) => self.planning = Planning::None,
            Some(Some(p)) => self.load_plan(p),
            Some(None) => { self.planning = Planning::None; if active.is_some() && idle { self.dialog = Some(Dialog::Ask { what: Ask::PresetOff, check: false }); } }
            None => {}
        }
        ui.add_space(4.0);
        let (mut go, mut shut) = (None, false);
        match &mut self.planning {
            Planning::None => match preset(i) {
                Some(name) => { ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{name} er installeret.")).color(PATINA));
                    if button(ui, "Fjern", Look::Plain, idle).clicked() { self.dialog = Some(Dialog::Ask { what: Ask::PresetOff, check: false }); }
                }); }
                None => hint(ui, "Tryk på et preset for at se, hvad der er i det. Intet ændres, før du siger til."),
            },
            Planning::Loading(_) => hint(ui, "Ser, hvad der er i presettet..."),
            Planning::Ready { plan, basis, picked } => {
                let title = optimize::profile(&plan.profile).map_or("Presettet", |p| p.name);
                if active != Some(plan.profile.as_str()) { ui.label(bold(format!("{title} er ikke installeret endnu.")).color(AMBER)); }
                let fetches = plan.fetches(|id| picked.contains(id));
                let helpers: Vec<&str> = fetches.iter().filter(|f| f.helper).map(|f| f.title).collect();
                // Øverst, så man ikke skal forbi hele listen for at sige ja.
                ui.horizontal(|ui| {
                    let n = picked.len();
                    let new = active != Some(plan.profile.as_str());
                    // Mods bliver hentet, så knappen siger, hvor mange. Resten er ændringer i det, man har.
                    let text = match (n, fetches.is_empty()) {
                        (0, _) => if new { "Brug presettet" } else { "Intet valgt" }.into(),
                        (1, true) => "Gem 1 ændring".into(),
                        (_, true) => format!("Gem {n} ændringer"),
                        _ => format!("Download {}", amount(&fetches)),
                    };
                    if button(ui, &text, Look::Accent, (n > 0 || new) && idle).clicked() { go = Some((plan.clone(), basis.clone(), picked.iter().cloned().collect::<Vec<_>>())); }
                    shut = button(ui, "Luk", Look::Plain, true).clicked();
                    if active == Some(plan.profile.as_str()) && button(ui, "Fjern", Look::Plain, idle).clicked() { self.dialog = Some(Dialog::Ask { what: Ask::PresetOff, check: false }); }
                });
                if !helpers.is_empty() { hint(ui, &format!("{} følger med, fordi de andre ikke kan køre uden: {}.", if helpers.len() == 1 { "1 hjælpemod".into() } else { format!("{} hjælpemods", helpers.len()) }, helpers.join(", "))); }
                if !plan.note.is_empty() { hint(ui, &plan.note); }
                if let Some(old) = preset(i).filter(|_| active != Some(plan.profile.as_str()) && !plan.changes.iter().any(|c| c.kind == Kind::Tidy)) { hint(ui, &format!("Lægges oven i {old}. Fjern {old} først, hvis du kun vil have det nye.")); }
                let groups: [(&str, Color32, fn(&Change) -> bool); 5] = [
                    ("Fjernes", INK, |c| c.kind == Kind::Tidy),
                    ("Mods", INK, |c| c.chosen() && matches!(c.kind, Kind::Mod | Kind::Loader)),
                    ("Indstillinger", INK, |c| c.chosen() && !matches!(c.kind, Kind::Mod | Kind::Loader | Kind::Tidy)),
                    ("Kan vælges til", INK, |c| c.optional && !c.experimental),
                    ("Eksperimentelt, kan give nedbrud", AMBER, |c| c.experimental),
                ];
                for (title, color, belongs) in groups {
                    if !plan.changes.iter().any(belongs) { continue; }
                    ui.add_space(4.0);
                    heading(ui, title, color);
                    ui.scope(|ui| { ui.spacing_mut().item_spacing.y = 0.0; for c in plan.changes.iter().filter(|c| belongs(c)) {
                        let mut on = picked.contains(&c.id);
                        let to = if c.from == "Ikke installeret" || c.kind == Kind::Tidy { c.to.clone() } else if c.details.is_empty() { format!("{} → {}", c.from, c.to) } else { format!("{} linjer", c.details.len()) };
                        let why = if c.details.is_empty() { c.why.clone() } else { format!("{} {}.", c.why, c.details.join(", ")) };
                        if suggestion(ui, &mut on, &c.id, c.kind == Kind::Mod, c.warn(), &c.title, &to, &why) {
                            if on {
                                picked.insert(c.id.clone());
                                for o in &plan.changes { if c.excludes == Some(o.id.as_str()) || o.excludes == Some(c.id.as_str()) { picked.remove(&o.id); } }
                            } else { picked.remove(&c.id); }
                        }
                    } });
                }
                ui.add_space(6.0);
                if !plan.in_place.is_empty() { hint(ui, &format!("Har du allerede: {}.", plan.in_place.join(", "))); }
                if !plan.unavailable.is_empty() { hint(ui, &format!("Findes ikke til Minecraft {} endnu: {}.", i.mc, plan.unavailable.join(", "))); }
            }
        }
        if shut { self.planning = Planning::None; }
        if let Some((plan, basis, ids)) = go { self.install_preset(plan, basis, ids); }
        self.memory(ui, i, idle);
    }

    fn backups_tab(&mut self, ui: &mut Ui, idle: bool) {
        ui.horizontal_wrapped(|ui| {
            if button(ui, "Tag kopi nu", Look::Accent, idle).clicked() { self.act(|e, id| e.create_backup(id).map(|_| "Kopien er gemt.".into())); }
            ui.label(dim("Launcheren tager selv en kopi, før mods og presets ændres.")).on_hover_text("De 15 nyeste automatiske kopier og de 15 nyeste fra før en gendannelse gemmes. Dem, du selv tager, bliver liggende.");
        });
        let Some(list) = self.snaps.clone() else { hint(ui, "Læser..."); return };
        if list.is_empty() { hint(ui, "Ingen kopier endnu."); }
        ui.spacing_mut().item_spacing.y = 0.0;
        for b in list {
            row(ui, 52.0, |ui, rect| {
                let at = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(rect.width() - 190.0, 20.0));
                line(ui, at, &b.reason, bold_font(SIZE), INK);
                if b.damaged { line(ui, at.translate(vec2(0.0, 20.0)), "Kan ikke læses. Slet den, så der igen kan ryddes op i gamle kopier.", font(13.0), AMBER); }
                else { line(ui, at.translate(vec2(0.0, 20.0)), &format!("{}: {}, {} mods, {} {}, {}", ago(b.at), b.mc, b.mods, b.worlds, if b.worlds == 1 { "verden" } else { "verdener" }, mb(b.bytes)), font(13.0), DIM); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let older = self.current().is_some_and(|i| i.mc != b.mc);
                    on_hover(ui, rect, &b.id, |ui| {
                        let del = button(ui, "Slet", Look::Danger, idle);
                        if b.damaged { if del.clicked() { self.dialog = Some(Dialog::Ask { what: Ask::DeleteBackup(b.clone()), check: false }); } return del.has_focus(); }
                        let back = button(ui, "Gendan", Look::Plain, idle);
                        if del.clicked() { self.dialog = Some(Dialog::Ask { what: Ask::DeleteBackup(b.clone()), check: false }); }
                        if back.clicked() { self.dialog = Some(Dialog::Ask { what: Ask::Restore(b.clone()), check: older && b.worlds > 0 }); }
                        del.has_focus() || back.has_focus()
                    });
                });
            });
        }
    }

    /// Under tallene på Overblik: klon og alt det, man sjældent har brug for.
    fn manage(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if button(ui, "Klon", Look::Plain, idle).on_hover_text("Lav en uafhængig kopi af instansen").clicked() { self.act(|e, id| e.clone_instance(id).map(|c| format!("{} er oprettet.", c.name))); }
            if button(ui, if self.advanced { "- Avanceret" } else { "+ Avanceret" }, Look::Plain, true).clicked() { self.advanced = !self.advanced; }
        });
        if self.advanced {
            let width = ui.available_width().min(680.0);
            let hw = self.eng.hardware_now();
            let name = |j: &stenhugger::system::Java| format!("Java {} · {}", j.version, j.exe.display());
            let javas = hw.as_ref().map(|h| h.javas.clone()).unwrap_or_default();
            let shown = if self.form.java == "auto" { "Automatisk (anbefalet)".into() } else { javas.iter().find(|j| j.exe.to_string_lossy() == self.form.java).map(&name).unwrap_or(if hw.is_some() { "Ikke længere installeret" } else { "Undersøger..." }.into()) };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.label(dim("Java"));
                ComboBox::from_id_salt("java").width(width).truncate().selected_text(shown).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.form.java, "auto".into(), "Automatisk (anbefalet)");
                    for j in &javas { ui.selectable_value(&mut self.form.java, j.exe.to_string_lossy().into_owned(), name(j)); }
                });
            });
            field(ui, "Ekstra Java-argumenter", &mut self.form.jvm, "Tomt bruger Minecrafts egne", width);
            // Kun Java herfra; hukommelsen gemmes under Presets.
            let next = Tuning { memory_mb: i.memory_mb, ..self.form.clone() };
            if button(ui, "Gem ændringer", Look::Accent, idle && next != tuning(i)).clicked() { self.act(move |e, id| e.tune_instance(id, &next)); }
            ui.add_space(4.0);
            ui.allocate_ui(vec2(width, 28.0), |ui| ui.horizontal(|ui| {
                if button(ui, "Eksportér", Look::Plain, idle).clicked() { self.dialog = Some(Dialog::Ask { what: Ask::Export, check: false }); }
                if button(ui, "Reparér filer", Look::Plain, idle).clicked() { self.play(true); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| if button(ui, "Slet instans", Look::Danger, idle).clicked() { self.dialog = Some(Dialog::Ask { what: Ask::Delete, check: false }); });
            }));
            ui.horizontal_wrapped(|ui| {
                ui.label(dim("Åbn mappe:"));
                for (name, dir) in FOLDERS { if link(ui, name).clicked() { self.open_folder(dir); } }
            });
        }
    }

    /// Nederst på Presets.
    fn memory(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        ui.add_space(14.0);
        heading(ui, "Hukommelse", INK);
        let hw = self.eng.hardware_now();
        let width = ui.available_width().min(680.0);
        ui.horizontal(|ui| {
            ui.label(bold(gb(self.form.memory_mb)).size(22.0).color(INK));
            if let Some(h) = &hw { ui.label(dim(format!("af maskinens {} GB", (h.ram_mb as f64 / 1024.0).round()))); }
        });
        ui.scope(|ui| {
            ui.spacing_mut().slider_width = width;
            ui.add(Slider::new(&mut self.form.memory_mb, 1024..=self.eng.max_mb).step_by(512.0).show_value(false).trailing_fill(true));
        });
        let best = hw.as_ref().zip(self.facts.as_ref()).map(|(h, f)| recommend_memory(i.profile.as_deref().unwrap_or(""), h.ram_mb, f.mods));
        if let Some(b) = best { hint(ui, &format!("Anbefalet til denne instans: {}. Mere end det gør sjældent spillet hurtigere.", gb(b))); }
        ui.horizontal(|ui| {
            let next = Tuning { memory_mb: self.form.memory_mb, ..tuning(i) };
            if button(ui, "Gem hukommelse", Look::Accent, idle && next != tuning(i)).clicked() { self.act(move |e, id| e.tune_instance(id, &next)); }
            if let Some(b) = best.filter(|b| *b != self.form.memory_mb) { if button(ui, "Brug anbefalet", Look::Plain, true).clicked() { self.form.memory_mb = b; } }
        });
    }

    fn log_tab(&self, ui: &mut Ui, id: &str) {
        let s = self.eng.state();
        let Some(log) = s.logs.get(id).filter(|l| !l.is_empty()) else { ui.label(dim("$ venter på, at spillet starter")); return };
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.spacing_mut().interact_size.y = 0.0;
        for l in log { ui.add(Label::new(RichText::new(&l.text).size(13.0).color(match l.level { Level::Info => INK, Level::Warn => AMBER, Level::Error => RED })).wrap()); }
    }

    fn view(&mut self, ui: &mut Ui, i: &Instance) {
        let s = self.status(&i.id);
        let idle = s.phase == Phase::Idle;
        let plain = |fill| Frame::new().fill(fill);
        TopBottomPanel::bottom("fremskridt").exact_height(64.0).frame(plain(PANEL)).show_separator_line(false).show_inside(ui, |ui| self.footer(ui, i, &s));
        TopBottomPanel::top("top").exact_height(60.0).frame(plain(PAPER)).show_separator_line(false).show_inside(ui, |ui| self.header(ui, i));
        let banner = |ui: &mut Ui, id: &'static str, fill, text: RichText| { TopBottomPanel::top(id).frame(Frame::new().fill(fill).inner_margin(Margin::symmetric(24, 7))).show_separator_line(false).show_inside(ui, |ui| { ui.set_width(ui.available_width()); ui.add(Label::new(text).wrap()); }); };
        if let Some(e) = &s.error {
            let logged = self.tab != Tab::Log && self.eng.state().logs.get(&i.id).is_some_and(|l| !l.is_empty());
            TopBottomPanel::top("fejl").frame(Frame::new().fill(Color32::from_rgb(0x46, 0x26, 0x1f)).inner_margin(Margin::symmetric(24, 7))).show_separator_line(false).show_inside(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    ui.label(RichText::new(format!("fejl: {e}")).color(Color32::from_rgb(0xff, 0xd3, 0xc8)));
                    if logged && ui.link(bold("Se loggen").color(INK)).clicked() { self.show_tab(Tab::Log); }
                    if e.starts_with("Minecraft lukkede") && ui.link(bold("Fortryd sidste ændring").color(INK)).clicked() { self.undo_last(); }
                    if ui.link(bold("Skjul").color(INK)).clicked() { self.eng.set_error(&i.id, None); }
                });
            });
        }
        else if !self.notice.is_empty() { banner(ui, "besked", Color32::from_rgb(0x21, 0x42, 0x3b), RichText::new(&self.notice).color(Color32::from_rgb(0xd3, 0xf2, 0xe8))); }
        TopBottomPanel::top("faner").exact_height(33.0).frame(plain(PANEL)).show_separator_line(false).show_inside(ui, |ui| self.tabs(ui));
        let log = self.tab == Tab::Log;
        CentralPanel::default().frame(plain(if log { PANEL } else { PAPER })).show_inside(ui, |ui| {
            ScrollArea::vertical().id_salt((&i.id, self.tab as u8)).auto_shrink(false).stick_to_bottom(log).show(ui, |ui| {
                Frame::new().inner_margin(Margin { left: 24, right: 24, top: 24, bottom: 28 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 10.0;
                    match self.tab {
                        Tab::Overview => self.overview(ui, i, idle),
                        Tab::Mods => self.mods_tab(ui, i, idle),
                        Tab::Perf => self.perf_tab(ui, i, idle),
                        Tab::Backups => self.backups_tab(ui, idle),
                        Tab::Log => self.log_tab(ui, &i.id),
                    }
                });
            });
        });
    }

    fn dialogs(&mut self, ctx: &Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut close = false;
        let mut then: Option<Box<dyn FnOnce(&mut App)>> = None;
        let inst = self.current();
        let account = self.eng.state().account.as_ref().map(|a| a.name.clone());
        let title = match &d {
            Dialog::Rename { .. } => format!("Omdøb {}", inst.as_ref().map_or("", |i| &i.name)),
            Dialog::Add { plan, .. } => format!("Download {}?", plan.title),
            Dialog::Preset => match &self.planning { Planning::Ready { plan, .. } => optimize::profile(&plan.profile).map_or("Preset", |p| p.name).into(), _ => String::new() },
            Dialog::StartMenu { .. } => "Vil du have Stenhugger i Start-menuen?".into(),
            Dialog::Login { .. } => account.clone().unwrap_or("Log ind".into()),
            Dialog::Ask { what, .. } => match what { Ask::Stop(_) => "Stop Minecraft?".into(), Ask::Delete => format!("Slet {}?", inst.as_ref().map_or("", |i| &i.name)), Ask::Export => "Eksportér som modpack".into(), Ask::Restore(b) => if b.auto { format!("Gendan: {}?", b.reason) } else { "Gendan kopien?".into() }, Ask::DeleteBackup(_) => "Slet kopien?".into(), Ask::PresetOff => format!("Fjern {}?", inst.as_ref().and_then(preset).unwrap_or("presettet")) },
        };
        let modal = Modal::new(Id::new("dialog")).backdrop_color(Color32::from_rgba_unmultiplied(12, 14, 17, 178)).frame(Frame::new().fill(PAPER).stroke(Stroke::new(1.0_f32, LINE))).show(ctx, |ui| {
            ui.set_width(478.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            Frame::new().fill(PANEL).inner_margin(Margin::symmetric(18, 8)).show(ui, |ui| { ui.set_width(442.0); ui.add(Label::new(bold(title).color(INK)).truncate()); });
            Frame::new().inner_margin(Margin::symmetric(18, 16)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.set_width(442.0);
                match &mut d {
                    Dialog::Add { plan, basis } => {
                        hint(ui, "Det her sker, når du siger ja:");
                        ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            if plan.fabric { ui.label(RichText::new("Instansen skifter til Fabric, som mods kræver.").color(INK)); }
                            for x in &plan.items { ui.horizontal_wrapped(|ui| { ui.label(bold("+").color(PATINA)); ui.label(bold(x.title.as_str()).color(INK));
                                let (spot, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                                if info(ui, spot, -8.0, &x.title) { open_page(&x.project); }
                                ui.label(dim(x.what.as_str())); }); }
                            for n in &plan.notes { ui.add_space(4.0); ui.add(Label::new(RichText::new(n.as_str()).color(AMBER)).wrap()); }
                        });
                        hint(ui, "Launcheren tager en kopi først, så du kan fortryde. Verdener røres ikke.");
                        ui.horizontal(|ui| {
                            if button(ui, "Download", Look::Primary, true).clicked() {
                                close = true;
                                let (plan, basis) = (plan.clone(), basis.clone());
                                then = Some(Box::new(move |a| { let text = format!("{} er installeret.", plan.title); a.act_then(move |e, id| e.add_found(id, &plan, &basis), move |a, snap| a.undo = Some((snap, text))); }));
                            }
                            close |= button(ui, "Annullér", Look::Plain, true).clicked();
                        });
                    }
                    Dialog::Preset => {
                        let idle = inst.as_ref().is_some_and(|i| self.status(&i.id).phase == Phase::Idle);
                        let Planning::Ready { plan, basis, picked } = &mut self.planning else { close = true; return };
                        let fetches = plan.fetches(|id| picked.contains(id));
                        let total: u64 = fetches.iter().filter_map(|f| f.size).sum();
                        ui.add(Label::new(RichText::new(format!("Du downloader {}, {} i alt:", amount(&fetches), crate::theme::size(total))).color(INK)).wrap());
                        let more: Vec<&Change> = plan.changes.iter().filter(|c| c.optional && !c.experimental && c.kind == Kind::Mod).collect();
                        let room = if more.is_empty() { 300.0 } else { 340.0 + 28.0 * more.len() as f32 };
                        ScrollArea::vertical().max_height((ctx.screen_rect().height() - room).clamp(120.0, 420.0)).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.set_width(430.0);
                            let list = |ui: &mut Ui, title: &str, part: Vec<&Fetch>| {
                                if part.is_empty() { return; }
                                heading(ui, title, INK);
                                for f in part {
                                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
                                    let w = line(ui, rect.with_max_x(rect.right() - 90.0), f.title, font(SIZE), INK);
                                    if f.warn { line(ui, rect.with_min_x(rect.left() + w + 12.0).with_max_x(rect.right() - 90.0), "Forbudt på nogle servere", font(12.5), AMBER); }
                                    ui.painter().text(rect.right_center(), Align2::RIGHT_CENTER, f.size.map_or("ligger klar".into(), crate::theme::size), font(13.0), DIM);
                                }
                                ui.add_space(8.0);
                            };
                            list(ui, "Mods", fetches.iter().filter(|f| !f.helper && !f.shader).collect());
                            list(ui, "Hjælpemods, som de andre ikke kan køre uden", fetches.iter().filter(|f| f.helper).collect());
                            list(ui, "Shaders", fetches.iter().filter(|f| f.shader).collect());
                            let rest: Vec<&Change> = plan.changes.iter().filter(|c| picked.contains(&c.id) && c.kind != Kind::Mod).collect();
                            if !rest.is_empty() {
                                heading(ui, "Ændres også", INK);
                                for c in rest {
                                    let about = match c.kind { Kind::Tidy => c.why.split_inclusive(". ").next().unwrap_or("").trim().to_string(), _ if !c.details.is_empty() => c.details.join(", "), _ => format!("{} → {}", c.from, c.to) };
                                    ui.add(Label::new(RichText::new(format!("{}: {about}", c.title)).size(13.0).color(DIM)).wrap());
                                }
                            }
                        });
                        // Uden for listen, så man ser dem uden at rulle. De er ikke valgt fra start.
                        if !more.is_empty() { heading(ui, "Vil du have mere med?", INK); }
                        for c in more {
                            ui.horizontal(|ui| {
                                let mut on = picked.contains(&c.id);
                                let mut hit = check(ui, &mut on, &c.title, true);
                                let about = format!("{}{}", if c.shader() { "shader, " } else { "" }, c.size().map_or(String::new(), crate::theme::size));
                                for (text, color) in [(bold(c.title.as_str()), INK), (RichText::new(about).size(13.0), DIM)] {
                                    if ui.add(Label::new(text.color(color)).selectable(false).sense(Sense::click())).on_hover_text(&c.why).clicked() { on = !on; hit = true; }
                                }
                                if hit { if on { picked.insert(c.id.clone()); } else { picked.remove(&c.id); } }
                            });
                        }
                        hint(ui, "Launcheren tager en kopi først, så du kan fortryde. Verdener røres ikke.");
                        ui.horizontal(|ui| {
                            if button(ui, "Download", Look::Primary, idle).clicked() {
                                let (plan, basis, ids) = (plan.clone(), basis.clone(), picked.iter().cloned().collect());
                                close = true;
                                then = Some(Box::new(move |a| a.install_preset(plan, basis, ids)));
                            }
                            if button(ui, "Vælg selv", Look::Plain, true).on_hover_text("Se listen, og vælg til og fra").clicked() { then = Some(Box::new(|a| a.dialog = None)); }
                            close |= button(ui, "Annullér", Look::Plain, true).clicked();
                        });
                    }
                    Dialog::Rename { name, error, focus } => {
                        let r = field(ui, "Navn", name, "", 442.0);
                        if std::mem::take(focus) { r.request_focus(); }
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if !error.is_empty() { ui.label(RichText::new(error.as_str()).color(RED)); }
                        ui.horizontal(|ui| {
                            if button(ui, "Omdøb", Look::Primary, true).clicked() || enter {
                                if name.trim().is_empty() { *error = "Giv instansen et navn".into(); }
                                else { close = true; let name = name.clone(); then = Some(Box::new(move |a| a.act(move |e, id| e.rename_instance(id, &name)))); }
                            }
                            close |= button(ui, "Annullér", Look::Plain, true).clicked();
                        });
                    }
                    Dialog::StartMenu { busy, error } => {
                        hint(ui, "Så kan du søge efter den ligesom dine andre programmer. Stenhugger kopierer sig selv til et fast sted og åbner igen derfra. Dine instanser røres ikke.");
                        if !error.is_empty() { ui.add(Label::new(RichText::new(error.as_str()).color(RED)).wrap()); }
                        ui.horizontal(|ui| {
                            if button(ui, if *busy { "Et øjeblik..." } else { "Ja tak" }, Look::Primary, !*busy).clicked() { then = Some(Box::new(|a| a.to_start_menu())); }
                            close |= button(ui, "Nej tak", Look::Plain, !*busy).clicked();
                        });
                    }
                    Dialog::Login { code, busy, error } => {
                        if account.is_some() { hint(ui, "Du er klar til at spille med din egen konto."); }
                        else if let Some(c) = code {
                            hint(ui, "Skriv koden på siden, der åbnede i din browser:");
                            ui.horizontal(|ui| {
                                ui.add(Label::new(bold(c.as_str()).size(32.0).color(INK).extra_letter_spacing(2.5)).selectable(true));
                                if button(ui, "Kopiér", Look::Plain, true).clicked() { ui.ctx().copy_text(c.clone()); }
                            });
                            hint(ui, "Vinduet her lukker selv, når du er logget ind.");
                        } else { hint(ui, "Du skal bruge en Microsoft-konto, der ejer Minecraft: Java Edition. Du får en kode, som du skriver på Microsofts egen side. Launcheren ser aldrig din adgangskode.");
                            if !LOGIN_APPROVED { ui.add(Label::new(RichText::new("Microsoft har ikke godkendt Stenhugger til Minecraft endnu, så login virker først, når det er på plads. Du kan gøre dine instanser klar imens.").color(AMBER)).wrap()); }
                        }
                        if !error.is_empty() { ui.add(Label::new(RichText::new(error.as_str()).color(RED)).wrap()); }
                        ui.horizontal(|ui| {
                            if account.is_some() { if button(ui, "Log ud", Look::Danger, true).clicked() { if let Err(e) = self.eng.logout() { *error = e; } else { close = true; } } }
                            else if code.is_none() && button(ui, if *busy { "Henter kode..." } else { "Log ind med Microsoft" }, Look::Primary, !*busy).clicked() { then = Some(Box::new(|a| a.start_login())); }
                            close |= button(ui, if account.is_none() && (code.is_some() || *busy) { "Annullér login" } else { "Luk" }, Look::Plain, true).clicked();
                        });
                    }
                    Dialog::Ask { what, check: on } => {
                        let (text, yes, look, extra) = match what {
                            Ask::Delete => ("Verdener og mods flyttes til papirkurven, så du kan hente dem tilbage derfra. Instansens sikkerhedskopier slettes for altid.".into(), "Slet instans", Look::Danger, None),
                            Ask::PresetOff => (if inst.as_ref().is_some_and(|i| i.undo.as_ref().is_some_and(|u| u.mods.is_some())) {
                                "Presettets mods fjernes, og config og indstillinger bliver, som de var før. Mods, du selv har installeret siden, bliver. Dine verdener, din serverliste og de pakker, du selv har hentet, røres ikke, og det nuværende gemmes først som en kopi under Tidligere versioner."
                            } else if inst.as_ref().is_some_and(|i| i.undo.is_some()) {
                                "Mods, config og indstillinger bliver, som de var før presettet. Mods, du selv har installeret siden, forsvinder også. Dine verdener, din serverliste og de pakker, du selv har hentet, røres ikke, og det nuværende gemmes først som en kopi under Tidligere versioner."
                            } else { "Kopien fra før presettet er væk, så dets mods bliver liggende. Du kan fjerne dem under Mods." }.into(), "Fjern preset", Look::Primary, None),
                            Ask::Export => ("Pakken (.mrpack) kan åbnes i blandt andet Prism Launcher og Modrinth App. Config-filer følger med, så tjek dem for private oplysninger, før du deler.".into(), "Vælg placering", Look::Primary, Some("Tag verdener med")),
                            Ask::Stop(false) => ("Minecraft bliver bedt om at lukke og gemmer selv verdenen først, ligesom hvis du trykker på krydset.".into(), "Stop spillet", Look::Primary, None),
                            Ask::Stop(true) => ("Spillet er allerede ved at lukke. Tvinger du det, går alt siden sidste gang, det gemte, tabt, og verdenen kan tage skade.".into(), "Tving luk", Look::Danger, None),
                            Ask::DeleteBackup(b) => (format!("Kopien fra {} kan ikke hentes tilbage.", ago(b.at)), "Slet kopi", Look::Danger, None),
                            Ask::Restore(b) => {
                                let older = if inst.as_ref().is_some_and(|i| i.mc != b.mc) { format!(" Instansen skifter til Minecraft {}. Verdener, der er åbnet i en nyere version, kan blive ødelagt, hvis de ikke gendannes med.", b.mc) } else { String::new() };
                                {
                                    let worlds = if b.worlds > 0 { " Tager du verdenerne med, mister de det, der er sket i dem siden. Verdener, der ikke er i kopien, røres ikke." } else { "" };
                                    (format!("Mods, config, pakker og indstillinger bliver som {}. Det nuværende gemmes som en ny kopi først.{worlds}{older}", ago(b.at)), "Gendan", Look::Primary, (b.worlds > 0).then_some("Sæt også verdenerne tilbage"))
                                }
                            }
                        };
                        hint(ui, &text);
                        if let Some(e) = extra { ui.horizontal(|ui| { check(ui, on, e, true); ui.label(dim(e)); }); }
                        ui.horizontal(|ui| {
                            if button(ui, yes, look, true).clicked() { close = true; let (on, what) = (*on, std::mem::replace(what, Ask::Delete)); then = Some(Box::new(move |a| a.confirmed(what, on))); }
                            close |= button(ui, "Annullér", Look::Plain, true).clicked();
                        });
                    }
                }
            });
        });
        self.dialog = Some(d);
        // Et tryk ved siden af må ikke afbryde et login, der er i gang. Det gør kun knappen.
        let login = matches!(&self.dialog, Some(Dialog::Login { code, busy, .. }) if code.is_some() || *busy);
        if close || (modal.should_close() && !login) { self.close_dialog(); }
        if let Some(f) = then { f(self); }
    }

    fn confirmed(&mut self, what: Ask, on: bool) {
        match what {
            Ask::Stop(force) => if let Some(i) = self.selected.clone() { self.eng.stop(&i, force); },
            Ask::DeleteBackup(b) => self.act(move |e, id| e.delete_backup(id, &b.id).map(|_| String::new())),
            Ask::PresetOff => self.act(|e, id| e.undo_plan(id).map(|all| if all { "Presettet er fjernet." } else { "Presettet er fjernet. Kopien fra før er væk, så dets mods ligger stadig under Mods." }.into())),
            Ask::Restore(b) => self.act(move |e, id| e.restore_backup(id, &b.id, on).map(|_| "Kopien er gendannet.".into())),
            Ask::Export => {
                let name: String = self.current().map(|i| i.name).unwrap_or_default().chars().filter(|c| c.is_alphanumeric() || " ._-".contains(*c)).collect();
                self.act(move |e, id| {
                    let mut dialog = rfd::FileDialog::new().set_title("Eksportér modpack").add_filter("Modrinth modpack", &["mrpack"]).set_file_name(format!("{name}.mrpack"));
                    if let Some(home) = std::env::var_os("USERPROFILE") { dialog = dialog.set_directory(PathBuf::from(home).join("Downloads")); }
                    match dialog.save_file() { Some(f) => e.export_instance(id, &f, on), None => Ok(String::new()) }
                });
            }
            Ask::Delete => {
                let Some(id) = self.selected.clone() else { return };
                let me = id.clone();
                self.job(move |e| e.delete_instance(&id), move |a, r| {
                    if let Err(e) = r { a.eng.set_error(&me, Some(e)); }
                    if a.instances().is_empty() { a.selected = None; if !a.welcome.open { a.open_welcome(); } }
                });
            }
        }
    }

    /// Når noget er færdigt i baggrunden, kan listerne være ændret.
    fn follow(&mut self) {
        let now: HashMap<String, Phase> = self.eng.state().status.iter().map(|(k, s)| (k.clone(), s.phase)).collect();
        let ended = self.selected.as_ref().is_some_and(|id| now.get(id) == Some(&Phase::Idle) && self.phases.get(id).is_some_and(|p| *p != Phase::Idle));
        self.phases = now;
        if ended { self.refresh(); }
        // Er den valgte slettet, vises den næste. En ny, der er ved at blive oprettet, får lov at blive stående.
        if !self.welcome.open && self.current().is_none() { if let Some(i) = self.instances().first() { let id = i.id.clone(); self.select(&id); } }
    }
}

/// Navnet på det preset, instansen bruger. Et, der ikke findes længere, kan stadig slås fra.
/// "18 mods og 1 shader"
fn amount(f: &[Fetch]) -> String {
    let shaders = f.iter().filter(|f| f.shader).count();
    let part = |n: usize, one: &str, many: &str| (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }));
    [part(f.len() - shaders, "mod", "mods"), part(shaders, "shader", "shaders")].into_iter().flatten().collect::<Vec<_>>().join(" og ")
}

fn preset(i: &Instance) -> Option<&str> { i.profile.as_deref().and_then(|p| PROFILES.iter().find(|x| x.id == p).map(|x| x.name).or(i.undo.as_ref().map(|u| u.profile.as_str()))) }

fn tuning(i: &Instance) -> Tuning { Tuning { memory_mb: i.memory_mb, jvm: i.jvm.clone(), java: i.java.clone() } }

/// Knapper, der først ses, når musen er over rækken, eller tastaturet står på en af dem. `f` svarer på det sidste.
fn on_hover(ui: &mut Ui, row: Rect, key: &str, f: impl FnOnce(&mut Ui) -> bool) {
    let id = Id::new(("ved-mus", key));
    let focused = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    ui.scope(|ui| {
        if !focused && !ui.rect_contains_pointer(row) { ui.set_opacity(0.0); }
        let now = f(ui);
        ui.data_mut(|d| d.insert_temp(id, now));
    });
}

/// Et forslag på én linje. Plusset folder hele forklaringen ud.
fn suggestion(ui: &mut Ui, on: &mut bool, key: &str, is_mod: bool, warn: bool, name: &str, right: &str, why: &str) -> bool {
    let id = Id::new(("forslag", key));
    let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
    let width = ui.available_width();
    let (rect, r) = hit(ui, vec2(width - 34.0, 34.0), &format!("{name}. {why}"), Some(*on));
    let (more, m) = { let spot = Rect::from_min_size(rect.right_top(), vec2(34.0, 34.0)); (spot, ui.interact(spot, id, Sense::click())) };
    m.widget_info(|| WidgetInfo::selected(WidgetType::CollapsingHeader, true, open, format!("Forklaring til {name}")));
    let all = rect.union(more);
    if ui.rect_contains_pointer(all) { ui.painter().rect_filled(all, 0.0, PANEL); }
    hline(ui, all);
    draw_check(ui, Rect::from_min_size(rect.min + vec2(6.0, 9.0), vec2(16.0, 16.0)), *on, true);
    let side = ui.fonts(|f| f.layout_no_wrap(right.into(), font(13.0), PATINA).size().x).min(width * 0.45);
    let text = Rect::from_min_max(rect.min + vec2(34.0, 0.0), pos2(rect.right() - side - 20.0, rect.bottom()));
    let mut w = line(ui, text, name, bold_font(SIZE), INK);
    if is_mod { if info(ui, text, w, name) { open_page(key); } w += INFO; }
    let short = if warn { "Forbudt på nogle servere." } else { why.split_inclusive(". ").next().unwrap_or("").trim() };
    if !open && text.width() - w > 120.0 { line(ui, Rect::from_min_max(text.min + vec2(w + 14.0, 0.0), text.max), short, font(13.0), if warn { AMBER } else { DIM }); }
    line(ui, Rect::from_min_max(pos2(rect.right() - side - 6.0, rect.top()), rect.max), right, font(13.0), PATINA);
    line(ui, more.translate(vec2(13.0, 0.0)), if open { "-" } else { "+" }, bold_font(SIZE), if m.hovered() { COPPER_LIT } else { DIM });
    focus_ring(ui, &m);
    if m.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(if open { "Skjul forklaringen" } else { "Vis hele forklaringen" }).clicked() { open = !open; ui.data_mut(|d| d.insert_temp(id, open)); }
    if open {
        Frame::new().inner_margin(Margin { left: 34, right: 34, top: 0, bottom: 10 }).show(ui, |ui| { ui.set_width(ui.available_width()); ui.add(Label::new(RichText::new(why).size(13.0).color(DIM)).wrap()); });
    }
    if r.clicked() { *on = !*on; }
    r.clicked()
}

/// Et valg blandt flere, tegnet som en boks med navn og én linje.
/// Et kort med stjerne er det, vi anbefaler.
/// `on` er det valgte, og `open` er det, man kigger på.
fn card(ui: &mut Ui, size: Vec2, on: bool, open: bool, star: bool, name: &str, about: &str, enabled: bool) -> Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, r) = hit(ui, size, &format!("{name}. {about}"), Some(on));
        ui.painter().rect(rect, 0.0, if on { CHOSEN } else if open || r.hovered() && enabled { HOVER } else { LIFT }, Stroke::new(if star || open { 1.5_f32 } else { 1.0 }, if on || open { COPPER } else if star { AMBER } else { LINE }), StrokeKind::Inside);
        if star { draw_star(ui.painter(), rect.right_top() + vec2(-22.0, 19.0), 9.0); }
        let at = Rect::from_min_size(rect.min + vec2(12.0, 9.0), vec2(size.x - 24.0, 18.0));
        let w = line(ui, at, if on { "(*) " } else { "( ) " }, bold_font(SIZE), if on { COPPER } else { DIM });
        line(ui, Rect::from_min_max(at.min + vec2(w, 0.0), at.max), name, bold_font(SIZE), if star { AMBER } else if enabled { INK } else { DIM });
        line(ui, at.translate(vec2(0.0, 21.0)), about, font(13.0), DIM);
        r.on_hover_text(about)
    }).inner
}

/// To bjælker, der viser forskellen på ren Minecraft og Founder's choice.
fn chart(ui: &mut Ui, size: Vec2) {
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    let top = MEASURED.iter().map(|m| m.1).max().unwrap_or(1) as f32;
    let (from, room) = (142.0, size.x - 142.0 - 74.0);
    for (n, (name, fps)) in MEASURED.iter().enumerate() {
        let color = if n == 0 { DIM } else { AMBER };
        let at = Rect::from_min_size(rect.min + vec2(12.0, n as f32 * 19.0), vec2(from - 16.0, 18.0));
        line(ui, at, name, font(13.0), color);
        let bar = Rect::from_min_size(rect.min + vec2(from, n as f32 * 19.0 + 4.0), vec2(room * *fps as f32 / top, 10.0));
        ui.painter().rect_filled(bar, 0.0, color);
        line(ui, Rect::from_min_size(pos2(bar.right() + 8.0, at.top()), vec2(66.0, 18.0)), &format!("{fps} FPS"), font(13.0), color);
    }
    line(ui, Rect::from_min_size(rect.min + vec2(12.0, 39.0), vec2(size.x - 24.0, 18.0)), "Målt på vores pc med mange dyr og kister.", font(12.5), DIM);
    r.on_hover_text("Cirkatal fra få kørsler af Minecraft 26.4.1 i 1920×1080 med 150 dyr og 200 kister. Begge er målt med samme hukommelsesindstilling (G1), som ikke er slået til fra start. Din egen FPS afhænger af din computer og af, hvad der sker i spillet.");
}

fn draw_star(p: &eframe::egui::Painter, at: eframe::egui::Pos2, r: f32) {
    let point = |i: usize, r: f32| { let a = (i as f32 * 36.0 - 90.0).to_radians(); at + vec2(a.cos(), a.sin()) * r };
    for i in (0..10).step_by(2) {
        p.add(eframe::egui::Shape::convex_polygon(vec![at, point(i + 9, r * 0.45), point(i, r), point(i + 1, r * 0.45)], AMBER, Stroke::NONE));
    }
}

fn side_title(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    line(ui, rect.translate(vec2(14.0, 0.0)), text, font(12.5), DIM);
}

/// Pladsen, et lille (i) bruger efter et navn.
const INFO: f32 = 26.0;

/// Selvtesten skriver adressen i stedet for at åbne en browser.
fn browse(url: &str) { if cfg!(feature = "selftest") { println!("åbner {url}"); } else { let _ = open::that_detached(url); } }
/// Licenserne for den kode, andre har skrevet, åbnet som en almindelig tekstfil.
fn show_licenses() {
    let file = home().join("licenser.txt");
    if write_file(&file, include_bytes!("../assets/licenser.txt")).is_ok() { let _ = open::that_detached(file); }
}
fn open_page(project: &str) {
    if project == COUNTER { browse("https://github.com/uanel955/stenhugger-launcher/tree/main/mod"); } else { browse(&modrinth::page(project)); }
}

/// Et lille (i) efter et navn, der er `w` bredt på linjen `at`. Sand, når der er trykket på det.
fn info(ui: &mut Ui, at: Rect, w: f32, name: &str) -> bool {
    let c = pos2(at.left() + w + 16.0, at.center().y);
    let r = ui.interact(Rect::from_center_size(c, vec2(20.0, 20.0)), ui.unique_id().with(("info", name)), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, format!("{name} på Modrinth")));
    let color = if r.hovered() || r.has_focus() { COPPER_LIT } else { DIM };
    let p = ui.painter();
    p.circle_stroke(c, 7.0, Stroke::new(1.0_f32, color));
    p.rect_filled(Rect::from_center_size(c - vec2(0.0, 3.0), vec2(1.6, 1.6)), 0.0, color);
    p.rect_filled(Rect::from_center_size(c + vec2(0.0, 1.5), vec2(1.6, 5.0)), 0.0, color);
    r.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Åbn på Modrinth").clicked()
}

/// Navn, udgiver, hentninger og beskrivelse af et søgeresultat. `at` er den øverste linje. Giver navnets bredde.
fn hit_text(ui: &Ui, at: Rect, h: &Hit) -> f32 {
    let count = format!("{} hentet", count(h.downloads));
    let side = ui.fonts(|f| f.layout_no_wrap(count.clone(), font(13.0), DIM).size().x);
    let w = line(ui, Rect::from_min_max(at.min, at.max - vec2(side + 14.0 + INFO, 0.0)), &h.title, bold_font(SIZE), INK);
    line(ui, Rect::from_min_max(at.min + vec2(w + 10.0 + INFO, 0.0), at.max - vec2(side + 14.0, 0.0)), &format!("af {}", h.author), font(13.0), DIM);
    line(ui, Rect::from_min_max(pos2(at.right() - side, at.top()), at.max + vec2(4.0, 0.0)), &count, font(13.0), DIM);
    line(ui, at.translate(vec2(0.0, 20.0)), &h.about, font(13.0), DIM);
    w
}

fn count(n: u64) -> String {
    if n >= 1_000_000 { return format!("{:.1} mio.", n as f64 / 1e6).replace('.', ",").replace(" mio,", " mio."); }
    if n >= 1000 { format!("{}.{:03}", n / 1000, n % 1000) } else { n.to_string() }
}

fn describe(i: &Instance) -> String { format!("{}{}", i.mc, match i.kind() { Loader::None => String::new(), l => format!(" med {}", l.name()) }) }

/// En række med streg over. Indholdet lægges i en vandret opstilling oven på rækken.
/// Kolonnerne i listen over installerede mods: navn, version, dato og størrelse.
fn columns(rect: Rect) -> [Rect; 4] {
    let (left, right) = (rect.left() + 34.0, rect.right() - 6.0);
    let size = Rect::from_x_y_ranges(right - 88.0..=right, rect.y_range());
    let added = Rect::from_x_y_ranges(size.left() - 104.0..=size.left() - 8.0, rect.y_range());
    let split = left + (added.left() - left) * 0.56;
    [Rect::from_x_y_ranges(left..=split - 14.0, rect.y_range()), Rect::from_x_y_ranges(split..=added.left() - 14.0, rect.y_range()), added, size]
}

fn row(ui: &mut Ui, height: f32, f: impl FnOnce(&mut Ui, Rect)) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    if r.contains_pointer() { ui.painter().rect_filled(rect, 0.0, PANEL); }
    hline(ui, rect);
    ui.allocate_new_ui(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| f(ui, rect));
}

fn draw_check(ui: &Ui, b: Rect, on: bool, enabled: bool) {
    let p = ui.painter();
    p.rect(b, 0.0, if on && enabled { COPPER } else { PANEL }, Stroke::new(1.0_f32, if on && enabled { COPPER } else if enabled { DIM } else { LINE }), StrokeKind::Inside);
    if on { p.line(vec![b.min + vec2(3.5, 8.0), b.min + vec2(6.5, 11.5), b.min + vec2(12.5, 4.5)], Stroke::new(2.0_f32, if enabled { ON_COPPER } else { DIM })); }
}

/// Et afkrydsningsfelt uden tekst. Sand, når det lige er ændret.
fn check(ui: &mut Ui, on: &mut bool, label: &str, enabled: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(16.0, 16.0), if enabled { Sense::click() } else { Sense::hover() });
    let (text, state) = (label.to_string(), *on);
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, state, &text));
    draw_check(ui, rect, *on, enabled);
    focus_ring(ui, &r);
    if r.clicked() { *on = !*on; }
    r.clicked()
}

/// Et valg med navn, detalje til højre og forklaring under. Hele fladen kan trykkes på.
fn choice(ui: &mut Ui, on: &mut bool, project: &str, name: &str, right: &str, about: &str, enabled: bool) -> bool {
    let enabled = enabled && ui.is_enabled();
    let width = ui.available_width();
    let text = ui.painter().layout(about.into(), font(13.0), DIM, width - 40.0);
    let (rect, r) = ui.allocate_exact_size(vec2(width, 29.0 + text.size().y), if enabled { Sense::click() } else { Sense::hover() });
    let (label, state) = (format!("{name}. {about}"), *on);
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, enabled, state, &label));
    if r.hovered() && enabled { ui.painter().rect_filled(rect, 0.0, PANEL); }
    hline(ui, rect);
    draw_check(ui, Rect::from_min_size(rect.min + vec2(6.0, 7.0), vec2(16.0, 16.0)), *on, enabled);
    let at = Rect::from_min_max(rect.min + vec2(34.0, 5.0), pos2(rect.right() - 6.0, rect.top() + 25.0));
    let w = line(ui, at, name, if enabled { bold_font(SIZE) } else { font(SIZE) }, if enabled { INK } else { DIM });
    if info(ui, at, w, name) { open_page(project); }
    if !right.is_empty() {
        let mut job = text::LayoutJob::simple_singleline(right.into(), font(SIZE), PATINA);
        job.wrap = text::TextWrapping::truncate_at_width((at.width() - w - 16.0 - INFO).max(0.0));
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(at.right() - g.size().x, at.center().y - g.size().y / 2.0), g, PATINA);
    }
    ui.painter().galley(rect.min + vec2(34.0, 24.0), text, DIM);
    focus_ring(ui, &r);
    if r.clicked() { *on = !*on; }
    if enabled { r.clone().on_hover_cursor(CursorIcon::PointingHand); }
    r.clicked()
}

fn field(ui: &mut Ui, label: &str, value: &mut String, placeholder: &str, width: f32) -> Response {
    ui.vertical(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 3.0;
        let l = ui.label(dim(label));
        ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY).hint_text(placeholder).margin(Margin::symmetric(8, 6)).text_color(INK)).labelled_by(l.id)
    }).inner
}

impl eframe::App for App {
    /// Selvtestens musetryk, ét pr. tegning, ad samme vej som rigtige.
    #[cfg(feature = "selftest")]
    fn raw_input_hook(&mut self, _ctx: &Context, raw: &mut RawInput) {
        // Shift gælder kun det sidste tryk i køen.
        if self.shift && self.mouse.len() <= 3 { raw.modifiers.shift = true; }
        match self.mouse.pop_front() { Some(e) => raw.events.push(e), None => self.shift = false }
    }

    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        while let Ok(f) = self.rx.try_recv() { f(self); }
        self.follow();
        #[cfg(feature = "selftest")]
        if let Some(mut s) = self.selftest.take() { s.step(self, ctx); self.selftest = Some(s); }
        #[cfg(feature = "selftest")]
        if self.auto_upgrade && self.upgrade.ready.is_some() { self.auto_upgrade = false; self.install_upgrade(); }

        // En halv gendannelse ville efterlade instansen i stykker.
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.eng.working() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.notice = "Launcheren er ved at ændre filer. Luk den om et øjeblik.".into();
            } else { self.eng.stop_installing(); }
        }
        if self.dialog.is_none() && !self.welcome.open {
            for ((tab, _), key) in TABS.iter().zip([Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]) {
                if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key)) { self.show_tab(*tab); }
            }
        }
        if self.welcome.open {
            CentralPanel::default().frame(Frame::new().fill(PAPER)).show(ctx, |ui| self.welcome_page(ui));
        } else {
            SidePanel::left("instanser").exact_width(236.0).resizable(false).frame(Frame::new().fill(PANEL)).show_separator_line(true).show(ctx, |ui| self.sidebar(ui));
            CentralPanel::default().frame(Frame::new().fill(PAPER)).show(ctx, |ui| match self.current() {
                Some(i) => self.view(ui, &i),
                None => self.empty_page(ui),
            });
        }
        self.dialogs(ctx);
    }

    fn on_exit(&mut self) { self.eng.cancel_login(); } // spillet kører videre i sin egen proces
}

