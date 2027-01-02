use serde::Serialize;
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::sleep;
use std::time::Duration;

pub type Res<T> = Result<T, String>;
pub const ABORTED: &str = "afbrudt";
pub const OFFLINE: &str = "Ingen forbindelse til serveren. Tjek dit internet.";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const UA: &str = concat!("Stenhugger/", env!("CARGO_PKG_VERSION"));

/// Et stopsignal, der kan deles mellem tråde. `child` kan stoppes for sig selv.
#[derive(Clone, Default)]
pub struct Cancel(Vec<Arc<AtomicBool>>);

impl Cancel {
    pub fn new() -> Self { Cancel(vec![Arc::default()]) }
    pub fn child(&self) -> Self { let mut v = self.0.clone(); v.push(Arc::default()); Cancel(v) }
    pub fn stop(&self) { if let Some(f) = self.0.last() { f.store(true, SeqCst); } }
    pub fn stopped(&self) -> bool { self.0.iter().any(|f| f.load(SeqCst)) }
    pub fn check(&self) -> Res<()> { if self.stopped() { Err(ABORTED.into()) } else { Ok(()) } }
    pub fn sleep(&self, d: Duration) -> Res<()> {
        let end = std::time::Instant::now() + d;
        while std::time::Instant::now() < end { self.check()?; sleep(Duration::from_millis(50)); }
        self.check()
    }
}

pub fn now_ms() -> i64 { chrono::Utc::now().timestamp_millis() }
pub fn new_id() -> String { uuid::Uuid::new_v4().to_string() }
pub fn io(e: std::io::Error) -> String { e.to_string() }

/// Som join, men nægter at forlade base-mappen.
pub fn safe_join(base: &Path, rel: &str) -> Res<PathBuf> {
    let bad = || format!("Ugyldig filsti: {rel}");
    if rel.contains(':') { return Err(bad()); }
    let mut out = base.to_path_buf();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return Err(bad()),
        }
    }
    Ok(out)
}

pub fn sha1_file(file: &Path) -> Res<String> {
    let mut f = File::open(file).map_err(io)?;
    let mut hash = Sha1::new();
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(io)?;
        if n == 0 { return Ok(format!("{:x}", hash.finalize())); }
        hash.update(&buf[..n]);
    }
}

pub fn is_good(file: &Path, size: Option<u64>, sha1: Option<&str>, full: bool) -> bool {
    let Ok(meta) = fs::metadata(file) else { return false };
    if !meta.is_file() || size.is_some_and(|s| s != meta.len()) { return false; }
    match sha1 { Some(want) if full => sha1_file(file).is_ok_and(|s| s == want), _ => true }
}

pub fn read_json(file: &Path) -> Res<Value> {
    serde_json::from_slice(&fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?).map_err(|e| format!("{}: {e}", file.display()))
}

/// Skriver ved siden af og skifter ud til sidst, så en afbrydelse aldrig efterlader en halv fil.
pub fn write_file(file: &Path, data: &[u8]) -> Res<()> {
    if let Some(dir) = file.parent() { fs::create_dir_all(dir).map_err(io)?; }
    let tmp = beside(file, "tmp");
    // Skal ligge på disken, før den får navnet. Ellers kan et strømsvigt efterlade en tom fil på den gamles plads.
    let save = || { let mut f = File::create(&tmp)?; std::io::Write::write_all(&mut f, data)?; f.sync_all() };
    save().and_then(|_| fs::rename(&tmp, file)).map_err(|e| { let _ = fs::remove_file(&tmp); io(e) })
}

pub fn write_json<T: Serialize>(file: &Path, data: &T) -> Res<()> {
    write_file(file, &serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?)
}

pub fn beside(file: &Path, ext: &str) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(format!(".{}.{ext}", new_id()));
    s.into()
}

/* ---------- Net ---------- */

pub struct HttpErr { pub status: Option<u16>, pub msg: String, pub body: Value }

impl From<HttpErr> for String { fn from(e: HttpErr) -> String { e.msg } }

fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        ureq::AgentBuilder::new().user_agent(UA).max_idle_connections_per_host(16).max_idle_connections(64)
            .timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(30)).timeout_write(Duration::from_secs(30)).build()
    })
}

pub fn host(url: &str) -> &str { url.split("://").nth(1).unwrap_or(url).split('/').next().unwrap_or(url) }

