//! Ny instans, ét spørgsmål ad gangen: navn, version, mods. Fylder hele vinduet, til den er færdig eller annulleret.
use super::*;
use stenhugger::{catalog, names};

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Stage { #[default] Name, Version, Mods }

#[derive(Default)]
pub struct Welcome {
    pub open: bool, pub stage: Stage, pub name: String, pub mc: String,
    /// Terningen: hvornår den blev kastet, hvor mange gange den er vendt siden, og hvad den viser.
    pub rolled: Option<Instant>, turns: u128, face: u8,
    /// Alle familier af versioner, og listen med snapshots.
    pub older: bool, pub snapshots: bool,
    pub picks: Option<HashSet<&'static str>>,
    /// Versionen, der er spurgt om, og svaret, når det kommer.
    pub asked: String, pub offers: Option<Res<Vec<Offer>>>,
    /// Søgningen i hele Modrinth, versionen den gælder, og det, der er valgt fra den.
    pub find: Finder, found_for: String, pub extras: Vec<Hit>,
    pub making: bool, pub progress: Arc<Mutex<(u64, u64)>>, cancel: Cancel, run: u64, pub error: String,
    focus: bool,
}

const ROLL: Duration = Duration::from_millis(700);
const WIDE: f32 = 860.0;

/// "1.21.11" hører til "1.21", og "26.4.1" til "26.4".
fn family(v: &str) -> &str { v.match_indices('.').nth(1).map_or(v, |(i, _)| &v[..i]) }

impl App {
    pub fn open_welcome(&mut self) {
        if self.welcome.making { return; }
        self.welcome = Welcome { open: true, mc: self.newest(), face: 5, focus: true, run: self.welcome.run + 1, ..Default::default() };
    }

    /// Lukker det hele, også midt i en hentning. Motoren rydder selv op efter sig.
    pub fn cancel_welcome(&mut self) {
        self.welcome.cancel.stop();
        self.welcome = Welcome { run: self.welcome.run + 1, ..Default::default() };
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

    pub fn search_library(&mut self, more: bool) {
        let (mc, run) = (self.welcome.mc.clone(), self.welcome.run);
        self.welcome.found_for = mc.clone();
        let f = &mut self.welcome.find;
        let (seq, query, offset, searched) = f.begin(more);
        self.job(move |_| catalog::search(&query, &mc, Shelf::Mods, offset), move |a, r| {
            if a.welcome.run == run && a.welcome.find.seq == seq { a.welcome.find.answer(r, offset, searched); }
        });
    }

    pub fn create_starter(&mut self) {
        let ids: Vec<String> = self.chosen().iter().map(|o| o.feature().id.to_string()).collect();
        let hud = self.chosen().iter().any(|o| o.feature().group == ON_SCREEN);
        let w = &mut self.welcome;
        w.making = true;
        w.error.clear();
        w.progress = Arc::default();
        w.cancel = Cancel::new();
        let (name, mc, extras, run) = (w.name.clone(), w.mc.clone(), w.extras.clone(), w.run);
        let (progress, cancel, ctx) = (w.progress.clone(), w.cancel.clone(), self.ctx.clone());
        self.creating += 1;
        self.job(move |e| {
            let r = e.create_starter(&name, &mc, &ids, &extras, &cancel, &|d, t| { *progress.lock().unwrap() = (d, t); ctx.request_repaint(); });
            // Annulleret i samme øjeblik, den blev færdig.
            match r { Ok(i) if cancel.stopped() => { let _ = e.delete_instance(&i.id); Err(ABORTED.into()) } r => r }
        }, move |a, r| {
            a.creating -= 1;
            if a.welcome.run != run { return; }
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

    /* ---------- Tegning ---------- */

    pub fn welcome_page(&mut self, ui: &mut Ui) {
        if self.welcome.making { return self.making_page(ui); }
        // Listen til den nyeste version hentes, mens navnet bliver skrevet. Ved versionsvalget ventes der på et valg.
        let w = &self.welcome;
        if w.mc != w.asked && !w.mc.is_empty() && w.stage != Stage::Version { self.load_offers(); }
        TopBottomPanel::bottom("ny-bund").exact_height(64.0).frame(Frame::new().fill(PANEL)).show_separator_line(false).show_inside(ui, |ui| self.steps_bar(ui));
        CentralPanel::default().frame(Frame::new().fill(PAPER)).show_inside(ui, |ui| match self.welcome.stage {
            Stage::Name => self.name_page(ui),
            Stage::Version => self.version_page(ui),
            Stage::Mods => self.library_page(ui),
        });
    }

    fn go(&mut self, stage: Stage) { self.welcome.stage = stage; self.welcome.focus = true; self.welcome.error.clear(); }

    /// Annullér til venstre på alle trin, og videre til højre, hvor startknappen ellers sidder.
    fn steps_bar(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        hline(ui, rect);
        let stage = self.welcome.stage;
        ui.allocate_new_ui(UiBuilder::new().max_rect(rect.shrink2(vec2(24.0, 11.0))), |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (text, ready) = match stage {
                    Stage::Name => ("Videre", !self.welcome.name.trim().is_empty() && self.welcome.rolled.is_none()),
                    Stage::Version => ("Videre", !self.welcome.mc.is_empty()),
                    Stage::Mods => ("Opret instans", matches!(self.welcome.offers, Some(Ok(_)))),
                };
                if sized_button(ui, text, Look::Primary, ready, 16.0, vec2(if stage == Stage::Mods { 168.0 } else { 136.0 }, 42.0)).clicked() { match stage { Stage::Name => self.go(Stage::Version), Stage::Version => self.go(Stage::Mods), Stage::Mods => self.create_starter() } }
                if stage != Stage::Name && sized_button(ui, "Tilbage", Look::Plain, true, SIZE, vec2(104.0, 42.0)).clicked() { self.go(if stage == Stage::Mods { Stage::Version } else { Stage::Name }); }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if sized_button(ui, "Annullér", Look::Plain, true, SIZE, vec2(112.0, 42.0)).clicked() { return self.cancel_welcome(); }
                    ui.add_space(8.0);
                    if !self.welcome.error.is_empty() { ui.add(Label::new(RichText::new(&self.welcome.error).color(RED)).wrap()); return; }
                    if stage == Stage::Mods { ui.add(Label::new(dim(self.summary())).truncate()).on_hover_text(self.summary()); } else { ui.label(dim(format!("{}/3", stage as u8 + 1))); }
                });
            });
        });
    }

    fn summary(&self) -> String {
        let mut mods: Vec<&str> = vec![];
        for m in self.chosen().into_iter().flat_map(|o| &o.mods).chain(self.welcome.extras.iter().map(|h| &h.title)) { if !mods.contains(&m.as_str()) { mods.push(m); } }
        if !matches!(self.welcome.offers, Some(Ok(_))) { "3/3".into() } else if mods.is_empty() { "3/3  Ingen mods, bare Minecraft".into() } else { format!("3/3  Fabric og {} {}: {}", mods.len(), if mods.len() == 1 { "mod" } else { "mods" }, mods.join(", ")) }
    }

    fn roll(&mut self) { self.welcome.rolled = Some(Instant::now()); self.welcome.turns = 0; }

    fn name_page(&mut self, ui: &mut Ui) {
        let angle = match self.welcome.rolled {
            Some(at) => {
                let t = (at.elapsed().as_secs_f32() / ROLL.as_secs_f32()).min(1.0);
                // Terningen falder til ro: den skifter side hurtigt først og langsommere til sidst.
                let turns = (12.0 * (1.0 - (1.0 - t).powi(2))) as u128 + 1;
                if turns != self.welcome.turns {
                    self.welcome.turns = turns;
                    self.welcome.face = names::die();
                    let used: Vec<String> = self.eng.state().instances.iter().map(|i| i.name.clone()).chain([self.welcome.name.clone()]).collect();
                    self.welcome.name = names::random(|n| used.iter().any(|u| u == n));
                }
                if t >= 1.0 { self.welcome.rolled = None; }
                ui.ctx().request_repaint();
                (1.0 - t).powi(2) * std::f32::consts::TAU * 1.5
            }
            None => 0.0,
        };
        let all = ui.max_rect();
        let width = (all.width() - 48.0).min(560.0);
        let area = Rect::from_center_size(all.center() - vec2(0.0, 16.0), vec2(width, 150.0));
        ui.allocate_new_ui(UiBuilder::new().max_rect(area), |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 0.0; ui.label(bold("$ ").size(26.0).color(PATINA)); ui.label(bold("Skriv noget sejt").size(26.0).color(INK)); });
            ui.label(dim("Det bliver navnet på din instans. Tom for idéer? Slå med terningen."));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let edit = TextEdit::singleline(&mut self.welcome.name).font(bold_font(22.0)).char_limit(40).desired_width(width - 58.0 - 16.0 - 24.0).margin(Margin::symmetric(12, 14)).text_color(INK).hint_text(RichText::new("Navn").font(font(22.0)).color(DIM));
                let r = ui.add(edit);
                r.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Navn på instansen"));
                if std::mem::take(&mut self.welcome.focus) { r.request_focus(); }
                if r.changed() { self.welcome.rolled = None; }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if die(ui, self.welcome.face, angle, 58.0).on_hover_text("Find på et tilfældigt navn").clicked() { self.roll(); }
                if enter && !self.welcome.name.trim().is_empty() && self.welcome.rolled.is_none() { self.go(Stage::Version); }
            });
        });
    }

    fn version_page(&mut self, ui: &mut Ui) {
        column(ui, "ny-version", |ui| {
            title(ui, "Hvilken version?");
            if self.versions.is_empty() {
                if self.versions_error.is_empty() { hint(ui, "Henter versionslisten..."); }
                else { ui.label(RichText::new(&self.versions_error).color(RED)); if button(ui, "Prøv igen", Look::Plain, true).clicked() { self.versions_error.clear(); self.load_versions(); } }
                return;
            }
            hint(ui, "Den kan ikke ændres bagefter. Skal du ind på en server, så vælg samme version som den.");
            ui.add_space(4.0);
            if self.welcome.snapshots { return self.all_versions(ui); }
            let mut families: Vec<(&str, Vec<&str>)> = vec![];
            for (v, _) in self.versions.iter().filter(|v| v.1) {
                match families.iter_mut().find(|f| f.0 == family(v)) { Some(f) => f.1.push(v), None => families.push((family(v), vec![v])) }
            }
            let families: Vec<(String, Vec<String>)> = families.into_iter().map(|(f, l)| (f.into(), l.into_iter().map(String::from).collect())).collect();
            let mine = family(&self.welcome.mc).to_string();
            let columns = if ui.available_width() > 700.0 { 4 } else { 3 };
            // Den valgte skal kunne ses, også når den er gammel.
            let shown = if self.welcome.older || families.iter().position(|f| f.0 == mine).is_some_and(|n| n >= 12) { families.len() } else { 12 };
            let width = (ui.available_width() - 10.0 * (columns - 1) as f32) / columns as f32;
            for part in families[..shown.min(families.len())].chunks(columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (f, list) in part {
                        let on = *f == mine;
                        let (rect, r) = hit(ui, vec2(width, 62.0), &format!("Minecraft {f}"), Some(on));
                        ui.painter().rect(rect, 0.0, if on { CHOSEN } else if r.hovered() { HOVER } else { LIFT }, Stroke::new(1.0_f32, if on { COPPER } else { LINE }), StrokeKind::Inside);
                        let pic = Rect::from_min_size(rect.min + vec2(12.0, 13.0), vec2(36.0, 36.0));
                        ui.painter().image(self.block(&format!("version-{f}")), pic, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        let at = Rect::from_min_max(pos2(pic.right() + 12.0, rect.top() + 9.0), pos2(rect.right() - 8.0, rect.top() + 33.0));
                        line(ui, at, f, bold_font(18.0), INK);
                        line(ui, Rect::from_min_max(at.left_bottom(), pos2(at.right(), rect.bottom() - 9.0)), &if list.len() == 1 { "1 udgave".into() } else { format!("{} udgaver", list.len()) }, font(12.5), DIM);
                        if r.clicked() { self.welcome.mc = list[0].clone(); }
                    }
                });
                if let Some((_, list)) = part.iter().find(|p| p.0 == mine).filter(|p| p.1.len() > 1) {
                    if let Some(n) = flow(ui, list, |n| list[n] == self.welcome.mc) { self.welcome.mc = list[n].clone(); }
                    ui.add_space(4.0);
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                if shown < families.len() && link(ui, "Vis ældre versioner").clicked() { self.welcome.older = true; }
                if link(ui, "Vis snapshots og de allerførste").clicked() { self.welcome.snapshots = true; }
            });
        });
    }

    fn all_versions(&mut self, ui: &mut Ui) {
        if link(ui, "Vis kun de færdige versioner").clicked() {
            self.welcome.snapshots = false;
            if !self.versions.iter().any(|v| v.1 && v.0 == self.welcome.mc) { self.welcome.mc = self.newest(); }
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        // Listen er på flere hundrede, så kun de synlige bliver tegnet.
        ScrollArea::vertical().id_salt("snapshots").max_height((ui.ctx().screen_rect().height() - 260.0).max(160.0)).auto_shrink(false).show_rows(ui, 32.0, self.versions.len(), |ui, rows| for (v, release) in self.versions[rows].iter() {
            let on = *v == self.welcome.mc;
            let (rect, r) = hit(ui, vec2(ui.available_width(), 32.0), v, Some(on));
            if on || r.hovered() { ui.painter().rect_filled(rect, 0.0, if on { CHOSEN } else { LIFT }); }
            hline(ui, rect);
            let w = line(ui, rect.shrink2(vec2(10.0, 0.0)), v, bold_font(SIZE), if on { COPPER } else { INK });
            if !release { line(ui, rect.translate(vec2(w + 22.0, 0.0)), "ikke en færdig version", font(13.0), DIM); }
            if r.clicked() { self.welcome.mc = v.clone(); }
        });
    }

    fn library_page(&mut self, ui: &mut Ui) {
        if self.welcome.found_for != self.welcome.mc {
            // Valg til en anden version findes måske ikke til denne.
            self.welcome.extras.clear();
            self.welcome.find = Finder { seq: self.welcome.find.seq, ..Default::default() };
            self.search_library(false);
        }
        let (mut again, mut more) = (false, false);
        column(ui, "ny-mods", |ui| {
            title(ui, "Hvad skal med?");
            let f = &mut self.welcome.find;
            let r = ui.add(TextEdit::singleline(&mut f.query).desired_width(f32::INFINITY).hint_text(format!("Søg i alle mods til Minecraft {} på Modrinth", self.welcome.mc)).margin(Margin::symmetric(10, 8)).text_color(INK));
            (again, _) = (f.typing(ui, &r), std::mem::take(&mut self.welcome.focus));
            let searching = !f.query.trim().is_empty();
            if !self.welcome.extras.is_empty() {
                let names: Vec<String> = self.welcome.extras.iter().map(|h| format!("{}  x", h.title)).collect();
                ui.label(dim("Valgt fra Modrinth. Tryk på en for at fjerne den igen:"));
                if let Some(n) = flow(ui, &names, |_| true) { self.welcome.extras.remove(n); }
                for h in self.welcome.extras.iter().filter(|h| h.downloads < 1000) { ui.add(Label::new(RichText::new(format!("{} er kun hentet {} gange. Tag den kun med, hvis du stoler på {}.", h.title, h.downloads, if h.author.is_empty() { "udgiveren" } else { &h.author })).color(AMBER)).wrap()); }
            }
            if !searching {
                hint(ui, "Vi har krydset vores favoritter af. Du kan altid tilføje og fjerne mods senere.");
                ui.add_space(4.0);
                self.offers(ui);
                heading(ui, "Hele Modrinth", INK);
            }
            let w = &mut self.welcome;
            if !w.find.error.is_empty() { ui.add(Label::new(RichText::new(&w.find.error).color(RED)).wrap()); if button(ui, "Prøv igen", Look::Plain, true).clicked() { again = true; } }
            hint(ui, &match w.find.total {
                _ if w.find.busy && w.find.hits.is_empty() => "Søger...".into(),
                Some((0, _)) => format!("Ingen mods passer til søgningen og Minecraft {}.", w.mc),
                Some((1, true)) => "1 resultat.".into(),
                Some((n, true)) => format!("{} mods passer til søgningen.", count(n)),
                Some((n, false)) => format!("{} mods at vælge imellem. De mest hentede står øverst.", count(n)),
                None => String::new(),
            });
            ui.spacing_mut().item_spacing.y = 0.0;
            for h in &w.find.hits {
                let at = w.extras.iter().position(|x| x.project == h.project);
                let (rect, r) = hit(ui, vec2(ui.available_width(), 56.0), &h.title, Some(at.is_some()));
                if r.hovered() { ui.painter().rect_filled(rect, 0.0, PANEL); }
                hline(ui, rect);
                draw_check(ui, Rect::from_min_size(rect.min + vec2(6.0, 10.0), vec2(16.0, 16.0)), at.is_some(), true);
                hit_text(ui, Rect::from_min_max(rect.min + vec2(34.0, 8.0), pos2(rect.right() - 8.0, rect.top() + 28.0)), h);
                if r.clicked() { match at { Some(n) => { w.extras.remove(n); } None => w.extras.push(h.clone()) } }
            }
            if w.find.more && !w.find.hits.is_empty() { ui.add_space(10.0); more = button(ui, if w.find.busy { "Henter..." } else { "Vis flere" }, Look::Plain, !w.find.busy).clicked(); }
        });
        if again || more { self.search_library(more && !again); }
    }

    fn offers(&mut self, ui: &mut Ui) {
        let mut again = false;
        match (&self.welcome.offers, &mut self.welcome.picks) {
            (Some(Err(e)), _) => { ui.label(RichText::new(format!("Vores favoritter kunne ikke hentes. {e}")).color(RED)); again = button(ui, "Prøv igen", Look::Plain, true).clicked(); }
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
                    ui.scope(|ui| { ui.spacing_mut().item_spacing.x = 28.0; ui.columns(2, |c| for (n, g) in groups.iter().enumerate() { show(&mut c[if n == 1 { 1 } else { 0 }], g); }); });
                } else { for g in groups { show(ui, g); } }
            }
            _ => hint(ui, &format!("Ser efter vores favoritter til Minecraft {}...", self.welcome.mc)),
        }
        if again { self.load_offers(); }
    }

    fn making_page(&mut self, ui: &mut Ui) {
        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, PAPER);
        let (d, t) = *self.welcome.progress.lock().unwrap();
        let area = Rect::from_center_size(all.center() - vec2(0.0, 10.0), vec2((all.width() - 48.0).min(560.0), 170.0));
        let pic = Rect::from_min_size(area.min, vec2(96.0, 96.0));
        ui.painter().image(self.block(&format!("version-{}", family(&self.welcome.mc))), pic, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let text = Rect::from_min_size(pic.right_top() + vec2(22.0, 4.0), vec2(area.width() - 118.0, 32.0));
        line(ui, text, &format!("Bygger {}", self.welcome.name.trim()), bold_font(22.0), INK);
        line(ui, text.translate(vec2(0.0, 32.0)), &if t > 0 { format!("Henter mods, {} af {}", mb(d), mb(t)) } else { "Finder de rigtige udgaver...".into() }, font(SIZE), DIM);
        if t > 0 { line(ui, text.translate(vec2(0.0, 58.0)), &meter(d as f64 / t as f64, 40), font(SIZE), PATINA); }
        ui.allocate_new_ui(UiBuilder::new().max_rect(Rect::from_min_size(pos2(text.left(), pic.bottom() + 20.0), vec2(200.0, 42.0))), |ui| if sized_button(ui, "Annullér", Look::Plain, true, SIZE, vec2(136.0, 42.0)).clicked() { self.cancel_welcome(); });
    }

    /// Når den sidste instans er væk, eller den første blev annulleret.
    pub fn empty_page(&mut self, ui: &mut Ui) {
        let area = Rect::from_center_size(ui.max_rect().center(), vec2(420.0, 120.0));
        ui.allocate_new_ui(UiBuilder::new().max_rect(area), |ui| {
            title(ui, "Ingen instanser endnu");
            hint(ui, "En instans er dit eget Minecraft med version, mods og verdener for sig.");
            ui.add_space(8.0);
            if sized_button(ui, "Ny instans", Look::Primary, true, 16.0, vec2(136.0, 42.0)).clicked() { self.open_welcome(); }
        });
    }
}

