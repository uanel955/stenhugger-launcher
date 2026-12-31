#![cfg_attr(all(windows, not(feature = "selftest")), windows_subsystem = "windows")]
mod app;
#[cfg(feature = "selftest")]
mod selftest;
mod theme;

use eframe::egui;

/// Kun én Stenhugger ad gangen: to ville skrive oven i hinandens liste over instanser.
#[cfg(windows)]
fn first_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide("Stenhugger-launcher").as_ptr()); // lever, til programmet lukker
        if GetLastError() != ERROR_ALREADY_EXISTS { return true; }
        let w = FindWindowW(std::ptr::null(), wide("Stenhugger").as_ptr());
        if !w.is_null() { ShowWindow(w, SW_RESTORE); SetForegroundWindow(w); }
        false
    }
}
#[cfg(not(windows))]
fn first_instance() -> bool { true }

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
    if !separate && !first_instance() { return; }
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
        if let Some(dir) = shots { app.selftest = Some(selftest::Script::new(dir)); }
        Ok(Box::new(app))
    }));
    if let Err(e) = result {
        rfd::MessageDialog::new().set_title("Stenhugger").set_level(rfd::MessageLevel::Error).set_description(format!("Stenhugger kunne ikke starte.\n\n{e}")).show();
        std::process::exit(1);
    }
}
