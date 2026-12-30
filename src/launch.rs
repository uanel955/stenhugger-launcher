use crate::auth::Account;
use crate::files::{io, Res};
use crate::install::Prep;
use crate::version::{build_args, can_quick_play, this_host, ArgOptions};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level { Info, Warn, Error }

#[derive(Clone, Debug)]
pub struct Line { pub level: Level, pub text: String }

/// Oversætter Minecrafts log4j-XML til læsbare linjer. Almindelig tekst går uændret igennem.
#[derive(Default)]
pub struct LogParser { event: Option<String> }

impl LogParser {
    pub fn line(&mut self, line: &str) -> Option<Line> {
        let plain = Line { level: Level::Info, text: line.into() };
        let event = match &mut self.event {
            Some(e) => e,
            None if line.trim_start().starts_with("<log4j:Event") => self.event.insert(String::new()),
            None => return (!line.trim().is_empty()).then_some(plain),
        };
        event.push_str(line);
        event.push('\n');
        if !line.contains("</log4j:Event>") { return None; }
        let ev = self.event.take()?;
        let between = |a: &str, b: &str| ev.split_once(a).and_then(|(_, r)| r.split_once(b)).map(|(t, _)| t.trim().to_string()).unwrap_or_default();
        let part = |tag: &str| {
            let t = between(&format!("<log4j:{tag}>"), &format!("</log4j:{tag}>"));
            if t.starts_with("<![CDATA[") { return t.replace("<![CDATA[", "").replace("]]>", ""); }
            t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
        };
        let text = [part("Message"), part("Throwable")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
        let ms = between("timestamp=\"", "\"").parse().unwrap_or_else(|_| crate::files::now_ms());
        let time = chrono::DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()).unwrap_or_default();
        let level = match between("level=\"", "\"").as_str() { "WARN" => Level::Warn, "ERROR" | "FATAL" => Level::Error, _ => Level::Info };
        Some(Line { level, text: format!("{time}  {text}") })
    }
}

pub struct LaunchOptions<'a> { pub game_dir: &'a Path, pub account: Option<&'a Account>, pub memory_mb: u64, pub extra_jvm: &'a str, pub world: Option<&'a str> }

/// Hele kommandolinjen. Kræver en konto, der har bestået ejerskabstjekket i auth.rs.
pub fn arguments(prep: &Prep, o: &LaunchOptions) -> Res<Vec<String>> {
    let a = o.account.filter(|a| !a.access_token.is_empty() && !a.uuid.is_empty()).ok_or("Log ind med en konto, der ejer Minecraft, for at spille.")?;
    let v = &prep.version;
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let text = |x: &serde_json::Value| x.as_str().unwrap_or("").to_string();
    let vars = [
        ("quickPlaySingleplayer", o.world.unwrap_or("").into()),
        ("auth_player_name", a.name.clone()),
        ("auth_uuid", a.uuid.clone()),
        ("auth_access_token", a.access_token.clone()),
        ("auth_session", format!("token:{}:{}", a.access_token, a.uuid)),
        ("auth_xuid", a.xuid.clone()),
        ("clientid", a.client_id.clone()),
        ("user_type", "msa".into()),
        ("user_properties", "{}".into()),
        ("version_name", text(&v["id"])),
        ("version_type", text(&v["type"])),
        ("game_directory", s(o.game_dir)),
        ("assets_root", s(&prep.assets)),
        ("game_assets", s(&prep.game_assets)),
        ("assets_index_name", text(&v["assetIndex"]["id"])),
        ("natives_directory", s(&prep.natives)),
        ("launcher_name", "Stenhugger".into()),
        ("launcher_version", "0.1.0".into()),
        ("classpath", prep.classpath.iter().map(|p| s(p)).collect::<Vec<_>>().join(";")),
        ("classpath_separator", ";".into()),
        ("library_directory", s(&prep.libraries)),
    ];
    let quick_play = o.world.is_some() && can_quick_play(v);
    Ok(build_args(v, &ArgOptions { vars: &vars, memory_mb: o.memory_mb, extra_jvm: o.extra_jvm, log_arg: prep.log_arg.as_deref(), quick_play }, &this_host()))
}

pub fn launch(prep: &Prep, o: &LaunchOptions, on_line: Arc<dyn Fn(Line) + Send + Sync>) -> Res<Child> {
    let token = o.account.map(|a| a.access_token.clone()).unwrap_or_default();
    spawn(&prep.java, &arguments(prep, o)?, o.game_dir, token, on_line)
}

/// Starter processen og læser dens log. `token` bliver skjult i alt, der vises.
pub fn spawn(java: &Path, args: &[String], game_dir: &Path, token: String, on_line: Arc<dyn Fn(Line) + Send + Sync>) -> Res<Child> {
    std::fs::create_dir_all(game_dir).map_err(io)?;
    let mut child = Command::new(java).args(args).current_dir(game_dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|e| format!("Java kunne ikke startes: {e}"))?;
    let streams: [Box<dyn Read + Send>; 2] = [Box::new(child.stdout.take().unwrap()), Box::new(child.stderr.take().unwrap())];
    for stream in streams {
        let (token, on_line) = (token.clone(), on_line.clone());
        std::thread::spawn(move || {
            let mut r = BufReader::new(stream);
            let (mut parser, mut raw) = (LogParser::default(), vec![]);
            while r.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&raw).trim_end_matches(['\r', '\n']).to_string();
                // Gamle versioner skriver selv sessions-nøglen i loggen.
                if let Some(l) = parser.line(&text) { on_line(Line { text: if token.is_empty() { l.text.clone() } else { l.text.replace(&token, "•••") }, ..l }); }
                raw.clear();
            }
        });
    }
    Ok(child)
}
