//! Brugerfladen. Alt langsomt kører i `job`, og svaret kommer tilbage som en funktion, der udføres før næste tegning.
use crate::theme::*;
use eframe::egui::*;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stenhugger::backup::{Settings, Summary};
use stenhugger::catalog::{Adding, Check, Hit, Shelf, PAGE, SHELVES};
use stenhugger::content::Mod;
use stenhugger::engine::{home, Engine, Input, Instance, Overview, Phase, Status, Tuning};
use stenhugger::features::{self, Offer, ON_SCREEN};
use stenhugger::files::Res;
use stenhugger::launch::Level;
use stenhugger::optimize::{gb, recommend_memory, Plan, PROFILES};

type Done = Box<dyn FnOnce(&mut App) + Send>;
const DISCLAIMER: &str = "Ikke et officielt Minecraft-produkt. Ikke godkendt af eller tilknyttet Mojang eller Microsoft.";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab { Overview, Mods, Perf, Backups, Log }
pub const TABS: [(Tab, &str); 5] = [(Tab::Overview, "Overblik"), (Tab::Mods, "Mods"), (Tab::Perf, "Ydelse"), (Tab::Backups, "Kopier"), (Tab::Log, "Log")];
const FOLDERS: [(&str, &str); 6] = [("Instans", ""), ("Verdener", "saves"), ("Skærmbilleder", "screenshots"), ("Ressourcepakker", "resourcepacks"), ("Shaders", "shaderpacks"), ("Config", "config")];

pub enum Ask { Delete, Export, Restore(Summary), DeleteBackup(Summary) }

pub enum Dialog {
    Add { plan: Adding, basis: Settings },
    Create { name: String, mc: String, fabric: bool, all: bool, error: String },
    Rename { name: String, error: String, focus: bool },
    Login { code: Option<String>, busy: bool, error: String },
    Ask { what: Ask, check: bool },
}

#[derive(Default)]
pub enum Planning { #[default] None, Loading(String), Ready { plan: Plan, basis: Settings, picked: HashSet<String> } }

#[derive(Default)]
pub enum Updates { #[default] None, Checking, Ready { check: Check, basis: Settings, picked: HashSet<String> } }

/// Hvor længe der ventes, efter man er holdt op med at skrive, før der søges.
const TYPING: Duration = Duration::from_millis(350);

#[derive(Default)]
pub struct Finder {
    pub query: String, pub shelf: Shelf, pub hits: Vec<Hit>, pub installed: HashSet<String>, pub busy: bool, pub preparing: Option<String>,
    /// Antallet på Modrinth, og om det gælder en søgning eller hele hylden.
    total: Option<(u64, bool)>, more: bool, seq: u32, typed: Option<Instant>, focus: bool, error: String,
}

#[derive(Default)]
pub struct Welcome {
    pub open: bool, pub name: String, pub mc: String, pub picks: Option<HashSet<&'static str>>,
    /// Versionen, der er spurgt om, og svaret, når det kommer.
    pub asked: String, pub offers: Option<Res<Vec<Offer>>>,
    pub making: bool, pub progress: Arc<Mutex<(u64, u64)>>, pub error: String,
}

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
    pub updates: Updates,
    pub finder: Option<Finder>,
    /// Kopien fra før den seneste ændring af mods, og hvad der blev gjort.
    pub undo: Option<(String, String)>,
    pub advanced: bool,
    /// Valgte mods, og den, der sidst blev trykket på.
    pub marked: BTreeSet<String>,
    anchor: Option<String>,
    pub form: Tuning,
    pub versions: Vec<(String, bool)>,
    versions_error: String,
    pub welcome: Welcome,
    pub dialog: Option<Dialog>,
    blocks: HashMap<String, TextureHandle>,
    icons: HashMap<String, TextureHandle>,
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
            eng, ctx: cc.egui_ctx.clone(), tx, rx, selected: None, tab: Tab::Overview, notice: String::new(), facts: None, mods: None, snaps: None, planning: Planning::None, updates: Updates::None, finder: None, undo: None, advanced: false, marked: BTreeSet::new(), anchor: None,
            form: Tuning::default(), versions: vec![], versions_error: String::new(), welcome: Welcome::default(), dialog: None, blocks: HashMap::new(), icons: HashMap::new(), phases: HashMap::new(),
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
        Ok(app)
    }

