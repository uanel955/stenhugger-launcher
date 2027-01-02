use crate::files::{enc, get_json, host, request, Body, Res, Task};
use serde_json::{json, Value};
use std::path::Path;

const API: &str = "https://api.modrinth.com/v2";

fn get(route: &str) -> Res<Option<Value>> {
    match get_json(&format!("{API}{route}")) { Ok(v) => Ok(Some(v)), Err(e) if e.status == Some(404) => Ok(None), Err(e) => Err(e.msg) }
}

/// Nyeste version til denne Minecraft; en færdig udgivelse foretrækkes frem for beta og alpha.
pub fn best_version(project: &str, mc: &str, loader: &str) -> Res<Option<Value>> {
    let q = |s: &str| enc(&json!([s]).to_string());
    let list = get(&format!("/project/{}/version?loaders={}&game_versions={}&include_changelog=false", enc(project), q(loader), q(mc)))?.unwrap_or_default();
    let list = list.as_array().cloned().unwrap_or_default();
    Ok(list.iter().find(|v| v["version_type"] == "release").or(list.first()).cloned())
}

/// Nyeste færdige udgivelse, uanset hvilken Minecraft den er skrevet til.
pub fn newest(project: &str, loader: &str) -> Res<Option<Value>> {
    let list = get(&format!("/project/{}/version?loaders={}&include_changelog=false", enc(project), enc(&json!([loader]).to_string())))?.unwrap_or_default();
    Ok(list.as_array().into_iter().flatten().find(|v| v["version_type"] == "release").cloned())
}

pub fn version(id: &str) -> Res<Value> { get(&format!("/version/{}", enc(id)))?.ok_or("En påkrævet mod-version findes ikke længere".into()) }

pub fn title(id: &str) -> Res<String> { Ok(get(&format!("/project/{}", enc(id)))?.and_then(|p| p["title"].as_str().map(String::from)).unwrap_or("en anden mod".into())) }

pub fn search(query: &str, facets: &Value, offset: usize, limit: usize) -> Res<Value> {
    // Uden søgeord er de mest hentede det bedste bud.
    let order = if query.is_empty() { "downloads" } else { "relevance" };
    get(&format!("/search?query={}&facets={}&index={order}&offset={offset}&limit={limit}", enc(query), enc(&facets.to_string())))?.ok_or("Modrinth svarede ikke på søgningen".into())
}

/// Siden om en mod, shader eller ressourcepakke. `project` er id eller kortnavn.
pub fn page(project: &str) -> String { format!("https://modrinth.com/project/{}", enc(project)) }

/// sha1 -> version for de filer, Modrinth kender.
pub fn by_hash(hashes: &[String]) -> Res<Value> {
    if hashes.is_empty() { return Ok(json!({})); }
    Ok(request(&format!("{API}/version_files"), Body::Json(&json!({ "hashes": hashes, "algorithm": "sha1" })), None)?)
}

/// Filens navn og en hente-opgave til `dir`.
/// Hvor meget udgaven fylder at hente.
pub fn size(v: &Value) -> Option<u64> { let f = v["files"].as_array()?; f.iter().find(|f| f["primary"] == true).or(f.first())?["size"].as_u64() }

pub fn task(v: &Value, dir: &Path) -> Res<Task> {
    let files = v["files"].as_array().filter(|f| !f.is_empty()).ok_or("Modden har ingen filer")?;
    let f = files.iter().find(|f| f["primary"] == true).unwrap_or(&files[0]);
    let url = f["url"].as_str().unwrap_or("");
    if !url.starts_with("https://") || host(url) != "cdn.modrinth.com" { return Err("Uventet download-adresse fra Modrinth".into()); }
    let name = f["filename"].as_str().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("");
    let low = name.to_lowercase();
    if !(low.ends_with(".jar") || low.ends_with(".zip")) || name.contains(':') { return Err(format!("Uventet filtype: {name}")); }
    Ok(Task { url: url.into(), dest: dir.join(name), size: f["size"].as_u64(), sha1: f["hashes"]["sha1"].as_str().map(String::from), seed: None })
}
