use super::*;
use crate::clip::Entry;

fn emoji() -> Model {
    let mut m = Model::new();
    m.animate = false;
    m.set_table(table::all());
    m.open(Page::Emoji);
    m
}

fn clipboard(texts: &[&str]) -> Model {
    let mut m = Model::new();
    m.animate = false;
    m.open(Page::Clipboard);
    m.set_history(History::On, texts.iter().map(|t| Entry::text(format!("id-{t}"), t)).collect());
    m
}

fn type_text(m: &mut Model, text: &str) {
    text.chars().for_each(|c| m.type_char(c));
}

fn insert(e: Effect) -> String {
    match e {
        Effect::Insert(t) => t,
        _ => panic!("nothing was inserted"),
    }
}

fn middle(f: Frame) -> (f32, f32) {
    (f[0] + f[2] / 2.0, f[1] + f[3] / 2.0)
}

/// The highlight is in the scrolled part of the pane, whole.
fn in_view(m: &Model) -> bool {
    let (view, at) = (m.view(), m.glide.shown().unwrap().0);
    at[1] >= view[1] - 0.1 && at[1] + at[3] <= view[1] + view[3] + 0.1
}

#[test]
fn enter_pastes_the_newest_entry_and_delete_removes_the_highlighted_one() {
    let mut m = clipboard(&["new", "old"]);
    assert!(m.key(Key::Enter) == Effect::Paste("id-new".into()));
    m.key(Key::Down);
    assert!(m.key(Key::Delete) == Effect::Delete("id-old".into()));
    m.set_history(History::On, vec![Entry::text("id-new".into(), "new")]);
    assert_eq!(m.selected, Some(Target::Item(0)), "the highlight went out of the list");
    m.set_history(History::On, vec![]);
    assert!(m.key(Key::Enter) == Effect::None && !m.can_clear());
}

#[test]
fn an_enter_right_behind_a_delete_pastes_the_next_entry() {
    let mut m = clipboard(&["one", "two", "three"]);
    assert!(m.key(Key::Delete) == Effect::Delete("id-one".into()));
    assert!(m.key(Key::Enter) == Effect::Paste("id-two".into()), "Windows has not answered yet");
    m.key(Key::End);
    assert!(m.key(Key::Delete) == Effect::Delete("id-three".into()));
    assert!(m.key(Key::Enter) == Effect::Paste("id-two".into()));
}

#[test]
fn typing_filters_the_entries_and_escape_closes() {
    let mut m = clipboard(&["alpha", "beta", "alphabet"]);
    type_text(&mut m, "ALPHAB");
    assert!(m.cells.len() == 1 && m.key(Key::Enter) == Effect::Paste("id-alphabet".into()));
    m.key(Key::BackWord);
    assert_eq!(m.cells.len(), 3);
    assert!(m.key(Key::Escape) == Effect::Close);
}

#[test]
fn a_history_that_is_off_offers_one_button() {
    let mut m = Model::new();
    m.open(Page::Clipboard);
    assert_eq!(m.selected, None, "nothing is claimed before Windows answers");
    m.set_history(History::Off, vec![]);
    assert!(m.key(Key::Enter) == Effect::Enable);
    let (x, y) = middle(m.frame_of(Target::Enable).unwrap());
    assert!(m.click(x, y) == Effect::Enable);
}

#[test]
fn a_click_pastes_and_the_cross_deletes() {
    let mut m = clipboard(&["one", "two"]);
    let (x, y) = middle(m.frame_of(Target::Item(1)).unwrap());
    m.hover(x, y);
    assert!(m.click(x, y) == Effect::Paste("id-two".into()));
    let (x, y) = middle(m.delete_frame().unwrap());
    assert!(m.click(x, y) == Effect::Delete("id-two".into()));
    let (x, y) = middle(m.frame_of(Target::Clear).unwrap());
    assert!(m.click(x, y) == Effect::Clear);
}

#[test]
fn an_emoji_is_found_and_inserted_and_the_panel_stays_open() {
    let mut m = emoji();
    type_text(&mut m, "cœur rouge");
    assert_eq!(insert(m.key(Key::Enter)), "❤️");
    assert_eq!(m.query, "cœur rouge");
}

#[test]
fn every_key_keeps_the_highlight_in_view_from_one_end_to_the_other() {
    let mut m = emoji();
    let mut downs = 0;
    loop {
        let before = m.selected;
        m.key(Key::Down);
        assert!(in_view(&m), "{:?}", m.selected);
        if m.selected == before {
            break;
        }
        downs += 1;
    }
    assert!(downs > 200);
    for key in [Key::PageUp, Key::End, Key::Up, Key::Left, Key::PageDown, Key::Right, Key::Home, Key::PageDown] {
        m.key(key);
        assert!(in_view(&m), "{key:?}");
    }
    m.key(Key::Home);
    assert_eq!((m.selected, m.scroll()), (Some(Target::Item(0)), 0.0));
}

