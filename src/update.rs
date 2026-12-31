//! Opdatering af selve launcheren. En udgave er tre filer på GitHub: programmet, en lille beskrivelse og en underskrift
//! på beskrivelsen. Kun den, der har den hemmelige nøgle, kan lave underskriften, så en stjålet GitHub-konto er ikke nok.
use crate::files::*;
use ring::{digest, signature};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const RELEASES: &str = "https://github.com/uanel955/stenhugger/releases";
/// Den offentlige halvdel af nøglen. Den hemmelige ligger kun hos udgiveren.
const KEY: &str = "2b09e1fd0561b881754316ad2362d532580d792f14709a7e9035d3795e541613";
/// Får den nye udgave til at vente på, at den gamle er lukket.
pub const AFTER: &str = "--efter-opdatering";
const MAX_SIZE: u64 = 200 << 20;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Release { pub version: String, pub size: u64, pub sha256: String }

/// Hvor udgaverne ligger, og hvilken nøgle de skal være underskrevet med.
#[derive(Clone)]
pub struct Source { pub latest: String, pub exact: String, pub key: Vec<u8> }

impl Source {
    pub fn official() -> Self {
        // Kun prøveudgaven kan pege et andet sted hen.
        #[cfg(feature = "selftest")]
        if let (Ok(at), Ok(key)) = (std::env::var("STENHUGGER_PROEVE_ADRESSE"), std::env::var("STENHUGGER_PROEVE_NOEGLE")) { return Source { latest: at.clone(), exact: at, key: unhex(&key) }; }
        Source { latest: format!("{RELEASES}/latest/download"), exact: format!("{RELEASES}/download"), key: unhex(KEY) }
    }
}

fn unhex(s: &str) -> Vec<u8> { (0..s.len() / 2).filter_map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()).collect() }

fn number(v: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = v.split('.').map(|p| p.parse().ok().filter(|_| p.bytes().all(|b| b.is_ascii_digit()))).collect::<Option<_>>()?;
    parts.try_into().ok()
}
pub fn newer(new: &str, old: &str) -> bool { matches!((number(new), number(old)), (Some(n), Some(o)) if n > o) }

/// Læser en beskrivelse, men kun hvis underskriften passer.
pub fn read(text: &[u8], sign: &[u8], key: &[u8]) -> Res<Release> {
    signature::UnparsedPublicKey::new(&signature::ED25519, key).verify(text, sign).map_err(|_| "Opdateringen er ikke underskrevet af Stenhugger.")?;
    let r: Release = serde_json::from_slice(text).map_err(|e| e.to_string())?;
    if number(&r.version).is_none() || r.size == 0 || r.size > MAX_SIZE || r.sha256.len() != 64 { return Err("Opdateringen er beskrevet forkert.".into()); }
    Ok(r)
}

/// Den nyeste udgave, hvis den er nyere end denne.
pub fn check(from: &Source, current: &str) -> Res<Option<Release>> {
    let text = get_bytes(&format!("{}/opdatering.json", from.latest), 4096)?;
    let sign = get_bytes(&format!("{}/opdatering.sig", from.latest), 4096)?;
    Ok(Some(read(&text, &sign, &from.key)?).filter(|r| newer(&r.version, current)))
}

/// Henter programmet ved siden af det nuværende og kontrollerer det. Intet er skiftet endnu.
pub fn fetch(from: &Source, r: &Release, exe: &Path, cancel: &Cancel, on_bytes: &(dyn Fn(i64) + Sync)) -> Res<PathBuf> {
    let new = with(exe, ".ny");
    let t = Task { url: format!("{}/v{}/Stenhugger.exe", from.exact, r.version), dest: new.clone(), size: Some(r.size), ..Default::default() };
    download(&t, cancel, on_bytes)?;
    let sum: String = digest::digest(&digest::SHA256, &fs::read(&new).map_err(io)?).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if sum != r.sha256.to_lowercase() { let _ = fs::remove_file(&new); return Err("Den hentede fil er ikke den rigtige.".into()); }
    Ok(new)
}

fn with(exe: &Path, end: &str) -> PathBuf { let mut s = exe.as_os_str().to_owned(); s.push(end); s.into() }

/// Windows lader et kørende program skifte navn, men ikke blive overskrevet. Kan det nye ikke starte, kommer det gamle tilbage.
pub fn swap(exe: &Path, new: &Path, start: impl FnOnce(&Path) -> Res<()>) -> Res<()> {
    let old = with(exe, ".gammel");
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old).map_err(io)?;
    if let Err(e) = fs::rename(new, exe) { fs::rename(&old, exe).map_err(io)?; return Err(io(e)); }
    start(exe).or_else(|e| {
        fs::rename(exe, new).and_then(|_| fs::rename(&old, exe)).map_err(io)?;
        let _ = fs::remove_file(new);
        Err(format!("Windows ville ikke starte den nye udgave: {e}"))
    })
}

pub fn start(exe: &Path) -> Res<()> { Command::new(exe).arg(AFTER).spawn().map(|_| ()).map_err(io) }

/// Fjerner den forrige udgave. Den kan være et øjeblik om at lukke.
pub fn tidy(exe: &Path) {
    for f in [with(exe, ".gammel"), with(exe, ".ny")] {
        for _ in 0..40 {
            if !f.exists() || fs::remove_file(&f).is_ok() { break; }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}