    fn job<T: Send + 'static>(&self, work: impl FnOnce(&Engine) -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
        let (eng, tx, ctx) = (self.eng.clone(), self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let r = work(&eng);
            let _ = tx.send(Box::new(move |a: &mut App| done(a, r)));
            ctx.request_repaint();
        });
    }

    /// Nyligt brugte først.
    fn instances(&self) -> Vec<Instance> { let mut l = self.eng.state().instances.clone(); l.sort_by_key(|i| -i.used()); l }
    fn current(&self) -> Option<Instance> { self.eng.instance(self.selected.as_deref()?).ok() }
    fn is(&self, id: &str) -> bool { self.selected.as_deref() == Some(id) }
    fn status(&self, id: &str) -> Status { self.eng.state().status(id) }

    fn load_versions(&mut self) {
        self.job(|e| e.versions(), |a, r| match r {
            Ok(v) => { a.versions = v; a.versions_error.clear(); if a.welcome.mc.is_empty() { a.welcome.mc = a.newest(); } }
            Err(e) => a.versions_error = format!("Versionslisten kunne ikke hentes. {e}"),
        });
    }
    fn newest(&self) -> String { self.versions.iter().find(|v| v.1).map(|v| v.0.clone()).unwrap_or_default() }

    pub fn select(&mut self, id: &str) {
        if self.welcome.making { return; }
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

    pub fn show_tab(&mut self, t: Tab) { self.tab = t; self.notice.clear(); self.refresh(); }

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

    fn play(&mut self, repair: bool, world: Option<String>) {
        if !self.logged_in() { self.dialog = Some(Dialog::Login { code: None, busy: false, error: String::new() }); return; }
        let Some(id) = self.selected.clone() else { return };
        self.notice.clear();
        self.undo = None; // spillet skriver selv i config og indstillinger
        let me = id.clone();
        self.job(move |e| e.play(&id, repair, world.as_deref()), move |a, r| if let Err(e) = r { a.eng.set_error(&me, Some(e)) });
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
                Ok((plan, basis)) => { let picked = plan.changes.iter().filter(|c| !c.experimental).map(|c| c.id.clone()).collect(); a.planning = Planning::Ready { plan, basis, picked }; }
                Err(e) => { a.planning = Planning::None; a.eng.set_error(&me, Some(e)); }
            }
        });
    }

    #[cfg(feature = "selftest")]
    pub fn selftest_plan(&mut self, p: &str) { self.load_plan(p); }

    pub fn open_welcome(&mut self) {
        if self.welcome.making { return; }
        let name = if self.eng.state().instances.is_empty() { "Min første instans" } else { "" };
        self.welcome = Welcome { open: true, name: name.into(), mc: self.newest(), ..Default::default() };
    }

    fn load_offers(&mut self) {
        let mc = self.welcome.mc.clone();
        self.welcome.asked = mc.clone();
        self.welcome.offers = None;
        self.welcome.error.clear();
        let me = mc.clone();
        self.job(move |_| features::offers(&mc), move |a, r| {
            if a.welcome.asked != me { return; }
            if r.is_ok() && a.welcome.picks.is_none() { a.welcome.picks = Some(features::FEATURES.iter().filter(|f| f.on).map(|f| f.id).collect()); }
            a.welcome.offers = Some(r);
        });
    }

    fn chosen(&self) -> Vec<&Offer> {
        let (Some(Ok(l)), Some(p)) = (&self.welcome.offers, &self.welcome.picks) else { return vec![] };
        l.iter().filter(|o| o.ok && p.contains(o.feature().id)).collect()
    }

    fn create_starter(&mut self) {
        let ids: Vec<String> = self.chosen().iter().map(|o| o.feature().id.to_string()).collect();
        let hud = self.chosen().iter().any(|o| o.feature().group == ON_SCREEN);
        let w = &mut self.welcome;
        w.making = true;
        w.error.clear();
        w.progress = Arc::default();
        let (name, mc, progress, ctx) = (w.name.clone(), w.mc.clone(), w.progress.clone(), self.ctx.clone());
        self.job(move |e| e.create_starter(&name, &mc, &ids, &|d, t| { *progress.lock().unwrap() = (d, t); ctx.request_repaint(); }), move |a, r| {
            a.welcome.making = false;
            match r {
                Ok(i) => {
                    a.tab = Tab::Overview;
                    a.select(&i.id);
                    a.notice = format!("{} er klar.{}{}", i.name, if a.logged_in() { "" } else { " Log ind for at spille." }, if hud { " Tryk på højre Shift i spillet for at flytte det, du ser på skærmen." } else { "" });
                }
                Err(e) => a.welcome.error = e,
            }
        });
    }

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

    fn close_dialog(&mut self) { if let Some(Dialog::Login { .. }) = self.dialog.take() { self.eng.cancel_login(); } }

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
            if sized_button(ui, "Ny instans", Look::Plain, !self.welcome.making, SIZE, vec2(ui.available_width(), 0.0)).clicked() { self.open_welcome(); }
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
        if ui.add_enabled(idle && !self.welcome.making, Button::new("Omdøb...")).on_disabled_hover_text("Vent, til instansen er færdig, eller luk spillet").clicked() {
            ui.close_menu();
            self.select(&i.id);
            if self.is(&i.id) { self.dialog = Some(Dialog::Rename { name: i.name.clone(), error: String::new(), focus: true }); }
        }
        if ui.add_enabled(idle && !self.welcome.making, Button::new(RichText::new("Slet instans...").color(RED))).on_disabled_hover_text("Vent, til instansen er færdig, eller luk spillet").clicked() {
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
        let (text, look) = match s.phase { Phase::Idle => (if self.logged_in() { "Spil" } else { "Log ind" }, Look::Primary), Phase::Installing => ("Annullér", Look::Plain), Phase::Running => ("Stop", Look::Plain), Phase::Working => ("Vent", Look::Plain) };
        let size = vec2(136.0, 42.0);
        let spot = Rect::from_min_size(pos2(rect.right() - 24.0 - size.x, rect.center().y - size.y / 2.0), size);
        let r = ui.allocate_new_ui(UiBuilder::new().max_rect(spot), |ui| sized_button(ui, text, look, s.phase != Phase::Working, 17.0, size)).inner;
        if r.clicked() { if s.phase == Phase::Idle { self.play(false, None); } else { self.eng.stop(&i.id); } }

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
                let full = hw.as_ref().map(|h| {
                    let vram = if h.vram_mb > 0 { format!(" med {} GB VRAM", (h.vram_mb as f64 / 1024.0).round()) } else { String::new() };
                    format!("{} ({} tråde), {}{vram}, {} GB hukommelse, {}", h.cpu, h.threads, h.gpu, (h.ram_mb as f64 / 1024.0).round(), h.os)
                });
                for (k, v) in [
                    ("Minecraft", i.mc.clone()),
                    ("Loader", if i.fabric() { format!("Fabric {}", i.loader_version.as_deref().unwrap_or("")) } else { "ingen".into() }),
                    ("Mods", f.map_or("...".into(), more)),
                    ("Java", f.map_or("...".into(), |o| o.java.clone())),
                    ("Hukommelse", format!("{bar}op til {}", gb(i.memory_mb))),
                    ("Profil", PROFILES.iter().find(|p| Some(p.id) == i.profile.as_deref()).map_or("ingen valgt", |p| p.name).into()),
                    ("Maskine", hw.as_ref().map_or("...".into(), |h| format!("{}, {}", h.cpu, h.gpu.replace("NVIDIA GeForce ", "")))),
                ] {
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 20.5), Sense::hover());
                    line(ui, rect, k, bold_font(SIZE), PATINA);
                    line(ui, Rect::from_min_max(rect.min + vec2(96.0, 0.0), rect.max), &v, font(SIZE), INK);
                    r.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, format!("{k}: {v}")));
                    if let Some(t) = full.as_ref().filter(|_| k == "Maskine") { r.on_hover_text(t); }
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
        ui.add_space(16.0);
        heading(ui, "Seneste verdener", INK);
        let facts = self.facts.clone().unwrap_or_default();
        if facts.worlds.is_empty() { hint(ui, if self.facts.is_some() { "Dine verdener dukker op her, når du har spillet." } else { "Læser..." }); }
        let mut start = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for w in &facts.worlds {
                let (rect, r) = hit(ui, vec2(ui.available_width(), 35.0), &w.world.name, None);
                if r.hovered() { ui.painter().rect_filled(rect, 0.0, LIFT); }
                hline(ui, rect);
                let pic = Rect::from_min_size(rect.min + vec2(6.0, 5.5), vec2(24.0, 24.0));
                match self.world_icon(&w.instance, &w.world) {
                    Some(t) => { ui.painter().image(t, pic, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
                    None => { ui.painter().rect_filled(pic, 0.0, LINE); }
                }
                let when = ago(w.world.played);
                let (left, free) = (pic.right() + 14.0, rect.right() - pic.right() - 14.0 - 180.0);
                let cell = |x: f32, width: f32| Rect::from_min_size(pos2(x, rect.top()), vec2(width - 14.0, rect.height()));
                line(ui, cell(left, free * 0.58), &w.world.name, bold_font(SIZE), INK);
                line(ui, cell(left + free * 0.58, free * 0.42), &w.instance_name, font(SIZE), DIM);
                line(ui, cell(rect.right() - 180.0, 188.0), &when, font(SIZE), DIM);
                if r.on_hover_text(if self.logged_in() { format!("Spil {}", w.world.name) } else { "Log ind for at åbne verdenen direkte".into() }).clicked() { start = Some((w.instance.clone(), w.world.folder.clone())); }
            }
        });
        if let Some((id, folder)) = start { self.select(&id); if self.status(&id).phase == Phase::Idle { self.play(false, Some(folder)); } }
        // Kun det, der kræver noget af dig.
        let bad: Vec<_> = facts.health.iter().filter(|(ok, _)| !ok).collect();
        if !bad.is_empty() {
            ui.add_space(16.0);
            heading(ui, "Værd at rette", INK);
            for (_, text) in bad { ui.horizontal_wrapped(|ui| { ui.spacing_mut().interact_size.y = 18.0; ui.label(bold("[ !! ]").color(AMBER)); ui.label(RichText::new(text).color(INK)); }); }
        }
        ui.add_space(24.0);
        ui.add(Label::new(RichText::new(DISCLAIMER).size(12.5).color(DIM)).wrap());
    }

    fn world_icon(&mut self, inst: &str, w: &stenhugger::content::World) -> Option<TextureId> {
        let key = format!("{inst}/{}/{}", w.folder, w.played);
        if let Some(t) = self.icons.get(&key) { return Some(t.id()); }
        let img = image::load_from_memory(w.icon.as_ref()?).ok()?.to_rgba8();
        let t = self.ctx.load_texture(&key, ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img), TextureOptions::NEAREST);
        let id = t.id();
        self.icons.insert(key, t);
        Some(id)
    }

    fn mods_tab(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        if self.finder.is_some() { self.find_page(ui, i, idle); return; }
        let names: Vec<String> = self.mods.iter().flatten().map(|m| m.file.clone()).collect();
        self.marked.retain(|f| names.contains(f));
        if !self.marked.is_empty() { self.marked_bar(ui, &names, idle); } else { self.mods_bar(ui, idle, names.len() > 1); }
        self.undo_line(ui, idle);
        self.updates_list(ui, i, idle);
        let Some(mods) = self.mods.clone() else { hint(ui, "Læser..."); return };
        if !i.fabric() { hint(ui, "Instansen kører uden mod-loader, så mods bliver ikke indlæst. Tilføj en under Find mods, så skifter den til Fabric."); }
        else if mods.is_empty() { hint(ui, "Ingen mods endnu. Tryk på \"Find mods\", eller lad fanen Ydelse foreslå nogle."); }
        ui.spacing_mut().item_spacing.y = 0.0;
        for m in &mods {
            row(ui, 40.0, |ui, rect| {
                let marked = self.marked.contains(&m.file);
                let r = ui.interact(rect, Id::new(("mod", &m.file)), Sense::click());
                r.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, marked, format!("Vælg {}", m.name)));
                if marked { ui.painter().rect_filled(rect, 0.0, CHOSEN); ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), 0.0, COPPER); hline(ui, rect); }
                focus_ring(ui, &r);
                if r.clicked() { r.surrender_focus(); let range = ui.input(|i| i.modifiers.shift); self.mark(&m.file, &names, range); }
                let mut on = m.enabled;
                if check(ui, &mut on, &format!("{} slået til", m.name), idle) { let f = m.file.clone(); self.act(move |e, id| e.toggle_mod(id, &f, on).map(|_| String::new())); }
                let free = rect.width() - 34.0 - 90.0;
                let at = Rect::from_min_size(rect.min + vec2(34.0, 0.0), vec2(free * 0.5 - 14.0, rect.height()));
                let w = line(ui, at, &m.name, bold_font(SIZE), if m.enabled { INK } else { DIM });
                if !m.enabled { ui.painter().hline(at.left()..=at.left() + w, at.center().y, Stroke::new(1.0_f32, DIM)); }
                line(ui, at.translate(vec2(free * 0.5, 0.0)), if m.version.is_empty() { &m.file } else { &m.version }, font(13.0), DIM);
                if self.marked.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| on_hover(ui, rect, &m.file, |ui| {
                        let r = button(ui, "Fjern", Look::Danger, idle);
                        if r.clicked() { self.remove_mods(vec![m.file.clone()]); }
                        r.has_focus()
                    }));
                }
            });
        }
    }

    fn mods_bar(&mut self, ui: &mut Ui, idle: bool, several: bool) {
        let mut from_pc = false;
        ui.horizontal_wrapped(|ui| {
            if button(ui, "Find mods", Look::Accent, true).clicked() { self.open_finder(); }
            let checking = matches!(self.updates, Updates::Checking);
            if button(ui, if checking { "Søger..." } else { "Opdateringer" }, Look::Plain, idle && !checking).clicked() { self.check_updates(); }
            ui.menu_button("Mere", |ui| {
                ui.set_min_width(180.0);
                if ui.add_enabled(idle, Button::new("Tilføj fil fra pc'en")).clicked() { ui.close_menu(); from_pc = true; }
                if ui.button("Åbn mappe").clicked() { ui.close_menu(); self.open_folder("mods"); }
            }).response.on_hover_cursor(CursorIcon::PointingHand);
            if several { ui.label(dim("Tryk på mods for at vælge flere.")); }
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

    /// "Zoomify er tilføjet. [Fortryd]", indtil man laver noget andet ved instansen.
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
                    if choice(ui, &mut on, &u.name, &format!("{} → {}", u.from, u.to), &u.about, idle) { if on { picked.insert(u.project.clone()); } else { picked.remove(&u.project); } }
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

    pub fn open_finder(&mut self) {
        self.finder = Some(Finder { focus: true, ..Default::default() });
        self.load_installed();
        self.search(false);
    }

    fn load_installed(&mut self) {
        let Some(id) = self.selected.clone() else { return };
        let me = id.clone();
        self.job(move |e| e.installed(&id), move |a, r| if a.is(&me) { if let (Some(f), Ok(l)) = (&mut a.finder, r) { f.installed = l; } });
    }

    /// `more` henter næste side; ellers begynder søgningen forfra.
    pub fn search(&mut self, more: bool) {
        let (Some(id), Some(f)) = (self.selected.clone(), &mut self.finder) else { return };
        f.typed = None;
        f.seq += 1;
        f.busy = true;
        f.error.clear();
        let (seq, query, shelf, offset) = (f.seq, f.query.clone(), f.shelf, if more { f.hits.len() } else { 0 });
        let searched = !query.trim().is_empty();
        self.job(move |e| e.find(&id, &query, shelf, offset), move |a, r| {
            // Et svar på en søgning, der siden er ændret, bruges ikke.
            let Some(f) = a.finder.as_mut().filter(|f| f.seq == seq) else { return };
            f.busy = false;
            match r {
                Ok((hits, total)) => {
                    if offset == 0 { f.hits.clear(); }
                    for h in hits { if !f.hits.iter().any(|o| o.project == h.project) { f.hits.push(h); } }
                    f.more = offset + PAGE < total as usize;
                    f.total = Some((total, searched));
                }
                Err(e) => f.error = e,
            }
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
        let (mut back, mut again, mut more, mut add) = (false, false, false, None);
        self.undo_line(ui, idle);
        let Some(f) = &mut self.finder else { return };
        ui.horizontal(|ui| {
            back = button(ui, "Tilbage", Look::Plain, true).clicked();
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(8.0);
            for s in SHELVES {
                let look = if s == f.shelf { Look::Accent } else { Look::Plain };
                if button(ui, s.name(), look, true).clicked() && s != f.shelf { f.shelf = s; f.hits.clear(); f.total = None; again = true; }
            }
        });
        let r = ui.add(TextEdit::singleline(&mut f.query).desired_width(f32::INFINITY).hint_text(format!("Søg efter {} til Minecraft {}", f.shelf.name().to_lowercase(), i.mc)).margin(Margin::symmetric(8, 6)).text_color(INK));
        if std::mem::take(&mut f.focus) { r.request_focus(); }
        if r.changed() { f.typed = Some(Instant::now()); }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) { again = true; }
        if let Some(t) = f.typed { if t.elapsed() > TYPING { again = true; } else { ui.ctx().request_repaint_after(TYPING); } }
        if !f.error.is_empty() { ui.add(Label::new(RichText::new(f.error.as_str()).color(RED)).wrap()); }
        match f.total {
            _ if f.busy && f.hits.is_empty() => hint(ui, "Søger..."),
            Some((0, _)) => hint(ui, &format!("Ingen {} passer til søgningen og Minecraft {}.", f.shelf.name().to_lowercase(), i.mc)),
            Some((1, true)) => hint(ui, "1 resultat."),
            Some((n, true)) => hint(ui, &format!("{} {} passer til søgningen.", count(n), f.shelf.name().to_lowercase())),
            Some((n, false)) => hint(ui, &format!("{} {} at vælge imellem til Minecraft {}. De mest hentede står øverst.", count(n), f.shelf.name().to_lowercase(), i.mc)),
            None => {}
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for h in &f.hits {
            row(ui, 56.0, |ui, rect| {
                let text = Rect::from_min_max(rect.min + vec2(6.0, 8.0), pos2(rect.right() - 128.0, rect.top() + 28.0));
                let count = format!("{} hentet", count(h.downloads));
                let side = ui.fonts(|f| f.layout_no_wrap(count.clone(), font(13.0), DIM).size().x);
                let w = line(ui, Rect::from_min_max(text.min, text.max - vec2(side + 14.0, 0.0)), &h.title, bold_font(SIZE), INK);
                line(ui, Rect::from_min_max(text.min + vec2(w + 10.0, 0.0), text.max - vec2(side + 14.0, 0.0)), &format!("af {}", h.author), font(13.0), DIM);
                line(ui, Rect::from_min_max(pos2(text.right() - side, text.top()), text.max + vec2(4.0, 0.0)), &count, font(13.0), DIM);
                line(ui, text.translate(vec2(0.0, 20.0)), &h.about, font(13.0), DIM);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if f.installed.contains(&h.project) { ui.label(RichText::new("[ OK ]").color(PATINA)).on_hover_text("Ligger allerede i instansen"); }
                    else if f.preparing.as_ref() == Some(&h.project) { ui.label(dim("Ser efter...")); }
                    else { ui.push_id(&h.project, |ui| if button(ui, "Tilføj", Look::Plain, idle && f.preparing.is_none()).on_hover_text(format!("Se, hvad {} trækker med sig", h.title)).clicked() { add = Some(h.clone()); }); }
                });
            });
        }
        if f.more && !f.hits.is_empty() { ui.add_space(10.0); more = button(ui, if f.busy { "Henter..." } else { "Vis flere" }, Look::Plain, !f.busy).clicked(); }
        if back { self.finder = None; self.refresh(); } else if again || more { self.search(more && !again); }
        if let Some(h) = add { self.ask_add(h); }
    }

    fn perf_tab(&mut self, ui: &mut Ui, i: &Instance, idle: bool) {
        let chosen = match &self.planning { Planning::Loading(p) => Some(p.clone()), Planning::Ready { plan, .. } => Some(plan.profile.clone()), Planning::None => i.profile.clone() };
        let columns = if ui.available_width() > 700.0 { 4 } else { 2 };
        let width = (ui.available_width() - 8.0 * (columns - 1) as f32) / columns as f32;
        let mut pick = None;
        for part in PROFILES.chunks(columns) {
            ui.horizontal(|ui| for p in part {
                let on = chosen.as_deref() == Some(p.id);
                let (rect, r) = hit(ui, vec2(width, 80.0), p.name, Some(on));
                ui.painter().rect(rect, 0.0, if on { CHOSEN } else if r.hovered() { HOVER } else { LIFT }, Stroke::new(1.0_f32, if on { COPPER } else { LINE }), StrokeKind::Inside);
                let at = Rect::from_min_size(rect.min + vec2(12.0, 8.0), vec2(width - 24.0, 18.0));
                let w = line(ui, at, if on { "(*) " } else { "( ) " }, bold_font(SIZE), if on { COPPER } else { DIM });
                line(ui, Rect::from_min_max(at.min + vec2(w, 0.0), at.max), p.name, bold_font(SIZE), INK);
                let g = ui.painter().layout(p.about.into(), font(13.0), DIM, width - 24.0);
                ui.painter().galley(at.left_bottom() + vec2(0.0, 3.0), g, DIM);
                if r.clicked() { pick = Some(p.id); }
            });
        }
        if let Some(p) = pick { self.load_plan(p); }
        if let Some(u) = &i.undo {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("Profilen {} er anvendt.", u.profile)).color(PATINA));
                if button(ui, "Fortryd", Look::Plain, idle).on_hover_text("Mods, config og indstillinger bliver som før. Verdener røres ikke.").clicked() { self.act(|e, id| e.undo_plan(id).map(|_| "Profilen er fortrudt.".into())); }
            });
        }
        ui.add_space(4.0);
        let mut go = None;
        match &mut self.planning {
            Planning::None => hint(ui, "Vælg en profil for at se forslagene. Intet ændres, før du siger til."),
            Planning::Loading(_) => hint(ui, "Finder forslag til din maskine..."),
            Planning::Ready { plan, basis, picked } => {
                hint(ui, &plan.note);
                for experimental in [false, true] {
                    if !plan.changes.iter().any(|c| c.experimental == experimental) { continue; }
                    ui.add_space(4.0);
                    if experimental { heading(ui, "Eksperimentelt", AMBER); hint(ui, "Kan give fejl eller nedbrud. Vælg det kun, hvis du vil prøve dig frem."); } else { heading(ui, "Anbefalet", INK); }
                    ui.scope(|ui| { ui.spacing_mut().item_spacing.y = 0.0; for c in plan.changes.iter().filter(|c| c.experimental == experimental) {
                        let mut on = picked.contains(&c.id);
                        let to = if c.from == "Ikke installeret" { c.to.clone() } else if c.details.is_empty() { format!("{} → {}", c.from, c.to) } else { format!("{} linjer", c.details.len()) };
                        let why = if c.details.is_empty() { c.why.clone() } else { format!("{} {}.", c.why, c.details.join(", ")) };
                        if suggestion(ui, &mut on, &c.id, &c.title, &to, &why) {
                            if on {
                                picked.insert(c.id.clone());
                                for o in &plan.changes { if c.excludes == Some(o.id.as_str()) || o.excludes == Some(c.id.as_str()) { picked.remove(&o.id); } }
                            } else { picked.remove(&c.id); }
                        }
                    } });
                }
                ui.add_space(6.0);
                let mut rest = vec![];
                if !plan.in_place.is_empty() { rest.push(format!("Allerede på plads: {}.", plan.in_place.join(", "))); }
                if !plan.unavailable.is_empty() { rest.push(format!("Findes ikke til Minecraft {} endnu: {}.", i.mc, plan.unavailable.join(", "))); }
                hint(ui, &rest.join(" "));
                ui.horizontal(|ui| {
                    let n = picked.len();
                    let text = match n { 0 => "Ingen ændringer valgt".into(), 1 => "Anvend 1 ændring".into(), n => format!("Anvend {n} ændringer") };
                    if button(ui, &text, Look::Accent, n > 0 && idle).clicked() { go = Some((plan.clone(), basis.clone(), picked.iter().cloned().collect::<Vec<_>>())); }
                    ui.label(dim("Der tages en sikkerhedskopi først."));
                });
            }
        }
        if let Some((plan, basis, ids)) = go { self.act(move |e, id| e.apply_plan(id, &plan, &basis, &ids).map(|_| "Ændringerne er udført. Du kan fortryde dem under Ydelse.".into())); }
        self.memory(ui, i, idle);
    }

    fn backups_tab(&mut self, ui: &mut Ui, idle: bool) {
        ui.horizontal_wrapped(|ui| {
            if button(ui, "Tag kopi nu", Look::Accent, idle).clicked() { self.act(|e, id| e.create_backup(id).map(|_| "Kopien er gemt.".into())); }
            ui.label(dim("Launcheren tager selv en kopi før hver ændring.")).on_hover_text("De 15 nyeste automatiske kopier gemmes. Dem, du selv tager, bliver liggende.");
        });
        let Some(list) = self.snaps.clone() else { hint(ui, "Læser..."); return };
        if list.is_empty() { hint(ui, "Ingen kopier endnu."); }
        ui.spacing_mut().item_spacing.y = 0.0;
        for b in list {
            row(ui, 52.0, |ui, rect| {
                let at = Rect::from_min_size(rect.min + vec2(6.0, 6.0), vec2(rect.width() - 190.0, 20.0));
                line(ui, at, &b.reason, bold_font(SIZE), INK);
                line(ui, at.translate(vec2(0.0, 20.0)), &format!("{}: {}, {} mods, {} {}, {}", ago(b.at), b.mc, b.mods, b.worlds, if b.worlds == 1 { "verden" } else { "verdener" }, mb(b.bytes)), font(13.0), DIM);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let older = self.current().is_some_and(|i| i.mc != b.mc);
                    on_hover(ui, rect, &b.id, |ui| {
                        let (del, back) = (button(ui, "Slet", Look::Danger, idle), button(ui, "Gendan", Look::Plain, idle));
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
            // Kun Java herfra; hukommelsen gemmes under Ydelse.
            let next = Tuning { memory_mb: i.memory_mb, ..self.form.clone() };
            if button(ui, "Gem ændringer", Look::Accent, idle && next != tuning(i)).clicked() { self.act(move |e, id| e.tune_instance(id, &next)); }
            ui.add_space(4.0);
            ui.allocate_ui(vec2(width, 28.0), |ui| ui.horizontal(|ui| {
                if button(ui, "Eksportér", Look::Plain, idle).clicked() { self.dialog = Some(Dialog::Ask { what: Ask::Export, check: false }); }
                if button(ui, "Reparér filer", Look::Plain, idle).clicked() { self.play(true, None); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| if button(ui, "Slet instans", Look::Danger, idle).clicked() { self.dialog = Some(Dialog::Ask { what: Ask::Delete, check: false }); });
            }));
            ui.horizontal_wrapped(|ui| {
                ui.label(dim("Åbn mappe:"));
                for (name, dir) in FOLDERS { if link(ui, name).clicked() { self.open_folder(dir); } }
            });
        }
    }

    /// Nederst på Ydelse.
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
        let best = hw.as_ref().zip(self.facts.as_ref()).map(|(h, f)| recommend_memory(i.profile.as_deref().unwrap_or("balanced"), h.ram_mb, f.mods));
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
        if let Some(e) = &s.error { banner(ui, "fejl", Color32::from_rgb(0x46, 0x26, 0x1f), RichText::new(format!("fejl: {e}")).color(Color32::from_rgb(0xff, 0xd3, 0xc8))); }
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

    fn welcome_page(&mut self, ui: &mut Ui) {
        if self.welcome.mc != self.welcome.asked && !self.welcome.mc.is_empty() { self.load_offers(); }
        let first = self.eng.state().instances.is_empty();
        let making = self.welcome.making;
        let ready = matches!(self.welcome.offers, Some(Ok(_)));
        TopBottomPanel::bottom("velkomst-bund").frame(Frame::new().fill(PANEL).inner_margin(Margin { left: 24, right: 24, top: 12, bottom: 14 })).show_separator_line(false).show_inside(ui, |ui| {
            ui.painter().hline(ui.max_rect().expand2(vec2(24.0, 0.0)).x_range(), ui.max_rect().top() - 12.0, Stroke::new(1.0_f32, LINE));
            let mut mods: Vec<String> = vec![];
            for o in self.chosen() { for m in &o.mods { if !mods.contains(m) { mods.push(m.clone()); } } }
            let text = if making {
                let (d, t) = *self.welcome.progress.lock().unwrap();
                if t > 0 { format!("Henter mods {} {} af {}", meter(d as f64 / t as f64, 28), mb(d), mb(t)) } else { "Finder mods...".into() }
            } else if !ready { String::new() } else if mods.is_empty() { "Ingen mods valgt. Instansen bliver almindelig Minecraft.".into() }
            else { format!("Henter Fabric og {} mods fra Modrinth: {}.", mods.len(), mods.join(", ")) };
            ui.allocate_ui(vec2(ui.available_width(), 50.0), |ui| { ui.set_min_height(50.0); ui.add(Label::new(dim(text).size(13.0)).wrap()); });
            if !self.welcome.error.is_empty() { ui.add(Label::new(RichText::new(&self.welcome.error).color(RED)).wrap()); }
            ui.horizontal(|ui| {
                if button(ui, "Opret instans", Look::Primary, ready && !making).clicked() { self.create_starter(); }
                if button(ui, "Tom instans i stedet", Look::Plain, !making).clicked() { self.dialog = Some(Dialog::Create { name: String::new(), mc: self.newest(), fabric: false, all: false, error: String::new() }); }
                if !first && button(ui, "Annullér", Look::Plain, !making).clicked() { self.welcome.open = false; }
            });
        });
        CentralPanel::default().frame(Frame::new().fill(PAPER)).show_inside(ui, |ui| {
            ScrollArea::vertical().id_salt("velkomst").auto_shrink(false).show(ui, |ui| Frame::new().inner_margin(Margin { left: 24, right: 24, top: 22, bottom: 18 }).show(ui, |ui| {
                ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 0.0; ui.label(bold("$ ").size(22.0).color(PATINA)); ui.label(bold(if first { "Velkommen til Stenhugger" } else { "Ny instans" }).size(22.0).color(INK)); });
                hint(ui, "Kryds det af, du vil have med. Launcheren henter modsene og slår dem til, så det hele er klar, første gang du spiller.");
                ui.add_space(6.0);
                ui.add_enabled_ui(!making, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 14.0;
                        let half = (ui.available_width().min(680.0) - 14.0) / 2.0;
                        field(ui, "Navn", &mut self.welcome.name, "", half);
                        versions_box(ui, "velkomst-mc", &self.versions, &mut self.welcome.mc, None, false, half);
                    });
                    ui.add_space(8.0);
                    self.offers(ui);
                });
            }));
        });
    }

    fn offers(&mut self, ui: &mut Ui) {
        let mut again = false;
        match (&self.welcome.offers, &mut self.welcome.picks) {
            _ if self.welcome.asked.is_empty() && !self.versions_error.is_empty() => { ui.label(RichText::new(&self.versions_error).color(RED)); if button(ui, "Prøv igen", Look::Plain, true).clicked() { self.versions_error.clear(); self.load_versions(); } }
            (Some(Err(e)), _) => { ui.label(RichText::new(format!("Listen kunne ikke hentes. {e}")).color(RED)); again = button(ui, "Prøv igen", Look::Plain, true).clicked(); }
            (Some(Ok(list)), Some(picks)) => {
                let mut groups: Vec<&str> = vec![];
                for o in list { if !groups.contains(&o.feature().group) { groups.push(o.feature().group); } }
                let mc = &self.welcome.asked;
                let mut show = |ui: &mut Ui, group: &str| {
                    heading(ui, group, INK);
                    for o in list.iter().filter(|o| o.feature().group == group) {
                        let f = o.feature();
                        let mut on = o.ok && picks.contains(f.id);
                        let about = if !o.ok { format!("Findes ikke til Minecraft {mc}.") } else if f.note.is_empty() { f.about.into() } else { format!("{} {}", f.about, f.note) };
                        if choice(ui, &mut on, f.name, "", &about, o.ok) { if on { picks.insert(f.id); } else { picks.remove(f.id); } }
                    }
                    ui.add_space(12.0);
                };
                if ui.available_width() > 680.0 {
                    ui.spacing_mut().item_spacing.x = 28.0;
                    ui.columns(2, |c| for (n, g) in groups.iter().enumerate() { show(&mut c[if n == 1 { 1 } else { 0 }], g); });
                } else { for g in groups { show(ui, g); } }
            }
            _ => hint(ui, &if self.welcome.mc.is_empty() { "Henter versionslisten...".to_string() } else { format!("Ser efter mods til Minecraft {}...", self.welcome.mc) }),
        }
        if again { self.load_offers(); }
    }

    fn dialogs(&mut self, ctx: &Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut close = false;
        let mut then: Option<Box<dyn FnOnce(&mut App)>> = None;
        let inst = self.current();
        let account = self.eng.state().account.as_ref().map(|a| a.name.clone());
        let title = match &d {
            Dialog::Create { .. } => "Ny instans".into(),
            Dialog::Rename { .. } => format!("Omdøb {}", inst.as_ref().map_or("", |i| &i.name)),
            Dialog::Add { plan, .. } => format!("Tilføj {}?", plan.title),
            Dialog::Login { .. } => account.clone().unwrap_or("Log ind".into()),
            Dialog::Ask { what, .. } => match what { Ask::Delete => format!("Slet {}?", inst.as_ref().map_or("", |i| &i.name)), Ask::Export => "Eksportér som modpack".into(), Ask::Restore(_) => "Gendan kopien?".into(), Ask::DeleteBackup(_) => "Slet kopien?".into() },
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
                            for x in &plan.items { ui.horizontal_wrapped(|ui| { ui.label(bold("+").color(PATINA)); ui.label(bold(x.title.as_str()).color(INK)); ui.label(dim(x.what.as_str())); }); }
                            for n in &plan.notes { ui.add_space(4.0); ui.add(Label::new(RichText::new(n.as_str()).color(AMBER)).wrap()); }
                        });
                        hint(ui, "Launcheren tager en kopi først, så du kan fortryde. Verdener røres ikke.");
                        ui.horizontal(|ui| {
                            if button(ui, "Tilføj", Look::Primary, true).clicked() {
                                close = true;
                                let (plan, basis) = (plan.clone(), basis.clone());
                                then = Some(Box::new(move |a| { let text = format!("{} er tilføjet.", plan.title); a.act_then(move |e, id| e.add_found(id, &plan, &basis), move |a, snap| a.undo = Some((snap, text))); }));
                            }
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
                    Dialog::Create { name, mc, fabric, all, error } => {
                        field(ui, "Navn", name, "Fx Overlevelse", 442.0);
                        let keep = mc.clone();
                        versions_box(ui, "ny-mc", &self.versions, mc, Some(&keep), *all, 442.0);
                        ui.horizontal(|ui| { check(ui, all, "Vis også snapshots og gamle versioner", true); ui.label(dim("Vis også snapshots og gamle versioner")); });
                        loader_box(ui, "ny-loader", fabric, 442.0);
                        if error.is_empty() { error.clone_from(&self.versions_error); }
                        if !error.is_empty() { ui.label(RichText::new(error.as_str()).color(RED)); }
                        ui.horizontal(|ui| {
                            if button(ui, "Opret instans", Look::Primary, true).clicked() {
                                match self.eng.create_instance(&Input { name: name.clone(), mc: mc.clone(), fabric: *fabric, ..Default::default() }) {
                                    Ok(i) => { close = true; then = Some(Box::new(move |a| { a.tab = Tab::Overview; a.select(&i.id); })); }
                                    Err(e) => *error = e,
                                }
                            }
                            close |= button(ui, "Annullér", Look::Plain, true).clicked();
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
                        } else { hint(ui, "Du skal bruge en Microsoft-konto, der ejer Minecraft: Java Edition. Du får en kode, som du skriver på Microsofts egen side. Launcheren ser aldrig din adgangskode."); }
                        if !error.is_empty() { ui.add(Label::new(RichText::new(error.as_str()).color(RED)).wrap()); }
                        ui.horizontal(|ui| {
                            if account.is_some() { if button(ui, "Log ud", Look::Danger, true).clicked() { if let Err(e) = self.eng.logout() { *error = e; } else { close = true; } } }
                            else if code.is_none() && button(ui, if *busy { "Henter kode..." } else { "Log ind med Microsoft" }, Look::Primary, !*busy).clicked() { then = Some(Box::new(|a| a.start_login())); }
                            close |= button(ui, "Luk", Look::Plain, true).clicked();
                        });
                    }
                    Dialog::Ask { what, check: on } => {
                        let (text, yes, look, extra) = match what {
                            Ask::Delete => ("Verdener og mods flyttes til papirkurven, så du kan hente dem tilbage derfra. Instansens sikkerhedskopier slettes for altid.".into(), "Slet instans", Look::Danger, None),
                            Ask::Export => ("Pakken (.mrpack) kan åbnes i blandt andet Prism Launcher og Modrinth App. Config-filer følger med, så tjek dem for private oplysninger, før du deler.".into(), "Vælg placering", Look::Primary, Some("Tag verdener med")),
                            Ask::DeleteBackup(b) => (format!("Kopien fra {} kan ikke hentes tilbage.", ago(b.at)), "Slet kopi", Look::Danger, None),
                            Ask::Restore(b) => {
                                let older = if inst.as_ref().is_some_and(|i| i.mc != b.mc) { format!(" Instansen skifter til Minecraft {}. Verdener, der er åbnet i en nyere version, kan blive ødelagt, hvis de ikke gendannes med.", b.mc) } else { String::new() };
                                (format!("Mods, config og indstillinger bliver som {}. Det nuværende gemmes som en ny kopi først.{older}", ago(b.at)), "Gendan", Look::Primary, (b.worlds > 0).then_some("Sæt også verdenerne tilbage"))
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
        if close || modal.should_close() { self.close_dialog(); }
        if let Some(f) = then { f(self); }
    }

    fn confirmed(&mut self, what: Ask, on: bool) {
        match what {
            Ask::DeleteBackup(b) => self.act(move |e, id| e.delete_backup(id, &b.id).map(|_| String::new())),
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
                    if a.current().is_some() { return; }
                    match a.instances().first() { Some(i) => { let id = i.id.clone(); a.select(&id); } None => { a.selected = None; a.open_welcome(); } }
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
    }
}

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
fn suggestion(ui: &mut Ui, on: &mut bool, key: &str, name: &str, right: &str, why: &str) -> bool {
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
    let w = line(ui, text, name, bold_font(SIZE), INK);
    let short = why.split_inclusive(". ").next().unwrap_or("").trim();
    if !open && text.width() - w > 120.0 { line(ui, Rect::from_min_max(text.min + vec2(w + 14.0, 0.0), text.max), short, font(13.0), DIM); }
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

fn side_title(ui: &mut Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    line(ui, rect.translate(vec2(14.0, 0.0)), text, font(12.5), DIM);
}

fn count(n: u64) -> String {
    if n >= 1_000_000 { return format!("{:.1} mio.", n as f64 / 1e6).replace('.', ",").replace(" mio,", " mio."); }
    if n >= 1000 { format!("{}.{:03}", n / 1000, n % 1000) } else { n.to_string() }
}

fn describe(i: &Instance) -> String { format!("{}{}", i.mc, if i.fabric() { " med Fabric" } else { "" }) }

/// En række med streg over. Indholdet lægges i en vandret opstilling oven på rækken.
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
fn choice(ui: &mut Ui, on: &mut bool, name: &str, right: &str, about: &str, enabled: bool) -> bool {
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
    if !right.is_empty() {
        let mut job = text::LayoutJob::simple_singleline(right.into(), font(SIZE), PATINA);
        job.wrap = text::TextWrapping::truncate_at_width((at.width() - w - 16.0).max(0.0));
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

fn versions_box(ui: &mut Ui, id: &str, all: &[(String, bool)], value: &mut String, keep: Option<&str>, snapshots: bool, width: f32) {
    ui.vertical(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(dim("Minecraft-version"));
        let list: Vec<&str> = keep.filter(|k| !all.iter().any(|v| v.0 == *k)).into_iter().chain(all.iter().filter(|v| snapshots || v.1 || keep == Some(v.0.as_str())).map(|v| v.0.as_str())).filter(|v| !v.is_empty()).collect();
        ComboBox::from_id_salt(id).width(width).height(320.0).selected_text(value.as_str()).show_ui(ui, |ui| {
            // Listen kan være på flere hundrede, så kun de synlige bliver tegnet.
            let h = ui.spacing().interact_size.y;
            ScrollArea::vertical().max_height(300.0).show_rows(ui, h, list.len(), |ui, rows| for v in &list[rows] { ui.selectable_value(value, v.to_string(), *v); });
        });
    });
}

fn loader_box(ui: &mut Ui, id: &str, fabric: &mut bool, width: f32) {
    ui.vertical(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(dim("Mods"));
        ComboBox::from_id_salt(id).width(width).selected_text(if *fabric { "Fabric" } else { "Uden mods" }).show_ui(ui, |ui| { ui.selectable_value(fabric, false, "Uden mods"); ui.selectable_value(fabric, true, "Fabric"); });
    });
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

        // En halv gendannelse ville efterlade instansen i stykker.
        if ctx.input(|i| i.viewport().close_requested()) && (self.eng.working() || self.welcome.making) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.notice = "Launcheren er ved at ændre filer. Luk den om et øjeblik.".into();
        }
        if self.dialog.is_none() && !self.welcome.open {
            for ((tab, _), key) in TABS.iter().zip([Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]) {
                if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key)) { self.show_tab(*tab); }
            }
        }
        SidePanel::left("instanser").exact_width(236.0).resizable(false).frame(Frame::new().fill(PANEL)).show_separator_line(true).show(ctx, |ui| self.sidebar(ui));
        CentralPanel::default().frame(Frame::new().fill(PAPER)).show(ctx, |ui| match self.current() {
            Some(i) if !self.welcome.open => self.view(ui, &i),
            _ => self.welcome_page(ui),
        });
        self.dialogs(ctx);
    }

    fn on_exit(&mut self) { self.eng.cancel_login(); } // spillet kører videre i sin egen proces
}

