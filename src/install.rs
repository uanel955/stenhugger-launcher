use crate::files::*;
use crate::system::{read_java, Java};
use crate::version::{arch, merge_versions, resolve_libraries, this_host, Lib, Loader};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const RUNTIMES: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";
const ASSETS: &str = "https://resources.download.minecraft.net";
const FABRIC: &str = "https://meta.fabricmc.net/v2/versions/loader";

pub struct Installer {
    root: PathBuf,
    /// En eksisterende .minecraft, der kun læses fra.
    seed: Option<PathBuf>,
    manifest: Mutex<Option<(Instant, Value)>>,
    pub(crate) forge_lock: Mutex<()>,
}

pub struct Prep { pub version: Value, pub java: PathBuf, pub natives: PathBuf, pub game_assets: PathBuf, pub assets: PathBuf, pub libraries: PathBuf, pub log_arg: Option<String>, pub classpath: Vec<PathBuf> }

pub struct PrepOptions<'a> { pub mc: &'a str, pub loader: Option<(Loader, &'a str)>, pub own_java: Option<Java>, pub game_dir: &'a Path, pub cancel: &'a Cancel, pub full: bool, pub status: &'a (dyn Fn(&str, u64, u64) + Sync) }

fn need_of(v: &Value) -> (String, u32) {
    (v["javaVersion"]["component"].as_str().unwrap_or("jre-legacy").into(), v["javaVersion"]["majorVersion"].as_u64().unwrap_or(8) as u32)
}

impl Installer {
    pub fn new(root: PathBuf, seed: Option<PathBuf>) -> Self { Installer { root, seed, manifest: Mutex::new(None), forge_lock: Mutex::new(()) } }

    pub(crate) fn dir(&self, rel: &str) -> PathBuf { rel.split('/').filter(|s| !s.is_empty()).fold(self.root.clone(), |p, s| p.join(s)) }

    /// En opgave ud fra en sti, der er ens i vores mappe og i .minecraft.
    fn task(&self, rel: &str, t: Task) -> Res<Task> {
        Ok(Task { dest: safe_join(&self.root, rel)?, seed: self.seed.as_ref().map(|s| safe_join(s, rel)).transpose()?, ..t })
    }

    pub fn manifest(&self) -> Res<Value> {
        let mut cache = self.manifest.lock().unwrap();
        if let Some((at, v)) = &*cache { if at.elapsed() < Duration::from_secs(600) { return Ok(v.clone()); } }
        let file = self.dir("versions/manifest.json");
        // Gemmes, så launcheren også virker uden net.
        let v = match get_json(MANIFEST) {
            Ok(v) => { write_json(&file, &v)?; v }
            Err(e) => read_json(&file).map_err(|_| e.msg)?,
        };
        *cache = Some((Instant::now(), v.clone()));
        Ok(v)
    }

    pub fn vanilla(&self, id: &str, cancel: &Cancel) -> Res<Value> {
        let m = self.manifest()?;
        let entry = m["versions"].as_array().into_iter().flatten().find(|v| v["id"] == id).ok_or(format!("Minecraft {id} findes ikke"))?;
        let file = safe_join(&self.dir("versions"), &format!("{id}/{id}.json"))?;
        let sha1 = entry["sha1"].as_str();
        if !is_good(&file, None, sha1, true) {
            let t = Task { url: entry["url"].as_str().unwrap_or("").into(), dest: file.clone(), sha1: sha1.map(String::from), ..Default::default() };
            if let Err(e) = download(&t, cancel, &|_| {}) { cancel.check()?; if !file.exists() { return Err(e); } }
        }
        read_json(&file)
    }

    pub fn fabric_loader(&self, mc: &str) -> Res<String> {
        let list = match get_json(&format!("{FABRIC}/{}", enc(mc))) {
            Ok(v) => v,
            Err(e) if matches!(e.status, Some(400 | 404)) => json!([]),
            Err(e) => return Err(e.msg),
        };
        let l = list.as_array().cloned().unwrap_or_default();
        let pick = l.iter().find(|x| x["loader"]["stable"] == true).or(l.first()).ok_or(format!("Fabric understøtter ikke Minecraft {mc} endnu"))?;
        Ok(pick["loader"]["version"].as_str().unwrap_or("").into())
    }

    fn fabric(&self, mc: &str, loader: &str, again: bool) -> Res<Value> {
        let id = format!("fabric-loader-{loader}-{mc}");
        let file = safe_join(&self.dir("versions"), &format!("{id}/{id}.json"))?;
        let have = read_json(&file).ok().filter(|v| v["mainClass"].is_string() || v["mainClass"].is_object());
        if let Some(v) = have.as_ref().filter(|_| !again) { return Ok(v.clone()); }
        match get_json(&format!("{FABRIC}/{}/{}/profile/json", enc(mc), enc(loader))) {
            Ok(v) => { write_json(&file, &v)?; Ok(v) }
            Err(e) => have.ok_or(e.msg),
        }
    }