pub enum Body<'a> { None, Json(&'a Value), Form(&'a [(&'a str, &'a str)]) }

pub fn request(url: &str, body: Body, token: Option<&str>) -> Result<Value, HttpErr> {
    let req = match body { Body::None => agent().get(url), _ => agent().post(url) }.set("Accept", "application/json");
    let req = match token { Some(t) => req.set("Authorization", &format!("Bearer {t}")), None => req };
    let res = match body { Body::None => req.call(), Body::Json(v) => req.send_json(v), Body::Form(f) => req.send_form(f) };
    match res {
        Ok(r) => r.into_json().map_err(|e| HttpErr { status: None, msg: format!("{} sendte et ugyldigt svar: {e}", host(url)), body: Value::Null }),
        Err(ureq::Error::Status(code, r)) => Err(HttpErr { status: Some(code), msg: format!("{} svarede {code}", host(url)), body: r.into_json().unwrap_or(Value::Null) }),
        Err(ureq::Error::Transport(_)) => Err(HttpErr { status: None, msg: OFFLINE.into(), body: Value::Null }),
    }
}

pub fn get_json(url: &str) -> Result<Value, HttpErr> { request(url, Body::None, None) }

/// En lille fil, højst `max` bytes.
pub fn get_bytes(url: &str, max: u64) -> Res<Vec<u8>> {
    let r = agent().get(url).call().map_err(|e| match e { ureq::Error::Status(code, _) => format!("{} svarede {code}", host(url)), ureq::Error::Transport(_) => OFFLINE.into() })?;
    let mut out = vec![];
    r.into_reader().take(max + 1).read_to_end(&mut out).map_err(io)?;
    if out.len() as u64 > max { Err(format!("{} sendte for meget", host(url))) } else { Ok(out) }
}

/// Gør en tekst klar til at stå i en webadresse.
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[derive(Clone, Debug, Default)]
pub struct Task { pub url: String, pub dest: PathBuf, pub size: Option<u64>, pub sha1: Option<String>, pub seed: Option<PathBuf> }

/// Forges server er tit nede. Alt andet end Forges egne filer ligger også på Maven Central.
pub fn mirror(url: &str) -> Option<String> {
    let path = url.strip_prefix("https://maven.minecraftforge.net/")?;
    (!path.starts_with("net/minecraftforge/") && !path.starts_with("de/oceanlabs/")).then(|| format!("https://repo1.maven.org/maven2/{path}"))
}

fn fetch(task: &Task, url: &str, tmp: &Path, cancel: &Cancel, on_bytes: &(dyn Fn(i64) + Sync), got: &mut u64) -> Res<()> {
    let res = agent().get(url).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("{} svarede {code}", host(url)),
        ureq::Error::Transport(_) => "ingen forbindelse".to_string(),
    })?;
    let mut from = res.into_reader();
    let mut to = File::create(tmp).map_err(io)?;
    let mut hash = Sha1::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        cancel.check()?;
        let n = from.read(&mut buf).map_err(io)?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
        to.write_all(&buf[..n]).map_err(io)?;
        *got += n as u64;
        on_bytes(n as i64);
    }
    if task.size.is_some_and(|s| s != *got) { return Err("forkert filstørrelse".into()); }
    if task.sha1.as_ref().is_some_and(|s| *s != format!("{:x}", hash.finalize())) { return Err("forkert kontrolsum".into()); }
    Ok(())
}

/// Henter én fil og kontrollerer størrelse og SHA-1, før den lægges på plads. En lokal kopi (seed) bruges, hvis den passer.
pub fn download(task: &Task, cancel: &Cancel, on_bytes: &(dyn Fn(i64) + Sync)) -> Res<()> {
    cancel.check()?;
    if let Some(dir) = task.dest.parent() { fs::create_dir_all(dir).map_err(io)?; }
    let tmp = beside(&task.dest, "part");
    let result = (|| {
        if let (Some(seed), Some(sha1)) = (&task.seed, &task.sha1) {
            if is_good(seed, task.size, Some(sha1), true) {
                fs::copy(seed, &tmp).map_err(io)?;
                on_bytes(task.size.unwrap_or(0) as i64);
                return fs::rename(&tmp, &task.dest).map_err(io);
            }
        }
        let other = mirror(&task.url);
        let mut first = None;
        for attempt in 1.. {
            let mut got = 0;
            // Hvert andet forsøg går til den anden server, hvis der er en.
            let url = other.as_ref().filter(|_| attempt % 2 == 0).unwrap_or(&task.url);
            match fetch(task, url, &tmp, cancel, on_bytes, &mut got) {
                Ok(()) => return fs::rename(&tmp, &task.dest).map_err(io),
                Err(e) => {
                    on_bytes(-(got as i64));
                    cancel.check()?;
                    if attempt >= 4 { return Err(format!("Kunne ikke hente {}: {e}", task.dest.file_name().unwrap_or_default().to_string_lossy(), e = first.unwrap_or(e))); }
                    first.get_or_insert(e);
                    cancel.sleep(Duration::from_millis(400 << attempt))?;
                }
            }
        }
        unreachable!()
    })();
    let _ = fs::remove_file(&tmp);
    result
}

/// Kører `f` på alle elementer i flere tråde. Den første fejl vinder, og `on_error` kan stoppe resten.
pub fn pool<T: Sync>(items: &[T], threads: usize, on_error: &(dyn Fn() + Sync), f: impl Fn(&T) -> Res<()> + Sync) -> Res<()> {
    let next = AtomicUsize::new(0);
    let error: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..threads.min(items.len()) {
            s.spawn(|| {
                while error.lock().unwrap().is_none() {
                    let Some(item) = items.get(next.fetch_add(1, SeqCst)) else { return };
                    if let Err(e) = f(item) { error.lock().unwrap().get_or_insert(e); on_error(); }
                }
            });
        }
    });
    match error.into_inner().unwrap() { Some(e) => Err(e), None => Ok(()) }
}

/// Henter alt, der mangler. Eksisterende filer tjekkes på størrelse, eller på SHA-1 hvis `full`.
pub fn download_all(tasks: Vec<Task>, cancel: &Cancel, full: bool, progress: &(dyn Fn(u64, u64) + Sync)) -> Res<()> {
    let mut seen = HashSet::new();
    let unique: Vec<Task> = tasks.into_iter().filter(|t| seen.insert(t.dest.clone())).collect();
    let missing = Mutex::new(vec![]);
    pool(&unique, 16, &|| {}, |t| {
        cancel.check()?;
        if !is_good(&t.dest, t.size, t.sha1.as_deref(), full) { missing.lock().unwrap().push(t.clone()); }
        Ok(())
    })?;
    let missing = missing.into_inner().unwrap();
    let total: u64 = missing.iter().filter_map(|t| t.size).sum();
    let done = AtomicI64::new(0);
    progress(0, total);
    let both = cancel.child();
    pool(&missing, 16, &|| both.stop(), |t| {
        download(t, &both, &|n| { let d = done.fetch_add(n, SeqCst) + n; progress(d.max(0) as u64, total); })
    })?;
    cancel.check()
}
