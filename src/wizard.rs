//! Ny instans, ét spørgsmål ad gangen: navn, version og mod-loader. Fylder hele vinduet, til den er færdig eller annulleret.
use super::*;
use stenhugger::engine::Input;
use stenhugger::names;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Stage { #[default] Name, Version, Loader }

#[derive(Default)]
pub struct Welcome {
    pub open: bool, pub stage: Stage, pub name: String, pub mc: String,
    /// Terningen: hvornår den blev kastet, hvor mange gange den er vendt siden, og hvad den viser.
    pub rolled: Option<Instant>, turns: u128, face: u8,
    pub snapshots: bool,
    pub loader: Loader,
    pub error: String,
    focus: bool,
}

const ROLL: Duration = Duration::from_millis(700);

impl App {
    pub fn open_welcome(&mut self) { self.welcome = Welcome { open: true, mc: self.newest(), face: 5, focus: true, loader: Loader::Fabric, ..Default::default() }; }
    pub fn cancel_welcome(&mut self) { self.welcome = Welcome::default(); }

    /// Om loaderen findes til den valgte version. Kendes listen ikke endnu, får man lov at vælge den.
    fn offers(&self, l: Loader) -> bool {
        match l { Loader::None => return true, Loader::Fabric => &self.fabric_versions, Loader::Forge => &self.forge_versions }.as_ref().is_none_or(|v| v.contains(&self.welcome.mc))
    }
    /// Den valgte loader, eller den første, der findes til versionen.
    fn loader(&self) -> Loader { [self.welcome.loader, Loader::Fabric, Loader::Forge].into_iter().find(|l| self.offers(*l)).unwrap_or_default() }

    /// Opretter instansen og viser den.
    pub fn create(&mut self) {
        let memory_mb = self.eng.hardware_now().map_or(0, |h| recommend_memory("", h.ram_mb, 0));
        let loader = self.loader();
        match self.eng.create_instance(&Input { name: self.welcome.name.clone(), mc: self.welcome.mc.clone(), memory_mb, loader, ..Default::default() }) {
            Ok(i) => {
                // Næste skridt er mods, så dér åbner den.
                self.tab = match loader { Loader::Fabric => Tab::Perf, Loader::Forge => Tab::Mods, Loader::None => Tab::Overview };
                self.select(&i.id);
                self.notice = match loader { Loader::None => format!("{} er klar.", i.name), Loader::Fabric => format!("{} er klar. Vælg et preset her, eller find selv mods under Mods.", i.name), Loader::Forge => format!("{} er klar. Nu kan du finde mods til den.", i.name) };
            }
            Err(e) => self.welcome.error = e,
        }
    }

    /* ---------- Tegning ---------- */

    pub fn welcome_page(&mut self, ui: &mut Ui) {
        TopBottomPanel::bottom("ny-bund").exact_height(64.0).frame(Frame::new().fill(PANEL)).show_separator_line(false).show_inside(ui, |ui| self.steps_bar(ui));
        CentralPanel::default().frame(Frame::new().fill(PAPER)).show_inside(ui, |ui| match self.welcome.stage {
            Stage::Name => self.name_page(ui),
            Stage::Version => self.version_page(ui),
            Stage::Loader => self.loader_page(ui),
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
                    Stage::Loader => ("Opret instans", true),
                };
                if sized_button(ui, text, Look::Primary, ready, 16.0, vec2(if stage == Stage::Loader { 168.0 } else { 136.0 }, 42.0)).clicked() { match stage { Stage::Name => self.go(Stage::Version), Stage::Version => self.go(Stage::Loader), Stage::Loader => self.create() } }
                if stage != Stage::Name && sized_button(ui, "Tilbage", Look::Plain, true, SIZE, vec2(104.0, 42.0)).clicked() { self.go(if stage == Stage::Loader { Stage::Version } else { Stage::Name }); }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if sized_button(ui, "Annullér", Look::Plain, true, SIZE, vec2(112.0, 42.0)).clicked() { return self.cancel_welcome(); }
                    ui.add_space(8.0);
                    if !self.welcome.error.is_empty() { ui.add(Label::new(RichText::new(&self.welcome.error).color(RED)).wrap()); return; }
                    ui.label(dim(format!("{}/3", stage as u8 + 1)));
                });
            });
        });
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
        let all = ui.max_rect();
        let width = (all.width() - 48.0).min(560.0);
        let area = Rect::from_center_size(all.center() - vec2(0.0, 16.0), vec2(width, 180.0));
        ui.allocate_new_ui(UiBuilder::new().max_rect(area), |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            title(ui, "Hvilken version?");
            if self.versions.is_empty() {
                if self.versions_error.is_empty() { hint(ui, "Henter versionslisten..."); }
                else { ui.add(Label::new(RichText::new(&self.versions_error).color(RED)).wrap()); if button(ui, "Prøv igen", Look::Plain, true).clicked() { self.versions_error.clear(); self.load_versions(); } }
                return;
            }
            hint(ui, "Vælg den samme som din server. Kan ikke ændres bagefter.");
            ui.add_space(4.0);
            let list: Vec<&str> = self.versions.iter().filter(|v| self.welcome.snapshots || v.1).map(|v| v.0.as_str()).collect();
            let mc = &mut self.welcome.mc;
            // Listen skal kunne være under feltet, også i et lille vindue.
            let room = (ui.ctx().screen_rect().bottom() - ui.cursor().top() - 46.0 - 76.0).clamp(90.0, 280.0);
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 46.0;
                ComboBox::from_id_salt("ny-version").width(width).height(room + 20.0).selected_text(RichText::new(mc.as_str()).font(bold_font(20.0)).color(INK)).show_ui(ui, |ui| {
                    // Listen kan være på flere hundrede, så kun de synlige bliver tegnet.
                    ui.spacing_mut().interact_size.y = 30.0;
                    ScrollArea::vertical().max_height(room).show_rows(ui, 30.0, list.len(), |ui, rows| for v in &list[rows] { ui.selectable_value(mc, v.to_string(), *v); });
                });
            });
            ui.horizontal(|ui| {
                if check(ui, &mut self.welcome.snapshots, "Vis også snapshots og gamle versioner", true) && !self.welcome.snapshots && !self.versions.iter().any(|v| v.1 && v.0 == self.welcome.mc) { self.welcome.mc = self.newest(); }
                ui.label(dim("Vis også snapshots og gamle versioner"));
            });
        });
    }

    fn loader_page(&mut self, ui: &mut Ui) {
        let all = ui.max_rect();
        let width = (all.width() - 48.0).min(720.0);
        let area = Rect::from_center_size(all.center() - vec2(0.0, 16.0), vec2(width, 150.0));
        let chosen = self.loader();
        ui.allocate_new_ui(UiBuilder::new().max_rect(area), |ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            title(ui, "Skal den kunne bruge mods?");
            hint(ui, if self.offers(Loader::Fabric) { "Mods er lavet til enten Fabric eller Forge. Er du i tvivl, så tag Fabric." } else { "Vælg Forge, hvis du vil bruge mods i denne version." });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (l, about) in [(Loader::Fabric, "Mods og presets."), (Loader::Forge, "Mods lavet til Forge."), (Loader::None, "Almindeligt Minecraft.")] {
                    let ok = self.offers(l);
                    if card(ui, vec2((width - 20.0) / 3.0, 58.0), chosen == l, false, false, l.name(), if ok { about } else { "Ikke til denne version." }, ok).clicked() { self.welcome.loader = l; }
                }
            });
        });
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
