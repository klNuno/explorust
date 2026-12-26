//! UI strings in English and French, picked from the user's UI language.

#[derive(Clone, Copy)]
pub struct Strings {
    pub new: &'static str,
    pub folder: &'static str,
    pub new_folder: &'static str,
    pub sort: &'static str,
    pub view: &'static str,
    pub details: &'static str,
    pub show: &'static str,
    pub navigation_pane: &'static str,
    pub details_pane: &'static str,
    pub preview_pane: &'static str,
    pub detail_labels: [&'static str; 3],
    pub items_selected: &'static str,
    pub search_in: &'static str,
    pub home: &'static str,
    pub sort_by: [&'static str; 4],
    pub ascending: &'static str,
    pub descending: &'static str,
    pub views: [&'static str; 8],
    pub select_all: &'static str,
    pub select_none: &'static str,
    pub properties: &'static str,
    pub clipboard_timeout: &'static str,
    pub close_tab: &'static str,
    pub close_other_tabs: &'static str,
    pub close_tabs_right: &'static str,
    pub duplicate_tab: &'static str,
    pub copy_address: &'static str,
    pub copy_address_text: &'static str,
    pub edit_address: &'static str,
    pub delete_history: &'static str,
    /// Cut, copy, paste, select all: the menu of a text box.
    pub text_box: [&'static str; 4],
}

pub const EN: Strings = Strings {
    new: "New",
    folder: "Folder",
    new_folder: "New folder",
    sort: "Sort",
    view: "View",
    details: "Details",
    show: "Show",
    navigation_pane: "Navigation pane",
    details_pane: "Details pane",
    preview_pane: "Preview pane",
    detail_labels: ["Type", "Size", "Date modified"],
    items_selected: "items selected",
    search_in: "Search",
    home: "Home",
    sort_by: ["Name", "Date modified", "Type", "Size"],
    ascending: "Ascending",
    descending: "Descending",
    views: ["Extra large icons", "Large icons", "Medium icons", "Small icons", "List", "Details", "Tiles", "Content"],
    select_all: "Select all",
    select_none: "Select none",
    properties: "Properties",
    clipboard_timeout: "The clipboard did not respond. Try pasting again.",
    close_tab: "Close tab",
    close_other_tabs: "Close other tabs",
    close_tabs_right: "Close tabs to the right",
    duplicate_tab: "Duplicate tab",
    copy_address: "Copy address",
    copy_address_text: "Copy address as text",
    edit_address: "Edit address",
    delete_history: "Delete history",
    text_box: ["Cut", "Copy", "Paste", "Select all"],
};

pub const FR: Strings = Strings {
    new: "Nouveau",
    folder: "Dossier",
    new_folder: "Nouveau dossier",
    sort: "Trier",
    view: "Afficher",
    details: "D\u{e9}tails",
    show: "Afficher",
    navigation_pane: "Volet de navigation",
    details_pane: "Volet des détails",
    preview_pane: "Volet de visualisation",
    detail_labels: ["Type", "Taille", "Modifi\u{e9} le"],
    items_selected: "\u{e9}l\u{e9}ments s\u{e9}lectionn\u{e9}s",
    search_in: "Rechercher dans :",
    home: "Accueil",
    sort_by: ["Nom", "Modifi\u{e9} le", "Type", "Taille"],
    ascending: "Croissant",
    descending: "D\u{e9}croissant",
    views: [
        "Tr\u{e8}s grandes ic\u{f4}nes",
        "Grandes ic\u{f4}nes",
        "Ic\u{f4}nes moyennes",
        "Petites ic\u{f4}nes",
        "Liste",
        "D\u{e9}tails",
        "Mosa\u{ef}ques",
        "Contenu",
    ],
    select_all: "S\u{e9}lectionner tout",
    select_none: "Ne rien s\u{e9}lectionner",
    properties: "Propri\u{e9}t\u{e9}s",
    clipboard_timeout: "Le presse-papiers ne répond pas. Réessayez de coller.",
    close_tab: "Fermer l'onglet",
    close_other_tabs: "Fermer les autres onglets",
    close_tabs_right: "Fermer les onglets à droite",
    duplicate_tab: "Dupliquer l'onglet",
    copy_address: "Copier l'adresse",
    copy_address_text: "Copier l'adresse en tant que texte",
    edit_address: "Modifier l'adresse",
    delete_history: "Supprimer l'historique",
    text_box: ["Couper", "Copier", "Coller", "Sélectionner tout"],
};

/// Strings for a UI language tag such as `fr-FR`; English for anything else.
pub fn for_language(tag: &str) -> &'static Strings {
    if tag.to_ascii_lowercase().starts_with("fr") { &FR } else { &EN }
}

/// The search box hint for the folder `title`.
pub fn search_hint(s: &Strings, title: &str) -> String {
    format!("{} {title}", s.search_in)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_pick() {
        assert_eq!(for_language("fr-FR").sort, "Trier");
        assert_eq!(for_language("FR").view, "Afficher");
        assert_eq!(for_language("en-US").sort, "Sort");
        assert_eq!(for_language("de-DE").sort, "Sort");
        assert_eq!(search_hint(&EN, "Users"), "Search Users");
    }
}
