//! The emoji, symbol and kaomoji tables, and the search in them. The text stays in the exe: an
//! entry only points into it.

static EMOJI: &str = include_str!("../data/emoji.txt");
static SYMBOLS: &str = include_str!("../data/symbols.txt");
static KAOMOJI: &str = include_str!("../data/kaomoji.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Recent,
    Smileys,
    People,
    Animals,
    Food,
    Travel,
    Activities,
    Objects,
    Signs,
    Flags,
    Symbols,
    Kaomoji,
}

impl Group {
    pub const ALL: [Group; 12] = [
        Group::Recent, Group::Smileys, Group::People, Group::Animals, Group::Food, Group::Travel,
        Group::Activities, Group::Objects, Group::Signs, Group::Flags, Group::Symbols, Group::Kaomoji,
    ];

    /// The group of a `#name` line of emoji.txt.
    fn of_heading(name: &str) -> Option<Group> {
        Some(match name {
            "smileys" => Group::Smileys,
            "people" => Group::People,
            "animals" => Group::Animals,
            "food" => Group::Food,
            "travel" => Group::Travel,
            "activities" => Group::Activities,
            "objects" => Group::Objects,
            "signs" => Group::Signs,
            "flags" => Group::Flags,
            _ => return None,
        })
    }

    /// What stands for the group in the strip.
    pub fn mark(self) -> &'static str {
        match self {
            Group::Recent => "\u{E81C}",
            Group::Smileys => "🙂",
            Group::People => "👋",
            Group::Animals => "🐻",
            Group::Food => "🍔",
            Group::Travel => "🚗",
            Group::Activities => "⚽",
            Group::Objects => "💡",
            Group::Signs => "❤",
            Group::Flags => "🚩",
            Group::Symbols => "Ω",
            Group::Kaomoji => ";-)",
        }
    }
}

/// Where a skin tone goes in an emoji.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tones {
    None,
    First,
    FirstAndLast,
}

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub text: &'static str,
    pub group: Group,
    pub tones: Tones,
    en: &'static str,
    fr: &'static str,
    words: &'static str,
}

impl Entry {
    /// Its name in the UI's language; empty for a kaomoji, and in French for the symbols CLDR
    /// names in English only.
    pub fn name(&self, french: bool) -> &'static str {
        if french { self.fr } else { self.en }
    }

    /// The emoji without a tone, then with each of the five.
    pub fn toned(&self) -> Vec<String> {
        let mut all = vec![self.text.to_string()];
        if self.tones == Tones::None {
            return all;
        }
        for tone in '\u{1F3FB}'..='\u{1F3FF}' {
            let mut chars = self.text.chars();
            let mut s = String::from_iter(chars.next());
            s.push(tone);
            // The tone takes the place of the "drawn in colour" mark.
            s.push_str(chars.as_str().trim_start_matches('\u{FE0F}'));
            if self.tones == Tones::FirstAndLast {
                s.push(tone);
            }
            all.push(s);
        }
        all
    }
}

/// Every entry, in the order the panel shows them.
pub fn all() -> Vec<Entry> {
    let mut out = Vec::with_capacity(2300);
    let mut group = Group::Smileys;
    for line in EMOJI.lines() {
        if let Some(name) = line.strip_prefix('#') && let Some(g) = Group::of_heading(name) {
            group = g;
        } else {
            out.extend(named(line, group));
        }
    }
    out.extend(SYMBOLS.lines().filter_map(|l| named(l, Group::Symbols)));
    out.extend(KAOMOJI.lines().filter_map(|l| {
        let (text, words) = l.split_once('\t')?;
        Some(Entry { text, group: Group::Kaomoji, tones: Tones::None, en: "", fr: "", words })
    }));
    out
}

fn named(line: &'static str, group: Group) -> Option<Entry> {
    let mut f = line.split('\t');
    let text = f.next()?;
    let tones = match f.next()? {
        "1" => Tones::First,
        "2" => Tones::FirstAndLast,
        _ => Tones::None,
    };
    Some(Entry { text, group, tones, en: f.next()?, fr: f.next()?, words: f.next()? })
}

/// Lower case without accents, as the tables' search words are written.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ÿ' | 'ý' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '’' => out.push('\''),
            '\u{300}'..='\u{36F}' => {}
            _ => out.push(c),
        }
    }
    out
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// The entries that answer `query`, best first: every word of the query starts a word of the
/// entry, in either language. A name that starts with the query comes first, then a query word in
/// a name, then the other search words. The text itself (`:-)`, an emoji) is found too.
pub fn search(entries: &[Entry], query: &str) -> Vec<usize> {
    let trimmed = query.trim();
    let query = fold(trimmed);
    let asked: Vec<&str> = words(&query).collect();
    let mut found: Vec<(u8, usize)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        if !trimmed.is_empty() && (e.text == trimmed || (asked.is_empty() && e.text.starts_with(trimmed))) {
            found.push((0, i));
            continue;
        }
        if asked.is_empty() {
            continue;
        }
        let (en, fr) = (fold(e.en), fold(e.fr));
        let in_name = |q: &str| words(&en).chain(words(&fr)).any(|w| w.starts_with(q));
        let anywhere = |q: &str| in_name(q) || words(e.words).any(|w| w.starts_with(q));
        if !asked.iter().all(|q| anywhere(q)) {
            continue;
        }
        let rank = if en.starts_with(&query) || fr.starts_with(&query) {
            1
        } else if asked.iter().all(|q| in_name(q)) {
            2
        } else {
            3
        };
        found.push((rank, i));
    }
    found.sort_by_key(|&(rank, _)| rank);
    found.into_iter().map(|(_, i)| i).collect()
}

