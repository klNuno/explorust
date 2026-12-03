//! `Shell_NotifyIconGetRect`: shell32 sends `Shell_TrayWnd` a WM_COPYDATA with dwData 3 holding
//! the tray signature, a message (1: top-left corner, 2: size) and the icon's
//! NOTIFYICONIDENTIFIER, and reads each back from the result as MAKELONG(x, y) or (cx, cy). Apps such
//! as OneDrive place their flyouts with it. Pure logic, tested on any OS.

use crate::appbar::Rect;
use crate::tray::{Icon, SIGNATURE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Corner {
    TopLeft,
    /// shell32 adds this answer to the top-left one to get the right and bottom edges.
    Size,
}

/// One identifier as the payload may lay it out: (hwnd, uid, guid) offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ids {
    pub hwnd: isize,
    pub uid: u32,
    pub guid: Option<[u8; 16]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub corner: Corner,
    /// The identifier read with each known layout, the most likely first.
    pub candidates: Vec<Ids>,
}

/// (hwnd, hwnd bytes, uid, guid) offsets: the 32-bit neutral identifier right after the header,
/// the same with a padding DWORD, and the 64-bit NOTIFYICONIDENTIFIER copied as is.
const LAYOUTS: [(usize, usize, usize, usize); 3] = [(12, 4, 16, 20), (16, 4, 20, 24), (16, 8, 24, 28)];

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

pub fn parse(data: &[u8]) -> Option<Query> {
    if u32_at(data, 0)? != SIGNATURE {
        return None;
    }
    let corner = match u32_at(data, 4)? {
        1 => Corner::TopLeft,
        2 => Corner::Size,
        _ => return None,
    };
    let candidates = LAYOUTS
        .iter()
        .filter_map(|&(h, hn, u, g)| {
            let guid: [u8; 16] = data.get(g..g + 16)?.try_into().ok()?;
            let hwnd = if hn == 8 {
                u64::from_le_bytes(data.get(h..h + 8)?.try_into().ok()?) as isize
            } else {
                u32_at(data, h)? as isize
            };
            Some(Ids { hwnd, uid: u32_at(data, u)?, guid: (guid != [0; 16]).then_some(guid) })
        })
        .collect::<Vec<_>>();
    (!candidates.is_empty()).then_some(Query { corner, candidates })
}

/// The icon the query names: a GUID matches the icon's GUID, else the window and uID do.
pub fn find(icons: &[Icon], q: &Query) -> Option<usize> {
    q.candidates.iter().find_map(|ids| {
        icons.iter().position(|i| match (ids.guid, i.guid) {
            (Some(g), Some(m)) => g == m,
            (Some(_), None) => false,
            (None, _) => i.hwnd as u32 == ids.hwnd as u32 && i.uid == ids.uid && ids.hwnd != 0,
        })
    })
}

/// Where an icon is on screen, as Windows answers: its button beside the clock, its cell in the
/// overflow flyout while that is open, else the chevron that hides it.
pub fn anchor(promoted: Option<Rect>, flyout_cell: Option<Rect>, chevron: Option<Rect>) -> Option<Rect> {
    promoted.or(flyout_cell).or(chevron)
}

/// A span of the bar, in DIPs from its left edge, as a screen rect on the shown bar. An auto-hidden
/// bar's window sits below the monitor's bottom; the icon is where it shows once revealed.
pub fn on_bar(bar: Rect, monitor_bottom: i32, scale: f32, (l, r): (f32, f32)) -> Rect {
    let top = monitor_bottom - (bar.bottom - bar.top);
    let px = |v: f32| (v * scale).round() as i32;
    Rect::new(bar.left + px(l), top + px(crate::right::BUTTON_TOP), bar.left + px(r), top + px(crate::right::BUTTON_TOP + crate::right::BUTTON_H))
}

/// MAKELONG of the top-left corner, or of the width and height.
pub fn answer(r: Rect, corner: Corner) -> isize {
    let (x, y) = match corner {
        Corner::TopLeft => (r.left, r.top),
        Corner::Size => (r.right - r.left, r.bottom - r.top),
    };
    ((x as u16 as u32) | ((y as u16 as u32) << 16)) as i32 as isize
}

/// What a logged answer is about: the icon's canonical registration (its GUID when it has one,
/// else its window and uID) and the corner asked, or the payload when none could be read.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AnswerKey {
    Unreadable(Vec<u8>),
    Icon { guid: Option<[u8; 16]>, hwnd: isize, uid: u32, corner: Corner },
}

impl AnswerKey {
    /// A GUID registration is the GUID alone, as `find` matches it: icons sharing a window and
    /// uID with different GUIDs are different keys.
    pub fn icon(guid: Option<[u8; 16]>, hwnd: isize, uid: u32, corner: Corner) -> Self {
        match guid {
            Some(_) => Self::Icon { guid, hwnd: 0, uid: 0, corner },
            None => Self::Icon { guid, hwnd, uid, corner },
        }
    }
}

