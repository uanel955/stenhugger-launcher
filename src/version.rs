//! Rene funktioner til at fortolke Mojangs version-JSON.
use crate::files::{Res, Task};
use serde_json::{json, Map, Value};
use std::cmp::Ordering;
use std::collections::HashSet;

/// Det, der indlæser mods i en instans.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Loader { #[default] None, Fabric, Forge }

impl Loader {
    pub fn from(id: &str) -> Self { match id { "fabric" => Loader::Fabric, "forge" => Loader::Forge, _ => Loader::None } }
    pub fn id(self) -> &'static str { match self { Loader::None => "vanilla", Loader::Fabric => "fabric", Loader::Forge => "forge" } }
    pub fn name(self) -> &'static str { match self { Loader::None => "Uden mods", Loader::Fabric => "Fabric", Loader::Forge => "Forge" } }
    /// Den, mods hentes til. En instans uden skifter til Fabric, når den får sin første mod.
    pub fn for_mods(self) -> &'static str { if self == Loader::Forge { "forge" } else { "fabric" } }
}

pub struct Host { pub name: &'static str, pub arch: &'static str, pub version: String }

pub fn arch() -> &'static str { match std::env::consts::ARCH { "x86_64" => "x64", "aarch64" => "arm64", a => a } }
pub fn this_host() -> Host { Host { name: "windows", arch: arch(), version: crate::system::windows_version().into() } }

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let p = |s: &str| s.split('.').map(|n| n.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (x, y) = (p(a), p(b));
    (0..x.len().max(y.len())).map(|i| x.get(i).unwrap_or(&0).cmp(y.get(i).unwrap_or(&0))).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
}

fn os_matches(rule: &Value, host: &Host) -> bool {
    if rule["name"].as_str().is_some_and(|n| n != host.name) || rule["arch"].as_str().is_some_and(|a| a != host.arch) { return false; }
    if let Some(v) = rule["version"].as_str() { if !regex::Regex::new(v).is_ok_and(|r| r.is_match(&host.version)) { return false; } }
    let r = &rule["versionRange"];
    !(r["min"].as_str().is_some_and(|m| compare_versions(&host.version, m).is_lt()) || r["max"].as_str().is_some_and(|m| compare_versions(&host.version, m).is_ge()))
}

pub fn allowed(rules: &Value, features: &[&str], host: &Host) -> bool {
    let Some(rules) = rules.as_array().filter(|r| !r.is_empty()) else { return true };
    let mut ok = false;
    for r in rules {
        if r["os"].is_object() && !os_matches(&r["os"], host) { continue; }
        if let Some(f) = r["features"].as_object() { if !f.iter().all(|(k, v)| Value::Bool(features.contains(&k.as_str())) == *v) { continue; } }
        ok = r["action"] == "allow";
    }
    ok
}

pub fn flatten_args(list: &Value, features: &[&str], host: &Host) -> Vec<String> {
    let mut out = vec![];
    for a in list.as_array().into_iter().flatten() {
        if let Some(s) = a.as_str() { out.push(s.to_string()); continue; }
        if !allowed(&a["rules"], features, host) { continue; }
        match &a["value"] {
            Value::String(s) => out.push(s.clone()),
            Value::Array(l) => out.extend(l.iter().filter_map(|s| s.as_str().map(String::from))),
            _ => {}
        }
    }
    out
}

pub fn maven_path(name: &str) -> String {
    let (coords, ext) = name.split_once('@').unwrap_or((name, "jar"));
    let p: Vec<&str> = coords.split(':').collect();
    let get = |i: usize| p.get(i).copied().unwrap_or("");
    let class = p.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    format!("{}/{a}/{v}/{a}-{v}{class}.{ext}", get(0).replace('.', "/"), a = get(1), v = get(2))
}

fn lib_key(lib: &Value) -> String {
    let p: Vec<&str> = lib["name"].as_str().unwrap_or("").split('@').next().unwrap_or("").split(':').collect();
    [p.first(), p.get(1), p.get(3)].into_iter().flatten().copied().collect::<Vec<_>>().join(":")
}