#[test]
fn down_and_up_keep_the_column() {
    let mut m = emoji();
    for _ in 0..3 {
        m.key(Key::Right);
    }
    m.key(Key::Down);
    assert_eq!(m.selected, Some(Target::Item(11)));
    m.key(Key::Up);
    assert_eq!(m.selected, Some(Target::Item(3)));
}

#[test]
fn tab_goes_round_the_items_the_groups_and_the_rail() {
    let mut m = emoji();
    m.key(Key::Tab);
    assert!(matches!(m.selected, Some(Target::Group(_))));
    m.key(Key::Tab);
    assert_eq!(m.selected, Some(Target::Page(Page::Emoji)));
    m.key(Key::Up);
    m.key(Key::Enter);
    assert_eq!(m.page, Page::Clipboard);
    m.key(Key::Down);
    m.key(Key::Enter);
    m.key(Key::Tab);
    assert_eq!((m.page, m.selected), (Page::Emoji, Some(Target::Item(0))));
    m.key(Key::BackTab);
    assert_eq!(m.selected, Some(Target::Page(Page::Emoji)));
}

#[test]
fn a_group_of_the_strip_scrolls_to_it() {
    let mut m = emoji();
    for (i, group) in Group::ALL.into_iter().enumerate().filter(|(_, g)| !matches!(g, Group::Recent | Group::Kaomoji)) {
        let (x, y) = middle(group_frame(i));
        assert!(m.click(x, y) == Effect::None);
        assert_eq!(m.current_group(), Some(group));
    }
}

#[test]
fn a_right_click_offers_the_tones_and_a_pick_inserts_one() {
    let mut m = emoji();
    type_text(&mut m, "waving hand");
    let (x, y) = middle(m.frame_of(Target::Item(0)).unwrap());
    assert!(m.choose_tone_at(x, y));
    let choice = m.tones.as_ref().unwrap().frame;
    assert!(choice[0] >= PANE[0] && choice[0] + choice[2] <= PANE[0] + PANE[2] && choice[1] >= PANE[1]);
    m.key(Key::Right);
    assert_eq!(insert(m.key(Key::Enter)), "👋🏻");
    assert!(m.tones.is_none());
    assert!(m.choose_tone_at(x, y) && m.key(Key::Escape) == Effect::None, "Escape closes the choice first");
    m.key(Key::BackWord);
    m.key(Key::BackWord);
    type_text(&mut m, "pizza");
    assert!(!m.choose_tone_at(x, y), "a pizza has no skin");
}

#[test]
fn recents_come_first_and_do_not_move_the_grid_while_it_is_open() {
    let mut m = emoji();
    m.recents = vec!["👋🏽".into(), "(^_^)".into(), "🍕".into()];
    assert_eq!(m.headings[0].0, Group::Smileys);
    m.open(Page::Emoji);
    assert_eq!(m.headings[0].0, Group::Recent);
    let order: Vec<&str> = m.cells[..3].iter().map(|c| m.text_of(&c.what)).collect();
    assert_eq!(order, ["👋🏽", "🍕", "(^_^)"], "a kaomoji goes under the grid");
}

#[test]
fn the_highlight_follows_its_item_while_the_page_scrolls() {
    let mut m = emoji();
    m.animate = true;
    m.wheel(120.0);
    while m.tick(1.0 / 60.0) {}
    assert_eq!(m.scroll(), 120.0);
    assert_eq!(m.glide.shown().unwrap().0, m.frame_of(Target::Item(0)).unwrap());
    for _ in 0..30 {
        m.key(Key::Down);
        m.tick(1.0 / 60.0);
    }
    while m.tick(1.0 / 60.0) {}
    assert!(in_view(&m));
    assert_eq!(m.glide.shown().unwrap().0, m.frame_of(m.selected.unwrap()).unwrap());
}

#[test]
fn the_pointer_moves_the_highlight_and_empty_ground_leaves_it() {
    // With animations off nothing else asks for a frame: `hover` says when one is needed.
    let mut m = emoji();
    let (x, y) = middle(m.frame_of(Target::Item(9)).unwrap());
    assert!(!m.hover(x - 1.0, y));
    assert_eq!(m.selected, Some(Target::Item(0)), "the panel opened under a pointer at rest");
    assert!(m.hover(x, y));
    assert_eq!(m.selected, Some(Target::Item(9)));
    assert!(!m.hover(PANE[0] + 2.0, PANE[1] + 2.0));
    assert_eq!(m.selected, Some(Target::Item(9)));
}
