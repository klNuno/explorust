//! `Shell_NotifyIconGetRect`: shell32 sends `Shell_TrayWnd` a WM_COPYDATA with dwData 3 holding
//! the tray signature, a message (1: top-left corner, 2: size) and the icon's
//! NOTIFYICONIDENTIFIER, and reads each back from the result as MAKELONG(x, y) or (cx, cy). Apps such
//! as OneDrive place their flyouts with it. Pure logic, tested on any OS.

use crate::appbar::Rect;
use crate::tray::{Icon, SIGNATURE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
}