    /// Hvilken Java versionen kræver, læst fra den gemte version eller hentet.
    pub fn required_java(&self, mc: &str) -> Res<u32> { Ok(need_of(&self.vanilla(mc, &Cancel::new())?).1) }

    /// Som required_java, men uden net: None hvis versionen aldrig er hentet. Giver også den installerede udgave.
    pub fn known_java(&self, mc: &str) -> Option<(u32, Option<String>)> {
        let v = read_json(&self.dir(&format!("versions/{mc}/{mc}.json"))).ok()?;
        let (component, major) = need_of(&v);
        Some((major, read_java(&self.dir(&format!("runtime/{component}"))).map(|j| j.version)))
    }

    fn java(&self, component: &str, cancel: &Cancel, full: bool, progress: &(dyn Fn(u64, u64) + Sync)) -> Res<PathBuf> {
        let home = safe_join(&self.dir("runtime"), component)?;
        let exe = home.join("bin").join("javaw.exe");
        let marker = home.join(".stenhugger.json");
        let mut files = read_json(&marker).map(|v| v["files"].clone()).unwrap_or(Value::Null);
        if files.is_object() && exe.exists() && !full { return Ok(exe); }
        if !files.is_object() {
            let all = get_json(RUNTIMES)?;
            let platform = match arch() { "arm64" => "windows-arm64", "x86" => "windows-x86", _ => "windows-x64" };
            let url = [platform, "windows-x64"].iter().find_map(|p| all[p][component][0]["manifest"]["url"].as_str()).ok_or(format!("Mojang tilbyder ikke Java-pakken {component} til denne maskine"))?;
            files = get_json(url)?["files"].clone();
        }
        let mut tasks = vec![];
        for (rel, f) in files.as_object().into_iter().flatten().filter(|(_, f)| f["type"] == "file") {
            let raw = &f["downloads"]["raw"];
            tasks.push(Task { url: raw["url"].as_str().unwrap_or("").into(), size: raw["size"].as_u64(), sha1: raw["sha1"].as_str().map(String::from), dest: safe_join(&home, rel)?, seed: None });
        }
        download_all(tasks, cancel, full, progress)?;
        write_json(&marker, &json!({ "files": files }))?; // skrives til sidst: findes den, er pakken komplet
        Ok(exe)
    }