fn title(ui: &mut Ui, text: &str) { ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 0.0; ui.label(bold("$ ").size(22.0).color(PATINA)); ui.label(bold(text).size(22.0).color(INK)); }); }

/// Knapper i så mange rækker, der er brug for. Giver den, der blev trykket på.
fn flow(ui: &mut Ui, texts: &[String], on: impl Fn(usize) -> bool) -> Option<usize> {
    let (room, gap) = (ui.available_width(), 8.0);
    let mut rows: Vec<Vec<(usize, f32)>> = vec![vec![]];
    let mut used = 0.0;
    for (n, t) in texts.iter().enumerate() {
        let width = (ui.fonts(|f| f.layout_no_wrap(t.clone(), bold_font(SIZE), INK).size().x) + 26.0).min(room);
        if used + width > room && used > 0.0 { rows.push(vec![]); used = 0.0; }
        used += width + gap;
        rows.last_mut().unwrap().push((n, width));
    }
    let mut hit = None;
    for row in rows {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (n, width) in row { if sized_button(ui, &texts[n], if on(n) { Look::Accent } else { Look::Plain }, true, SIZE, vec2(width, 28.0)).clicked() { hit = Some(n); } }
        });
    }
    hit
}

/// Indholdet i en spalte midt i vinduet, som kan rulles.
fn column(ui: &mut Ui, id: &str, f: impl FnOnce(&mut Ui)) {
    ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
        let width = (ui.available_width() - 48.0).min(WIDE);
        let side = (ui.available_width() - width) / 2.0;
        ui.add_space(28.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(side);
            ui.vertical(|ui| { ui.set_width(width); ui.spacing_mut().item_spacing = vec2(8.0, 10.0); f(ui); });
        });
        ui.add_space(28.0);
    });
}

