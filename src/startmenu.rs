//! Lægger launcheren et fast sted og laver en genvej i Start-menuen, så Windows' søgning kan finde den.
//! Kun for den bruger, der er logget ind, så der skal ingen administrator til.
use crate::files::*;
use crate::update::AFTER;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Fortæller den nye kopi, at den lige er lagt på plads.
pub const PLACED: &str = "--i-start-menuen";

pub struct Place { pub exe: PathBuf, pub link: PathBuf }

impl Place {
    pub fn new(local: &Path, roaming: &Path) -> Self {
        Place { exe: local.join("Programs").join("Stenhugger").join("Stenhugger.exe"), link: roaming.join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Stenhugger.lnk") }
    }
    /// Findes kun på Windows.
    pub fn of_user() -> Option<Self> { Some(Self::new(Path::new(&std::env::var_os("LOCALAPPDATA")?), Path::new(&std::env::var_os("APPDATA")?))) }

    /// Om programmet `me` allerede er det, genvejen peger på.
    pub fn done(&self, me: &Path) -> bool {
        let real = |p: &Path| fs::canonicalize(p).ok();
        self.link.exists() && real(me).is_some_and(|m| Some(m) == real(&self.exe))
    }

    /// Kopierer `me` på plads og laver genvejen. Den hentede fil bliver liggende.
    pub fn install(&self, me: &Path) -> Res<()> {
        let same = matches!((fs::canonicalize(me), fs::canonicalize(&self.exe)), (Ok(a), Ok(b)) if a == b);
        if !same { write_file(&self.exe, &fs::read(me).map_err(io)?)?; }
        fs::create_dir_all(self.link.parent().unwrap()).map_err(io)?;
        shortcut(&self.link, &self.exe)
    }
}

pub fn start(exe: &Path) -> Res<()> { Command::new(exe).args([AFTER, PLACED]).spawn().map(|_| ()).map_err(io) }

#[cfg(windows)]
fn shortcut(link: &Path, exe: &Path) -> Res<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let ready = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let made = (|| -> windows::core::Result<()> {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&HSTRING::from(exe))?;
            l.SetWorkingDirectory(&HSTRING::from(exe.parent().unwrap()))?;
            l.SetDescription(&HSTRING::from("Minecraft-launcher"))?;
            l.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)
        })();
        if ready { CoUninitialize(); }
        made.map_err(|e| format!("Genvejen kunne ikke laves: {}", e.message()))
    }
}
#[cfg(not(windows))]
fn shortcut(_link: &Path, _exe: &Path) -> Res<()> { Err("Start-menuen findes kun på Windows.".into()) }