/// Which `Shell_NotifyIconGetRect` answers reach the log. Apps poll them in a loop (two queries a
/// second filled a log with 117 MB in a day), so an answer is logged when the value returned for
/// that registration and corner changes (`None`: no icon or not shown), else once a minute with
/// the count of the identical answers skipped, like the NIM_MODIFY throttle. The caller formats
/// its line only once admitted.
#[derive(Default)]
pub struct AnswerLog {
    /// Per key: the last logged value, when, and the identical answers since.
    last: std::collections::HashMap<AnswerKey, (Option<isize>, u64, u32)>,
}

impl AnswerLog {
    pub const QUIET_MS: u64 = 60_000;
    /// Keys kept before the table starts over (dead windows never come back to clear theirs).
    const MAX_KEYS: usize = 256;

    /// `Some(skipped)` when the answer `value` to `key` should be logged now, `skipped` counting
    /// the answers not logged since the last line of that key.
    pub fn admit(&mut self, key: &AnswerKey, value: Option<isize>, now_ms: u64) -> Option<u32> {
        if !self.last.contains_key(key) && self.last.len() >= Self::MAX_KEYS {
            self.last.clear();
        }
        match self.last.get_mut(key) {
            Some((last, at, skipped)) if *last == value && now_ms.saturating_sub(*at) < Self::QUIET_MS => {
                *skipped += 1;
                None
            }
            Some((last, at, skipped)) => {
                *last = value;
                *at = now_ms;
                Some(std::mem::take(skipped))
            }
            None => {
                self.last.insert(key.clone(), (value, now_ms, 0));
                Some(0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(hwnd: isize, uid: u32, guid: Option<[u8; 16]>) -> Icon {
        Icon {
            hwnd,
            uid,
            guid,
            callback: 0x8000,
            hicon: 1,
            tip: String::new(),
            hidden: false,
            shared: false,
            show_tip: false,
            version: 4,
            promoted: true,
        }
    }

    fn payload(message: u32, layout: usize, hwnd: u32, uid: u32, guid: [u8; 16]) -> Vec<u8> {
        let (h, _, u, g) = LAYOUTS[layout];
        let mut b = vec![0u8; g + 16];
        b[0..4].copy_from_slice(&SIGNATURE.to_le_bytes());
        b[4..8].copy_from_slice(&message.to_le_bytes());
        b[8..12].copy_from_slice(&(if layout == 2 { 40u32 } else { 28u32 }).to_le_bytes());
        b[h..h + 4].copy_from_slice(&hwnd.to_le_bytes());
        b[u..u + 4].copy_from_slice(&uid.to_le_bytes());
        b[g..g + 16].copy_from_slice(&guid);
        b
    }

    #[test]
    fn an_auto_hidden_bar_answers_where_the_icon_shows() {
        // A 48 px bar shown at the bottom of an 800 px monitor.
        let shown = Rect::new(0, 752, 1280, 800);
        assert_eq!(on_bar(shown, 800, 1.0, (1072.0, 1104.0)), Rect::new(1072, 756, 1104, 796));
        // Auto-hidden: the window slid down, two pixels still on screen.
        let hidden = Rect::new(0, 798, 1280, 846);
        assert_eq!(on_bar(hidden, 800, 1.0, (1072.0, 1104.0)), Rect::new(1072, 756, 1104, 796), "answered below the screen");
        // 150 %: a 72 px bar on a 1080 px monitor, hidden.
        let r = on_bar(Rect::new(0, 1078, 1920, 1150), 1080, 1.5, (1000.0, 1032.0));
        assert_eq!((r.left, r.top, r.right, r.bottom), (1500, 1014, 1548, 1074));
    }

    #[test]
    fn get_rect_names_the_icon_in_every_layout() {
        let icons = vec![icon(0x10010, 1, None), icon(0x20020, 7, None), icon(0x30030, 0, Some([9; 16]))];
        for layout in 0..3 {
            let q = parse(&payload(1, layout, 0x20020, 7, [0; 16])).unwrap();
            assert_eq!(q.corner, Corner::TopLeft);
            assert_eq!(find(&icons, &q), Some(1), "layout {layout}");
            let q = parse(&payload(2, layout, 0, 0, [9; 16])).unwrap();
            assert_eq!(q.corner, Corner::Size);
            assert_eq!(find(&icons, &q), Some(2), "guid, layout {layout}");
        }
        assert_eq!(find(&icons, &parse(&payload(1, 0, 0x20020, 8, [0; 16])).unwrap()), None);
        assert!(parse(&payload(3, 0, 1, 1, [0; 16])).is_none());
        let mut bad = payload(1, 0, 1, 1, [0; 16]);
        bad[0] = 0;
        assert!(parse(&bad).is_none());
    }

    #[test]
    fn get_rect_answers_the_icon_then_its_flyout_cell_then_the_chevron() {
        let button = Rect::new(1098, 752, 1130, 792);
        let cell = Rect::new(1000, 650, 1040, 690);
        let chevron = Rect::new(1066, 752, 1098, 792);
        assert_eq!(anchor(Some(button), None, Some(chevron)), Some(button));
        assert_eq!(anchor(None, Some(cell), Some(chevron)), Some(cell));
        assert_eq!(anchor(None, None, Some(chevron)), Some(chevron));
        assert_eq!(answer(button, Corner::TopLeft), (752 << 16 | 1098) as isize);
        // shell32 adds the second answer to the first: it is the icon's size, not its corner
        // (a test icon read back as 1072,756,2176,1552 when the corner was answered).
        assert_eq!(answer(button, Corner::Size), (40 << 16 | 32) as isize);
        // Negative coordinates on a monitor left of the primary stay in their 16 bits.
        assert_eq!(answer(Rect::new(-100, 10, 0, 20), Corner::TopLeft) & 0xffff, 0xff9c);
    }

    #[test]
    fn a_polled_answer_is_logged_when_it_changes_or_once_a_minute() {
        let mut log = AnswerLog::default();
        let tl = AnswerKey::icon(None, 0x10010, 1, Corner::TopLeft);
        let size = AnswerKey::icon(None, 0x10010, 1, Corner::Size);
        let (at, wh) = (Some(answer(Rect::new(1072, 756, 1104, 796), Corner::TopLeft)), Some(answer(Rect::new(1072, 756, 1104, 796), Corner::Size)));
        assert_eq!(log.admit(&tl, at, 0), Some(0));
        assert_eq!(log.admit(&size, wh, 10), Some(0));
        // Two queries a second for a minute with the same answers: nothing more.
        let logged = (1..120u64).filter(|i| log.admit(&tl, at, i * 500).is_some() | log.admit(&size, wh, i * 500 + 1).is_some()).count();
        assert_eq!(logged, 0);
        // The icon moved: logged at once, with the repeats of the old answer.
        let moved = Some(answer(Rect::new(1040, 756, 1072, 796), Corner::TopLeft));
        assert_eq!(log.admit(&tl, moved, 59_900), Some(119));
        assert_eq!(log.admit(&tl, moved, 60_000), None);
        // A minute after the last line of that key, the repeat count goes out.
        assert_eq!(log.admit(&size, wh, 60_010), Some(119));
        assert_eq!(log.admit(&tl, moved, 119_900), Some(1));
        // Gone from view: a change too, logged once.
        assert_eq!(log.admit(&tl, None, 120_000), Some(0));
        assert_eq!(log.admit(&tl, None, 120_500), None);
    }

    #[test]
    fn a_moved_icon_logs_its_top_left_but_not_its_unchanged_size() {
        let mut log = AnswerLog::default();
        let size = AnswerKey::icon(None, 0x10010, 1, Corner::Size);
        assert_eq!(log.admit(&size, Some(answer(Rect::new(1072, 756, 1104, 796), Corner::Size)), 0), Some(0));
        // The icon slid one slot left (a drop, the chevron coming): the size answer is the same.
        assert_eq!(log.admit(&size, Some(answer(Rect::new(1040, 756, 1072, 796), Corner::Size)), 500), None);
    }

    #[test]
    fn guid_registrations_on_one_window_and_uid_keep_their_own_entries() {
        let mut log = AnswerLog::default();
        let (g1, g2) = ([1u8; 16], [2u8; 16]);
        let a = AnswerKey::icon(Some(g1), 0x10010, 0, Corner::TopLeft);
        let b = AnswerKey::icon(Some(g2), 0x10010, 0, Corner::TopLeft);
        assert_ne!(a, b);
        // The same GUID from another window or uID is the same registration, as `find` sees it.
        assert_eq!(a, AnswerKey::icon(Some(g1), 0x20020, 7, Corner::TopLeft));
        let (va, vb) = (Some(answer(Rect::new(1072, 756, 1104, 796), Corner::TopLeft)), Some(answer(Rect::new(1104, 756, 1136, 796), Corner::TopLeft)));
        assert_eq!(log.admit(&a, va, 0), Some(0));
        assert_eq!(log.admit(&b, vb, 1), Some(0));
        // Polled alternately for a minute: no churn, nothing logged.
        let logged = (1..120u64).filter(|i| log.admit(&a, va, i * 500).is_some() | log.admit(&b, vb, i * 500 + 1).is_some()).count();
        assert_eq!(logged, 0);
    }
}
