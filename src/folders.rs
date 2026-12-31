//! Navne til instansernes mapper. Id'et er stadig nøglen; mappen hedder noget, et menneske kan kende.
use std::path::{Component, Path};

/// Navnet uden det, Windows ikke tillader, eller Java ikke kan finde: '!' og ';' har betydning i Javas
/// egne stier, og tegn uden for det vestlige alfabet når ikke helt frem på kommandolinjen.
pub fn name_for(name: &str) -> String {
    let kept: String = name.chars().filter(|&c| (c.is_alphanumeric() && c <= '\u{ff}') || c == ' ' || "._-()[]#&+,'@=".contains(c)).collect();
    let tidy = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let tidy = tidy.trim_end_matches(['.', ' ']);
    if tidy.is_empty() { return "instans".into(); }
    // CON, NUL, COM1 og så videre er enheder i Windows, også med en endelse.
    let stem = tidy.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|r| r.chars().count() == 1 && "0123456789¹²³".contains(r));
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") { format!("_{tidy}") } else { tidy.into() }
}

/// Om mappen allerede hedder det, den skal, med eller uden et nummer til sidst.
pub fn fits(folder: &str, base: &str) -> bool {
    folder == base || folder.strip_prefix(base).and_then(|r| r.strip_prefix(" (")).and_then(|r| r.strip_suffix(')')).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Det første ledige navn: "123", "123 (2)", "123 (3)".
pub fn free(base: &str, taken: impl Fn(&str) -> bool) -> String {
    (1..).map(|n| if n == 1 { base.to_string() } else { format!("{base} ({n})") }).find(|f| !taken(f)).unwrap()
}

/// Kun ét almindeligt mappenavn. En rettet fil må ikke kunne pege launcheren et andet sted hen.
pub fn valid(folder: &str) -> bool {
    let mut c = Path::new(folder).components();
    !folder.contains(':') && matches!((c.next(), c.next()), (Some(Component::Normal(p)), None) if p == folder)
}