/// Lægger en mod-loader-profil oven på sin vanilla-version.
pub fn merge_versions(parent: &Value, child: &Value) -> Value {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut out: Map<String, Value> = parent.as_object().cloned().unwrap_or_default();
    for (k, v) in child.as_object().into_iter().flatten() { out.insert(k.clone(), v.clone()); }
    let mut libs = list(&child["libraries"]);
    let own: HashSet<String> = libs.iter().map(lib_key).collect();
    libs.extend(list(&parent["libraries"]).into_iter().filter(|l| !own.contains(&lib_key(l))));
    out.insert("libraries".into(), libs.into());
    if parent["arguments"].is_object() {
        let mut args = parent["arguments"].clone();
        for k in ["game", "jvm"] {
            let mut l = list(&parent["arguments"][k]);
            l.extend(list(&child["arguments"][k]));
            args[k] = l.into();
        }
        out.insert("arguments".into(), args);
    }
    out.into()
}

#[derive(Clone, Debug, Default)]
pub struct Lib { pub path: String, pub url: String, pub sha1: Option<String>, pub size: Option<u64>, pub exclude: Vec<String> }

impl Lib {
    pub fn from(v: &Value) -> Res<Lib> {
        let s = |k: &str| v[k].as_str().map(String::from);
        Ok(Lib { path: s("path").ok_or("Biblioteket mangler en sti")?, url: s("url").unwrap_or_default(), sha1: s("sha1"), size: v["size"].as_u64(), exclude: vec![] })
    }
    pub fn task(&self) -> Task { Task { url: self.url.clone(), sha1: self.sha1.clone(), size: self.size, ..Default::default() } }
}

/// Deler bibliotekerne op i classpath-filer og native-jars, der skal pakkes ud.
pub fn resolve_libraries(version: &Value, host: &Host) -> Res<(Vec<Lib>, Vec<Lib>)> {
    let (mut classpath, mut natives) = (vec![], vec![]);
    for lib in version["libraries"].as_array().into_iter().flatten() {
        if !allowed(&lib["rules"], &[], host) { continue; }
        if let Some(c) = lib["natives"][host.name].as_str() {
            let native = &lib["downloads"]["classifiers"][c.replace("${arch}", if host.arch == "x86" { "32" } else { "64" })];
            if native.is_object() {
                let exclude = lib["extract"]["exclude"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                natives.push(Lib { exclude, ..Lib::from(native)? });
            }
        }
        if lib["downloads"]["artifact"].is_object() {
            classpath.push(Lib::from(&lib["downloads"]["artifact"])?);
        } else if !lib["downloads"].is_object() && !lib["natives"].is_object() {
            let path = maven_path(lib["name"].as_str().unwrap_or(""));
            let base = lib["url"].as_str().unwrap_or("https://libraries.minecraft.net/").trim_end_matches('/');
            classpath.push(Lib { url: format!("{base}/{path}"), path, sha1: lib["sha1"].as_str().map(String::from), size: lib["size"].as_u64(), exclude: vec![] });
        }
    }
    Ok((classpath, natives))
}

fn substitute(args: Vec<String>, vars: &[(&str, String)]) -> Vec<String> {
    let re = regex::Regex::new(r"\$\{(\w+)\}").unwrap();
    args.iter().map(|a| re.replace_all(a, |c: &regex::Captures| vars.iter().find(|(k, _)| *k == &c[1]).map_or(c[0].to_string(), |(_, v)| v.clone())).into_owned()).collect()
}

/// Splitter brugerens ekstra JVM-argumenter; "..." holder sammen på mellemrum.
pub fn split_args(s: &str) -> Vec<String> {
    regex::Regex::new(r#"(?:[^\s"]|"[^"]*")+"#).unwrap().find_iter(s).map(|m| m.as_str().replace('"', "")).collect()
}

pub struct ArgOptions<'a> { pub vars: &'a [(&'a str, String)], pub memory_mb: u64, pub extra_jvm: &'a str, pub log_arg: Option<&'a str> }

pub fn build_args(version: &Value, o: &ArgOptions, host: &Host) -> Vec<String> {
    let args = &version["arguments"];
    let custom = split_args(o.extra_jvm);
    let mut out = if custom.is_empty() { flatten_args(&args["default-user-jvm"], &[], host) } else { custom };
    out.push(format!("-Xmx{}M", o.memory_mb));
    out.extend(o.log_arg.map(String::from));
    let old = json!(["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"]);
    out.extend(substitute(flatten_args(if args["jvm"].is_array() { &args["jvm"] } else { &old }, &[], host), o.vars));
    out.push(version["mainClass"].as_str().unwrap_or("").into());
    let game = if args["game"].is_array() { flatten_args(&args["game"], &[], host) } else { version["minecraftArguments"].as_str().unwrap_or("").split(' ').map(String::from).collect() };
    out.extend(substitute(game, o.vars));
    out
}