/// En terning, der kan trykkes på. Øjnene er firkantede som resten af launcheren.
fn die(ui: &mut Ui, face: u8, angle: f32, size: f32) -> Response {
    let (rect, r) = hit(ui, vec2(size, size), "Slå med terningen", None);
    let turn = emath::Rot2::from_angle(angle);
    let square = |at: Vec2, half: f32| [vec2(-half, -half), vec2(half, -half), vec2(half, half), vec2(-half, half)].map(|c| rect.center() + turn * (at + c)).to_vec();
    let half = size * 0.5 - 4.0;
    ui.painter().add(Shape::convex_polygon(square(Vec2::ZERO, half), if r.hovered() { Color32::WHITE } else { INK }, Stroke::NONE));
    let d = half * 0.52;
    let spots: &[(f32, f32)] = match face {
        1 => &[(0.0, 0.0)],
        2 => &[(-1.0, -1.0), (1.0, 1.0)],
        3 => &[(-1.0, -1.0), (0.0, 0.0), (1.0, 1.0)],
        4 => &[(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)],
        5 => &[(-1.0, -1.0), (1.0, -1.0), (0.0, 0.0), (-1.0, 1.0), (1.0, 1.0)],
        _ => &[(-1.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (1.0, 1.0)],
    };
    for (x, y) in spots { ui.painter().add(Shape::convex_polygon(square(vec2(x * d, y * d), size * 0.075), PANEL, Stroke::NONE)); }
    r
}
