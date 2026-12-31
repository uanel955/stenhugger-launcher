//! Terningens navne: et forled og et efterled, der passer sammen på dansk uanset parringen.
const FIRST: [&str; 24] = ["Kobber", "Måne", "Tåge", "Storm", "Obsidian", "Skygge", "Ild", "Frost", "Rav", "Drage", "Ulve", "Torden", "Granit", "Nord", "Stjerne", "Mos", "Sølv", "Krystal", "Rune", "Lava", "Ravne", "Jern", "Smaragd", "Trolde"];
const LAST: [&str; 18] = ["borgen", "dalen", "havnen", "skoven", "bjerget", "riget", "øen", "minen", "tårnet", "lejren", "porten", "fortet", "smedjen", "kløften", "holmen", "hulen", "templet", "broen"];

fn pick(n: usize) -> usize { (uuid::Uuid::new_v4().as_u128() % n as u128) as usize }

/// Et navn, der ikke er brugt. Er alle mod forventning brugt, må det gerne være en gentagelse.
pub fn random(used: impl Fn(&str) -> bool) -> String {
    let mut name = String::new();
    for _ in 0..200 {
        name = format!("{}{}", FIRST[pick(FIRST.len())], LAST[pick(LAST.len())]);
        if !used(&name) { break; }
    }
    name
}

/// Et kast med en sekssidet terning.
pub fn die() -> u8 { pick(6) as u8 + 1 }
