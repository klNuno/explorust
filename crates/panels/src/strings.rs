//! The panels' text in English (the default) and French, picked from the Windows UI language.

use crate::table::Group;

pub struct Strings {
    pub french: bool,
    pub search: &'static str,
    pub history_off: &'static str,
    pub turn_on: &'static str,
    pub empty: &'static str,
    pub denied: &'static str,
    pub no_results: &'static str,
}

static EN: Strings = Strings {
    french: false,
    search: "Search",
    history_off: "Clipboard history is off",
    turn_on: "Turn on",
    empty: "Nothing copied yet",
    denied: "Windows did not give the history",
    no_results: "No results",
};

static FR: Strings = Strings {
    french: true,
    search: "Rechercher",
    history_off: "L'historique du presse-papiers est désactivé",
    turn_on: "Activer",
    empty: "Rien de copié pour l'instant",
    denied: "Windows n'a pas donné l'historique",
    no_results: "Aucun résultat",
};

/// French for any French LANGID (primary language 0x0C), English otherwise.
pub fn for_langid(langid: u16) -> &'static Strings {
    if langid & 0x3FF == 0x0C { &FR } else { &EN }
}

impl Strings {
    pub fn group(&self, group: Group) -> &'static str {
        let (en, fr) = match group {
            Group::Recent => ("Recent", "Récents"),
            Group::Smileys => ("Smileys and emotion", "Émoticônes et émotions"),
            Group::People => ("People", "Personnes"),
            Group::Animals => ("Animals and nature", "Animaux et nature"),
            Group::Food => ("Food and drink", "Nourriture et boissons"),
            Group::Travel => ("Travel and places", "Voyages et lieux"),
            Group::Activities => ("Activities", "Activités"),
            Group::Objects => ("Objects", "Objets"),
            Group::Signs => ("Signs", "Signes"),
            Group::Flags => ("Flags", "Drapeaux"),
            Group::Symbols => ("Symbols", "Symboles"),
            Group::Kaomoji => ("Kaomoji", "Kaomojis"),
        };
        if self.french { fr } else { en }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_for_every_french_locale_and_english_otherwise() {
        assert!(for_langid(0x040C).french && for_langid(0x0C0C).french);
        assert!(!for_langid(0x0409).french && !for_langid(0x0407).french);
    }
}