/// Whether a font draws `text` as the one picture it stands for. `has`: the font has a glyph for
/// a character; `width`: how wide it sets a text. A sequence the font does not know falls apart
/// into its pieces and is as wide as they are together (a country flag set as two letters too).
pub fn drawable(text: &str, has: impl Fn(char) -> bool, width: impl Fn(&str) -> f32) -> bool {
    let joins = |c: char| c == '\u{200D}' || c == '\u{FE0F}';
    if !text.chars().all(|c| joins(c) || has(c)) {
        return false;
    }
    let is_flag = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
    let parts: Vec<String> = if text.chars().all(is_flag) {
        text.chars().map(String::from).collect()
    } else {
        text.split('\u{200D}').map(String::from).collect()
    };
    parts.len() < 2 || width(text) < 0.8 * parts.iter().map(|p| width(p)).sum::<f32>()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: &str) -> Vec<&'static str> {
        let entries = all();
        search(&entries, query).into_iter().map(|i| entries[i].text).collect()
    }

    #[test]
    fn the_tables_hold_every_group_whole() {
        let entries = all();
        for group in Group::ALL.into_iter().filter(|g| *g != Group::Recent) {
            assert!(entries.iter().filter(|e| e.group == group).count() >= 50, "{group:?}");
        }
        assert_eq!(entries.iter().filter(|e| !matches!(e.group, Group::Symbols | Group::Kaomoji)).count(), 1914);
        let lines = EMOJI.lines().filter(|l| l.contains('\t')).count() + SYMBOLS.lines().count() + KAOMOJI.lines().count();
        assert_eq!(entries.len(), lines, "a line was dropped");
        for e in entries.iter().filter(|e| e.group != Group::Kaomoji) {
            assert!(!e.en.is_empty() && (!e.fr.is_empty() || e.group == Group::Symbols), "{} has no name", e.text);
        }
    }

    #[test]
    fn found_in_french_and_in_english_with_or_without_accents() {
        assert_eq!(found("pizza")[0], "🍕");
        for query in ["cœur rouge", "coeur rouge", "red heart", "CŒUR ROUGE"] {
            assert_eq!(found(query)[0], "❤️", "{query}");
        }
        assert!(found("fete").contains(&"🎉") && found("fête").contains(&"🎉"));
        assert!(found("france").contains(&"🇫🇷"));
        assert!(found("chat").contains(&"🐈") && found("cat").contains(&"🐈"));
        assert!(found("zzzzqq").is_empty() && found("  ").is_empty());
    }

    #[test]
    fn every_word_of_the_query_counts() {
        let both = found("chat rire");
        assert!(both.contains(&"😹") && !both.contains(&"🐈"), "{both:?}");
    }

    #[test]
    fn a_kaomoji_is_found_by_its_text() {
        assert_eq!(found(":-)")[0], ":-)");
        assert!(found("coche").contains(&"✓"));
        assert!(found("hausser").contains(&"¯\\_(ツ)_/¯"));
    }

    #[test]
    fn a_tone_replaces_the_colour_mark_and_goes_on_both_people() {
        let entries = all();
        let toned = |text: &str| entries.iter().find(|e| e.text == text).unwrap().toned();
        assert_eq!(toned("👋")[1], "👋🏻");
        assert_eq!(toned("🕵️‍♂️")[3], "🕵🏽‍♂️");
        assert_eq!(toned("🧑‍🤝‍🧑")[5], "🧑🏿‍🤝‍🧑🏿");
        assert_eq!(toned("🍕"), ["🍕"]);
    }

    #[test]
    fn a_sequence_the_font_does_not_know_is_not_drawable() {
        let known = |t: &str| if t == "👩‍🚀" { 1.0 } else { t.chars().filter(|c| *c != '\u{200D}' && *c != '\u{FE0F}').count() as f32 };
        let has = |c: char| c != '\u{1FAEA}';
        assert!(drawable("😀", has, known));
        assert!(drawable("👩‍🚀", has, known));
        assert!(!drawable("👩‍🦼", has, known), "it falls apart into two pictures");
        assert!(!drawable("🇫🇷", has, known), "two letters");
        assert!(!drawable("\u{1FAEA}", has, known), "no glyph");
    }
}
