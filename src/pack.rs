use crate::backup::walk;
use crate::files::*;
use crate::modrinth;
use crate::version::Loader;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

/// Eksporterer som .mrpack, der kan åbnes i bl.a. Prism Launcher og Modrinth App. Giver (hentes, i pakken).
pub fn export(name: &str, mc: &str, loader: Option<(Loader, &str)>, game_dir: &Path, dest: &Path, worlds: bool, progress: &(dyn Fn(u64, u64) + Sync)) -> Res<(usize, usize)> {
    // servers.dat udelades: den viser, hvor du spiller.
    let mut roots = vec!["mods", "config", "defaultconfigs", "resourcepacks", "shaderpacks", "options.txt"];
    if worlds { roots.push("saves"); }
    let found: Vec<_> = walk(game_dir, &roots).into_iter().filter(|f| !f.rel.ends_with(".disabled")).collect();
    let is_pack = |rel: &str| {
        let low = rel.to_lowercase();
        let p: Vec<&str> = rel.split('/').collect();
        p.len() == 2 && ["mods", "resourcepacks", "shaderpacks"].contains(&p[0]) && (low.ends_with(".jar") || low.ends_with(".zip"))
    };
    let mut hashes = vec![];
    for f in &found { hashes.push(if is_pack(&f.rel) { Some(sha1_file(&game_dir.join(&f.rel))?) } else { None }); }
    let known = modrinth::by_hash(&hashes.iter().flatten().cloned().collect::<Vec<_>>())?;
    let (mut files, mut entries): (Vec<Value>, Vec<(String, PathBuf)>) = (vec![], vec![]);
    for (f, h) in found.iter().zip(&hashes) {
        let hit = h.as_ref().and_then(|h| known[h]["files"].as_array()?.iter().find(|x| x["hashes"]["sha1"] == h.as_str()));
        match hit {
            Some(x) => files.push(json!({ "path": f.rel, "hashes": x["hashes"], "downloads": [x["url"]], "fileSize": f.size })),
            None => entries.push((format!("overrides/{}", f.rel), game_dir.join(&f.rel))),
        }
    }
    let mut deps = json!({ "minecraft": mc });
    if let Some((l, v)) = loader { if l == Loader::Forge { deps["forge"] = v.split('-').next().unwrap_or(v).into(); } else { deps["fabric-loader"] = v.into(); } }
    let index = json!({ "formatVersion": 1, "game": "minecraft", "versionId": "1.0.0", "name": name, "files": files, "dependencies": deps });

    let tmp = beside(dest, "part");
    let zip_err = |e: zip::result::ZipError| e.to_string();
    let result = (|| {
        let mut z = zip::ZipWriter::new(std::fs::File::create(&tmp).map_err(io)?);
        let o = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        z.start_file("modrinth.index.json", o).map_err(zip_err)?;
        z.write_all(&serde_json::to_vec_pretty(&index).map_err(|e| e.to_string())?).map_err(io)?;
        for (i, (name, path)) in entries.iter().enumerate() {
            if name == "overrides/options.txt" {
                // Linjen med den sidste server viser også, hvor du spiller.
                let text = std::fs::read(path).map_err(io)?;
                let text = String::from_utf8_lossy(&text);
                z.start_file(name.as_str(), o).map_err(zip_err)?;
                for l in text.split_inclusive('\n').filter(|l| !l.starts_with("lastServer:")) { z.write_all(l.as_bytes()).map_err(io)?; }
                continue;
            }
            let mut from = std::fs::File::open(path).map_err(io)?;
            z.start_file(name.as_str(), o.large_file(from.metadata().map_err(io)?.len() > 0xf000_0000)).map_err(zip_err)?;
            std::io::copy(&mut from, &mut z).map_err(io)?;
            progress(i as u64 + 1, entries.len() as u64);
        }
        z.finish().map_err(zip_err)?;
        std::fs::rename(&tmp, dest).map_err(io)
    })();
    let _ = std::fs::remove_file(&tmp);
    result.map(|_| (files.len(), entries.len()))
}
