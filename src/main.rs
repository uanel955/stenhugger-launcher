#![cfg_attr(all(windows, not(feature = "selftest")), windows_subsystem = "windows")]
mod app;
#[cfg(feature = "selftest")]
mod selftest;
mod theme;

use eframe::egui;
use stenhugger::update;

/// Kun én Stenhugger ad gangen: to ville skrive oven i hinandens liste over instanser.
#[cfg(windows)]
/// Efter en opdatering ventes der på, at den gamle udgave er lukket.
fn first_instance(wait: bool) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let name = wide(if cfg!(feature = "selftest") { "Stenhugger-proeve" } else { "Stenhugger-launcher" });
        for _ in 0..if wait { 100 } else { 1 } {
            let lock = CreateMutexW(std::ptr::null(), 0, name.as_ptr()); // lever, til programmet lukker
            // Nægtes adgangen, kører der allerede en, som er startet som administrator.
            if !lock.is_null() && GetLastError() != ERROR_ALREADY_EXISTS { return true; }
            if !lock.is_null() { CloseHandle(lock); } // ellers ville vi selv holde den i live
            if wait { std::thread::sleep(std::time::Duration::from_millis(100)); }
        }
        let w = FindWindowW(std::ptr::null(), wide("Stenhugger").as_ptr());
        if !w.is_null() { ShowWindow(w, SW_RESTORE); SetForegroundWindow(w); }
        false
    }
}
#[cfg(not(windows))]
fn first_instance(_wait: bool) -> bool { true }

/// Uden konsol forsvinder en fejl sporløst. Gem den, og sig det, hvis vinduet er ved at lukke.
fn report_crashes() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        before(p);
        let file = stenhugger::engine::home().join("fejl.log");
        let _ = stenhugger::files::write_file(&file, format!("Stenhugger {}\n{p}\n", stenhugger::files::VERSION).as_bytes());
        if !cfg!(feature = "selftest") && std::thread::current().name() == Some("main") {
            rfd::MessageDialog::new().set_title("Stenhugger").set_level(rfd::MessageLevel::Error)
                .set_description(format!("Stenhugger er stødt på en fejl og lukker. Dine verdener er ikke rørt.\n\nDetaljerne ligger i {}", file.display())).show();
        }
    }));
}

fn main() {
    report_crashes();
    #[cfg(feature = "selftest")]
    let shots = std::env::args().skip_while(|a| a != "--selftest").nth(1).map(std::path::PathBuf::from);
    #[cfg(feature = "selftest")]
    if shots.is_some() { selftest::prepare_home(); }
    #[cfg(feature = "selftest")]
    let separate = shots.is_some(); // har sin egen datamappe og må køre ved siden af brugerens
    #[cfg(not(feature = "selftest"))]
    let separate = false;
    if !separate && !first_instance(std::env::args().any(|a| a == update::AFTER)) { return; }
    if !separate { stenhugger::engine::move_home(); }
    if let Ok(exe) = std::env::current_exe() { std::thread::spawn(move || update::tidy(&exe)); }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("Stenhugger").with_inner_size([1120.0, 740.0]).with_min_inner_size([820.0, 560.0]).with_icon(icon),
        renderer: eframe::Renderer::Wgpu,
        centered: true,
        ..Default::default()
    };
    let result = eframe::run_native("Stenhugger", options, Box::new(|cc| {
        #[allow(unused_mut)]
        let mut app = app::App::new(cc)?;
        #[cfg(feature = "selftest")]
        { app.auto_upgrade = std::env::args().any(|a| a == "--opdater"); if std::env::args().any(|a| a == "--laeg-paa-plads") { app.to_start_menu(); } }
        #[cfg(feature = "selftest")]
        if let Some(dir) = shots { app.selftest = Some(selftest::Script::new(dir)); }
        Ok(Box::new(app))
    }));
    if let Err(e) = result {
        rfd::MessageDialog::new().set_title("Stenhugger").set_level(rfd::MessageLevel::Error).set_description(format!("Stenhugger kunne ikke starte.\n\n{e}")).show();
        std::process::exit(1);
    }
}
