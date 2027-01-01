//! Microsoft-login med enhedskode: brugeren skriver kun sin adgangskode på microsoft.com.
use crate::files::{host, now_ms, request, Body, Cancel, Res};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const OAUTH: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0";
const MC: &str = "https://api.minecraftservices.com";
const SCOPE: &str = "XboxLive.signin offline_access";

#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Account { pub client_id: String, pub name: String, pub uuid: String, pub xuid: String, pub access_token: String, pub expires_at: i64, pub refresh_token: String }

/// `server` er sand, når serveren har svaret nej (modsat manglende net).
struct AuthErr { msg: String, server: bool, body: Value }
type ARes<T> = Result<T, AuthErr>;

fn call(url: &str, body: Body, token: Option<&str>, errors: &[(u16, &str)]) -> ARes<Value> {
    request(url, body, token).map_err(|e| match e.status {
        None => AuthErr { msg: e.msg, server: false, body: Value::Null },
        Some(s) if s >= 500 || s == 429 => AuthErr { msg: format!("{} svarede {s}. Prøv igen om lidt.", host(url)), server: false, body: Value::Null },
        Some(s) => {
            let own = errors.iter().find(|x| x.0 == s).map(|x| x.1.to_string());
            let theirs = e.body["error_description"].as_str().and_then(|d| d.lines().next()).map(String::from);
            AuthErr { msg: own.or(theirs).unwrap_or(e.msg), server: true, body: e.body }
        }
    })
}

fn xsts_error(body: &Value) -> Option<&'static str> {
    Some(match body["XErr"].as_u64()? {
        2148916233 => "Kontoen har ingen Xbox-profil. Opret en på xbox.com og prøv igen.",
        2148916235 => "Xbox Live er ikke tilgængelig i kontoens land.",
        2148916236 | 2148916237 => "Kontoen kræver aldersbekræftelse på xbox.com.",
        2148916238 => "Børnekontoen skal føjes til en Microsoft-familie af en voksen.",
        _ => return None,
    })
}

pub struct Code { pub user: String, device: String, interval: u64, expires: u64 }

pub fn start_login(client_id: &str) -> Res<Code> {
    let v = call(&format!("{OAUTH}/devicecode"), Body::Form(&[("client_id", client_id), ("scope", SCOPE)]), None, &[]).map_err(|e| e.msg)?;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Ok(Code { user: s("user_code"), device: s("device_code"), interval: v["interval"].as_u64().unwrap_or(5), expires: v["expires_in"].as_u64().unwrap_or(900) })
}

pub fn wait_for_login(client_id: &str, code: &Code, cancel: &Cancel) -> Res<Account> {
    let mut interval = code.interval;
    let end = std::time::Instant::now() + Duration::from_secs(code.expires);
    while std::time::Instant::now() < end {
        cancel.sleep(Duration::from_secs(interval))?;
        let form = [("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("client_id", client_id), ("device_code", code.device.as_str())];
        match call(&format!("{OAUTH}/token"), Body::Form(&form), None, &[]) {
            Ok(tokens) => { cancel.check()?; return minecraft_login(client_id, &tokens, "").map_err(|e| e.msg); }
            Err(e) => match e.body["error"].as_str() {
                Some("authorization_pending") => {}
                Some("slow_down") => interval += 5,
                Some("authorization_declined") => return Err("Login blev afvist.".into()),
                Some("expired_token") => break,
                _ if !e.server => {} // nettet var væk et øjeblik; koden gælder stadig
                _ => return Err(e.msg),
            },
        }
    }
    Err("Koden er udløbet. Start login igen.".into())
}

fn minecraft_login(client_id: &str, tokens: &Value, old_refresh: &str) -> ARes<Account> {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let xbl = call("https://user.auth.xboxlive.com/user/authenticate", Body::Json(&json!({
        "Properties": { "AuthMethod": "RPS", "SiteName": "user.auth.xboxlive.com", "RpsTicket": format!("d={}", s(&tokens["access_token"])) },
        "RelyingParty": "http://auth.xboxlive.com", "TokenType": "JWT",
    })), None, &[])?;
    let xsts = call("https://xsts.auth.xboxlive.com/xsts/authorize", Body::Json(&json!({
        "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl["Token"]] },
        "RelyingParty": "rp://api.minecraftservices.com/", "TokenType": "JWT",
    })), None, &[]).map_err(|e| match xsts_error(&e.body) { Some(m) => AuthErr { msg: m.into(), ..e }, None => e })?;
    let who = &xsts["DisplayClaims"]["xui"][0];
    let mc = call(&format!("{MC}/authentication/login_with_xbox"), Body::Json(&json!({ "identityToken": format!("XBL3.0 x={};{}", s(&who["uhs"]), s(&xsts["Token"])) })), None,
        &[(403, "Stenhugger er ikke godkendt til Minecraft-login af Microsoft endnu. Prøv igen, når godkendelsen er på plads.")])?;
    let access = s(&mc["access_token"]);
    let profile = call(&format!("{MC}/minecraft/profile"), Body::None, Some(&access), &[(404, "Kontoen ejer ikke Minecraft: Java Edition, eller har ikke valgt et spillernavn.")])?;
    let refresh = s(&tokens["refresh_token"]);
    Ok(Account {
        client_id: client_id.into(), name: s(&profile["name"]), uuid: s(&profile["id"]), xuid: s(&who["xid"]), access_token: access,
        expires_at: now_ms() + mc["expires_in"].as_i64().unwrap_or(0) * 1000, refresh_token: if refresh.is_empty() { old_refresh.into() } else { refresh },
    })
}

/// Giver en konto med gyldig adgangsnøgle. Uden net bruges den gemte, så singleplayer stadig virker.
pub fn refresh(a: &Account, cancel: &Cancel) -> Res<Account> {
    if a.expires_at - now_ms() > 600_000 { return Ok(a.clone()); }
    let form = [("grant_type", "refresh_token"), ("client_id", a.client_id.as_str()), ("refresh_token", a.refresh_token.as_str()), ("scope", SCOPE)];
    match call(&format!("{OAUTH}/token"), Body::Form(&form), None, &[]).and_then(|t| minecraft_login(&a.client_id, &t, &a.refresh_token)) {
        Ok(n) => Ok(n),
        Err(e) => {
            cancel.check()?;
            if e.body["error"] == "invalid_grant" { return Err("Dit login er udløbet. Log ud og ind igen.".into()); }
            if e.server { Err(e.msg) } else { Ok(a.clone()) }
        }
    }
}