    /// Gør alt klar til start og returnerer det, launch skal bruge.
    pub fn prepare(&self, o: PrepOptions) -> Res<Prep> {
        let (mc, cancel) = (o.mc, o.cancel);
        (o.status)("Finder versionen", 0, 0);
        let base = self.vanilla(mc, cancel)?;
        let java_for = |version: &Value, full: bool| -> Res<PathBuf> {
            let (component, need) = need_of(version);
            match &o.own_java {
                Some(j) if j.major < need => Err(format!("Minecraft {mc} kræver Java {need}, men instansen er sat til Java {}. Vælg \"Automatisk\" under Avanceret på Overblik.", j.major)),
                Some(j) => Ok(j.exe.clone()),
                None => self.java(&component, cancel, full, &|d, t| (o.status)("Henter Java", d, t)),
            }
        };
        let version = match o.loader {
            Some((Loader::Forge, v)) => {
                let java = java_for(&base, false)?;
                (o.status)("Installerer Forge. Det tager et øjeblik første gang", 0, 0);
                merge_versions(&base, &self.forge(mc, v, &java, cancel, o.full)?)
            }
            Some((_, v)) => merge_versions(&base, &self.fabric(mc, v, o.full)?),
            None => base.clone(),
        };
        let (classpath, natives) = resolve_libraries(&version, &this_host())?;

        let plain = |v: &Value| Task { url: v["url"].as_str().unwrap_or("").into(), size: v["size"].as_u64(), sha1: v["sha1"].as_str().map(String::from), ..Default::default() };
        let jar_rel = format!("versions/{mc}/{mc}.jar");
        let mut tasks = vec![];
        for l in classpath.iter().chain(&natives) {
            // Filer uden adresse har Forge selv lavet.
            if l.url.is_empty() {
                if !safe_join(&self.dir("libraries"), &l.path)?.exists() { return Err("En af Forges filer mangler. Tryk på Reparér filer under Avanceret på Overblik.".into()); }
                continue;
            }
            tasks.push(self.task(&format!("libraries/{}", l.path), l.task())?);
        }
        tasks.push(self.task(&jar_rel, plain(&base["downloads"]["client"]))?);
        let log = &version["logging"]["client"];
        let mut log_arg = None;
        if let Some(id) = log["file"]["id"].as_str() {
            let t = self.task(&format!("assets/log_configs/{id}"), plain(&log["file"]))?;
            log_arg = log["argument"].as_str().map(|a| a.replace("${path}", &t.dest.to_string_lossy()));
            tasks.push(t);
        }
        let index_id = version["assetIndex"]["id"].as_str().ok_or("Versionen mangler sine lyde")?.to_string();
        let index_rel = format!("assets/indexes/{index_id}.json");
        tasks.push(self.task(&index_rel, plain(&version["assetIndex"]))?);
        download_all(tasks, cancel, o.full, &|d, t| (o.status)("Henter spil og biblioteker", d, t))?;

        let index = read_json(&self.dir(&index_rel))?;
        let objects: Vec<(String, String, u64)> = index["objects"].as_object().into_iter().flatten()
            .map(|(n, v)| (n.clone(), v["hash"].as_str().unwrap_or("").to_string(), v["size"].as_u64().unwrap_or(0))).filter(|o| o.1.len() == 40).collect();
        let rel = |h: &str| format!("assets/objects/{}/{h}", &h[..2]);
        let tasks = objects.iter().map(|(_, h, size)| self.task(&rel(h), Task { url: format!("{ASSETS}/{}/{h}", &h[..2]), size: Some(*size), sha1: Some(h.clone()), ..Default::default() })).collect::<Res<Vec<_>>>()?;
        download_all(tasks, cancel, o.full, &|d, t| (o.status)("Henter lyde og sprog", d, t))?;

        // Gamle versioner læser lyde under deres rigtige navne i stedet for kontrolsummen.
        let mut game_assets = self.dir("assets");
        let to_resources = index["map_to_resources"] == true;
        if to_resources || index["virtual"] == true {
            game_assets = if to_resources { o.game_dir.join("resources") } else { self.dir(&format!("assets/virtual/{index_id}")) };
            pool(&objects, 16, &|| {}, |(name, h, size)| {
                cancel.check()?;
                let dest = safe_join(&game_assets, name)?;
                if is_good(&dest, Some(*size), Some(h), o.full) { return Ok(()); }
                fs::create_dir_all(dest.parent().unwrap()).map_err(io)?;
                fs::copy(self.dir(&rel(h)), dest).map(|_| ()).map_err(io)
            })?;
        }

        let natives_dir = self.dir(&format!("versions/{mc}/natives"));
        for sub in ["java", "jna", "lwjgl", "netty"] { fs::create_dir_all(natives_dir.join(sub)).map_err(io)?; }
        for n in &natives { extract(&self.dir(&format!("libraries/{}", n.path)), &natives_dir, n, o.full)?; }

        let java = java_for(&version, o.full)?;
        cancel.check()?;
        let mut jar = self.dir(&jar_rel);
        if let Some((Loader::Forge, v)) = o.loader {
            // Forge springer spillets egen fil over ud fra navnet, så den skal hedde det samme som versionen.
            let own = safe_join(&self.forge_dir(mc, v)?, &format!("{}.jar", version["id"].as_str().unwrap_or("forge")))?;
            if o.full || !is_good(&own, fs::metadata(&jar).ok().map(|m| m.len()), None, false) { fs::copy(&jar, &own).map_err(io)?; }
            jar = own;
        }
        let mut paths: Vec<PathBuf> = vec![];
        for p in classpath.iter().map(|l| self.dir(&format!("libraries/{}", l.path))).chain([jar]) { if !paths.contains(&p) { paths.push(p); } }
        Ok(Prep { version, java, natives: natives_dir, game_assets, assets: self.dir("assets"), libraries: self.dir("libraries"), log_arg, classpath: paths })
    }
}

pub fn extract(zip_file: &Path, dest_dir: &Path, lib: &Lib, full: bool) -> Res<()> {
    let bad = |e: zip::result::ZipError| format!("Beskadiget zip-fil: {e}");
    let mut z = zip::ZipArchive::new(fs::File::open(zip_file).map_err(io)?).map_err(bad)?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(bad)?;
        let name = e.name().to_string();
        if e.is_dir() || lib.exclude.iter().any(|x| name.starts_with(x)) { continue; }
        let dest = safe_join(dest_dir, &name)?;
        // En kørende instans kan have låst DLL'en, så den skrives kun, hvis den ikke allerede er der. Ved reparation tjekkes indholdet.
        let size = e.size();
        if !full && fs::metadata(&dest).is_ok_and(|m| m.len() == size) { continue; }
        let mut data = vec![];
        std::io::copy(&mut e, &mut data).map_err(io)?;
        if fs::read(&dest).is_ok_and(|have| have == data) { continue; }
        fs::create_dir_all(dest.parent().unwrap()).map_err(io)?;
        fs::write(&dest, data).map_err(io)?;
    }
    Ok(())
}
