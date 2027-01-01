//! Forge. Nye udgaver lægges på plads af Forges eget installationsprogram, der kører skjult.
//! De gamle (til og med 1.12) har i stedet hele opskriften liggende i filen, så den pakkes ud her.
use crate::files::*;
use crate::install::Installer;
use crate::version::{compare_versions, maven_path};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const SITE: &str = "https://files.minecraftforge.net/net/minecraftforge/forge";
const MAVEN: &str = "https://maven.minecraftforge.net/net/minecraftforge/forge";
/// Ældre udgaver end denne installeres på helt andre måder.
const OLDEST: &str = "1.7.10";

fn promos() -> Res<Value> { Ok(get_json(&format!("{SITE}/promotions_slim.json"))?["promos"].clone()) }

/// De Minecraft-versioner, Forge findes til.
pub fn versions() -> Res<HashSet<String>> { Ok(supported(&promos()?)) }

pub fn supported(promos: &Value) -> HashSet<String> {
    promos.as_object().into_iter().flatten().filter_map(|(k, _)| k.rsplit_once('-').map(|(mc, _)| mc.to_string()))
        .filter(|mc| mc.chars().all(|c| c.is_ascii_digit() || c == '.') && compare_versions(mc, OLDEST).is_ge()).collect()
}

/// Den udgave, Forge anbefaler, ellers den nyeste. `all` har de fulde navne, som i nogle år også sluttede med Minecraft-versionen.
pub fn pick(promos: &Value, all: &Value, mc: &str) -> Option<String> {
    let v = [format!("{mc}-recommended"), format!("{mc}-latest")].iter().find_map(|k| promos[k].as_str())?;
    let (start, long) = (format!("{mc}-{v}"), format!("{mc}-{v}-"));
    let full = all[mc].as_array()?.iter().filter_map(|x| x.as_str()).find(|x| *x == start || x.starts_with(&long))?;
    Some(full[mc.len() + 1..].to_string())
}

fn read(z: &mut zip::ZipArchive<fs::File>, name: &str) -> Res<Vec<u8>> {
    let mut out = vec![];
    z.by_name(name.trim_start_matches('/')).map_err(|_| format!("Forges installationsfil mangler {name}"))?.read_to_end(&mut out).map_err(io)?;
    Ok(out)
}

/// Opskriften fra det gamle format. Alt, der kun er til en server, tages ud.
pub fn old_profile(info: &Value) -> Value {
    let mut v = info.clone();
    if let Some(l) = v["libraries"].as_array_mut() {
        l.retain(|l| l["clientreq"] != false);
        for l in l { if let Some(u) = l["url"].as_str().and_then(|u| u.strip_prefix("http://")) { l["url"] = format!("https://{u}").into(); } }
    }
    v
}

impl Installer {
    pub fn forge_loader(&self, mc: &str) -> Res<String> {
        pick(&promos()?, &get_json(&format!("{SITE}/maven-metadata.json"))?, mc).ok_or(format!("Forge findes ikke til Minecraft {mc}"))
    }

    pub(crate) fn forge_dir(&self, mc: &str, forge: &str) -> Res<PathBuf> { safe_join(&self.dir("versions"), &format!("forge-{mc}-{forge}")) }

    /// Forges del af versionen. Første gang, og når der repareres, installeres den.
    pub(crate) fn forge(&self, mc: &str, forge: &str, java: &Path, cancel: &Cancel, again: bool) -> Res<Value> {
        let dir = self.forge_dir(mc, forge)?;
        let done = dir.join("forge.json");
        if done.exists() && !again { return read_json(&done); }
        // To instanser må ikke installere oven i hinanden. Den anden kan være blevet færdig imens.
        let _one = loop {
            match self.forge_lock.try_lock() {
                Ok(g) => break g,
                Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(_) => cancel.sleep(Duration::from_millis(100))?,
            }
        };
        if done.exists() && !again { return read_json(&done); }

        let name = format!("{mc}-{forge}");
        let url = format!("{MAVEN}/{0}/forge-{0}-installer.jar", enc(&name));
        let sum = String::from_utf8_lossy(&get_bytes(&format!("{url}.sha1"), 200)?).trim().chars().take(40).collect::<String>();
        if sum.len() != 40 { return Err("Forge svarede ikke som ventet. Prøv igen senere.".into()); }
        let jar = dir.join("installer.jar");
        download(&Task { url, dest: jar.clone(), sha1: Some(sum), ..Default::default() }, cancel, &|_| {})?;
        let mut z = zip::ZipArchive::new(fs::File::open(&jar).map_err(io)?).map_err(|e| format!("Beskadiget zip-fil: {e}"))?;
        let parse = |b: Vec<u8>| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string());
        let profile = parse(read(&mut z, "install_profile.json")?)?;

        let version = if profile["versionInfo"].is_object() {
            let s = |k: &str| profile["install"][k].as_str().unwrap_or("").to_string();
            write_file(&safe_join(&self.dir("libraries"), &maven_path(&s("path")))?, &read(&mut z, &s("filePath"))?)?;
            old_profile(&profile["versionInfo"])
        } else {
            let v = parse(read(&mut z, profile["json"].as_str().unwrap_or("version.json"))?)?;
            drop(z);
            self.run_installer(&jar, java, cancel)?;
            // Programmet laver også en mappe som den i .minecraft. Den bruges ikke her.
            if let Some(id) = v["id"].as_str().filter(|i| !i.is_empty() && *i != mc && !i.contains(['/', '\\', ':']) && !i.contains("..")) { let _ = fs::remove_dir_all(self.dir("versions").join(id)); }
            v
        };
        let _ = fs::remove_file(&jar);
        write_json(&done, &version)?; // skrives til sidst: findes den, er alt på plads
        Ok(version)
    }

    fn run_installer(&self, jar: &Path, java: &Path, cancel: &Cancel) -> Res<()> {
        let root = self.dir("");
        // Uden denne fil nægter programmet at installere.
        let profiles = root.join("launcher_profiles.json");
        let made = !profiles.exists();
        if made { write_json(&profiles, &json!({ "profiles": {} }))?; }
        let log = jar.with_file_name("installation.log");
        let result = (|| {
            let out = fs::File::create(&log).map_err(io)?;
            let mut c = Command::new(java);
            // Stier ud fra arbejdsmappen, så særlige tegn i brugernavnet ikke når Javas kommandolinje.
            c.arg("-jar").arg(jar.strip_prefix(&root).unwrap_or(jar)).args(["--installClient", "."]).current_dir(&root)
                .stdin(Stdio::null()).stdout(out.try_clone().map_err(io)?).stderr(out);
            #[cfg(windows)]
            { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); } // intet konsolvindue
            let mut child = c.spawn().map_err(|e| format!("Java kunne ikke startes: {e}"))?;
            loop {
                if let Some(s) = child.try_wait().map_err(io)? {
                    return if s.success() { Ok(()) } else { Err(format!("Forge kunne ikke installeres. Detaljerne står i {}", log.display())) };
                }
                if cancel.stopped() { let _ = child.kill(); let _ = child.wait(); cancel.check()?; }
                std::thread::sleep(Duration::from_millis(100));
            }
        })();
        if made { let _ = fs::remove_file(&profiles); }
        let _ = fs::remove_file(root.join("installer.jar.log"));
        if result.is_ok() { let _ = fs::remove_file(&log); }
        result
    }
}
