//! Thumbnail toolbars: the buttons an app puts under its thumbnail with
//! `ITaskbarList3::ThumbBarAddButtons`, `ThumbBarUpdateButtons` and `ThumbBarSetImageList`.
//!
//! The shared block of 0x44C and 0x44D (read from logs of apps on 26300): a `u32` count, then
//! `count` entries of 540 bytes, `THUMBBUTTON` with its handle cut to 32 bits like every handle
//! that crosses processes: `dwMask`, `iId`, `iBitmap`, `hIcon` (`u32` each), `szTip[260]`
//! (UTF-16), `dwFlags`. The block of 0x44E is a `u32` byte count then the image list as
//! `ImageList_Write` streams it (`IL` header).
//!
//! Semantics from the `ITaskbarList3` and `THUMBBUTTON` docs: at most 7 buttons; Add sets the
//! list once; Update changes the buttons whose `iId` matches, only the members `dwMask` names;
//! a click sends `WM_COMMAND` with `MAKEWPARAM(iId, THBN_CLICKED)` to the window.

use crate::thumbs::R;

pub const MAX_BUTTONS: usize = 7;
pub const ENTRY: usize = 540;
const TIP_UNITS: usize = 260;

pub const THB_BITMAP: u32 = 0x1;
pub const THB_ICON: u32 = 0x2;
pub const THB_TOOLTIP: u32 = 0x4;
pub const THB_FLAGS: u32 = 0x8;

pub const THBF_DISABLED: u32 = 0x1;
pub const THBF_DISMISSIONCLICK: u32 = 0x2;
pub const THBF_NOBACKGROUND: u32 = 0x4;
pub const THBF_HIDDEN: u32 = 0x8;
pub const THBF_NONINTERACTIVE: u32 = 0x10;

/// `THBN_CLICKED`, the high word of the click's `WM_COMMAND`.
pub const THBN_CLICKED: u32 = 0x1800;

/// Button size and gap in DIPs, and the toolbar row under the thumbnail.
pub const BUTTON_W: f32 = 32.0;
pub const BUTTON_H: f32 = 32.0;
pub const BUTTON_GAP: f32 = 4.0;
pub const ROW_H: f32 = BUTTON_H + 4.0;
pub const ICON: f32 = 16.0;

/// One `THUMBBUTTON` as the app sent it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Entry {
    pub mask: u32,
    pub id: u32,
    pub bitmap: u32,
    pub icon: u32,
    pub tip: String,
    pub flags: u32,
}

/// One button as the taskbar keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Button {
    pub id: u32,
    /// Index in the window's image list.
    pub bitmap: Option<u32>,
    /// The app's `HICON`, 32 bits.
    pub icon: Option<u32>,
    pub tip: String,
    pub flags: u32,
}

impl Button {
    pub fn hidden(&self) -> bool {
        self.flags & THBF_HIDDEN != 0
    }

    pub fn disabled(&self) -> bool {
        self.flags & THBF_DISABLED != 0
    }

    /// A click does something: enabled and interactive.
    pub fn clickable(&self) -> bool {
        self.flags & (THBF_DISABLED | THBF_NONINTERACTIVE) == 0
    }

    /// The pointer lights it: interactive and drawn with a background.
    pub fn lights(&self) -> bool {
        self.flags & THBF_NONINTERACTIVE == 0 && self.flags & THBF_NOBACKGROUND == 0 && !self.disabled()
    }

    pub fn dismisses(&self) -> bool {
        self.flags & THBF_DISMISSIONCLICK != 0
    }

    fn apply(&mut self, e: &Entry) {
        if e.mask & THB_BITMAP != 0 {
            self.bitmap = Some(e.bitmap);
        }
        if e.mask & THB_ICON != 0 {
            self.icon = (e.icon != 0).then_some(e.icon);
        }
        if e.mask & THB_TOOLTIP != 0 {
            self.tip = e.tip.clone();
        }
        if e.mask & THB_FLAGS != 0 {
            self.flags = e.flags;
        }
    }
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The entries of a 0x44C or 0x44D block; None when it is not one.
pub fn parse(b: &[u8]) -> Option<Vec<Entry>> {
    let count = u32_at(b, 0)? as usize;
    if count == 0 || count > MAX_BUTTONS || b.len() < 4 + count * ENTRY {
        return None;
    }
    let entries = (0..count)
        .map(|i| {
            let e = &b[4 + i * ENTRY..4 + (i + 1) * ENTRY];
            let units: Vec<u16> = e[16..16 + 2 * TIP_UNITS].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            Entry {
                mask: u32_at(e, 0).unwrap_or(0),
                id: u32_at(e, 4).unwrap_or(0),
                bitmap: u32_at(e, 8).unwrap_or(0),
                icon: u32_at(e, 12).unwrap_or(0),
                tip: crate::taskband::wide_string(&units),
                flags: u32_at(e, 16 + 2 * TIP_UNITS).unwrap_or(0),
            }
        })
        .collect();
    Some(entries)
}

/// The image list stream of a 0x44E block: its `u32` byte count, then the bytes.
pub fn image_stream(b: &[u8]) -> Option<&[u8]> {
    let n = u32_at(b, 0)? as usize;
    let s = b.get(4..4 + n)?;
    s.starts_with(b"IL").then_some(s)
}

/// ThumbBarAddButtons: the window's buttons become these.
pub fn add(entries: &[Entry]) -> Vec<Button> {
    entries
        .iter()
        .take(MAX_BUTTONS)
        .map(|e| {
            let mut b = Button { id: e.id, ..Default::default() };
            b.apply(e);
            b
        })
        .collect()
}

/// ThumbBarUpdateButtons: each entry changes the button with its `iId`. Returns whether one matched.
pub fn update(buttons: &mut [Button], entries: &[Entry]) -> bool {
    let mut any = false;
    for e in entries {
        if let Some(b) = buttons.iter_mut().find(|b| b.id == e.id) {
            b.apply(e);
            any = true;
        }
    }
    any
}

/// Width of a row of `n` buttons.
pub fn row_w(n: usize) -> f32 {
    if n == 0 { 0.0 } else { n as f32 * BUTTON_W + (n - 1) as f32 * BUTTON_GAP }
}

/// The rects of `n` buttons centered in the toolbar row `row`.
pub fn slots(row: R, n: usize) -> Vec<R> {
    let x0 = row.x + (row.w - row_w(n)) / 2.0;
    let y = row.y + (row.h - BUTTON_H) / 2.0;
    (0..n).map(|i| R { x: x0 + i as f32 * (BUTTON_W + BUTTON_GAP), y, w: BUTTON_W, h: BUTTON_H }).collect()
}

/// The shown buttons, in order: hidden ones take no place.
pub fn shown(buttons: &[Button]) -> Vec<&Button> {
    buttons.iter().filter(|b| !b.hidden()).collect()
}

/// The `WM_COMMAND` wParam of a click on button `id`.
pub fn click_wparam(id: u32) -> usize {
    ((THBN_CLICKED << 16) | (id & 0xffff)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(mask: u32, id: u32, bitmap: u32, icon: u32, tip: &str, flags: u32) -> Vec<u8> {
        let mut e = Vec::with_capacity(ENTRY);
        for v in [mask, id, bitmap, icon] {
            e.extend_from_slice(&v.to_le_bytes());
        }
        let mut units: Vec<u16> = tip.encode_utf16().collect();
        units.resize(TIP_UNITS, 0);
        e.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        e.extend_from_slice(&flags.to_le_bytes());
        assert_eq!(e.len(), ENTRY);
        e
    }

    fn block(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut b = (entries.len() as u32).to_le_bytes().to_vec();
        for e in entries {
            b.extend_from_slice(e);
        }
        b
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// The first 48 bytes logged for a call app on the owner's PC (0x44C, an icon button with a tooltip).
    #[test]
    fn logged_block_head_matches_the_layout() {
        let head = hex("070000000e000000419c0000000000000d0401005400750072006e0020004f006e002000430061006d00650072006100");
        let mut b = head.clone();
        b.resize(4 + 7 * ENTRY, 0);
        let e = parse(&b).unwrap();
        assert_eq!(e.len(), 7);
        assert_eq!(e[0].mask, THB_ICON | THB_TOOLTIP | THB_FLAGS);
        assert_eq!(e[0].id, 40001);
        assert_eq!(e[0].icon, 0x1040d);
        assert!(e[0].tip.starts_with("Turn On Camera"));
    }

    #[test]
    fn parses_the_media_buttons() {
        let b = block(&[
            entry(THB_BITMAP | THB_TOOLTIP | THB_FLAGS, 1, 0, 0, "Previous", 0),
            entry(THB_ICON | THB_TOOLTIP | THB_FLAGS, 2, 0, 0x2a01f3, "Pause", THBF_DISMISSIONCLICK),
            entry(THB_BITMAP | THB_FLAGS, 3, 2, 0, "", THBF_DISABLED),
        ]);
        let e = parse(&b).unwrap();
        assert_eq!(e.len(), 3);
        let buttons = add(&e);
        assert_eq!(buttons[0], Button { id: 1, bitmap: Some(0), icon: None, tip: "Previous".into(), flags: 0 });
        assert_eq!(buttons[1].icon, Some(0x2a01f3));
        assert_eq!(buttons[1].bitmap, None);
        assert!(buttons[1].dismisses() && buttons[1].clickable());
        assert!(buttons[2].disabled() && !buttons[2].clickable() && !buttons[2].lights());
    }

    #[test]
    fn rejects_short_or_oversized_blocks() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&block(&[])), None);
        let mut b = block(&[entry(THB_FLAGS, 1, 0, 0, "", 0)]);
        b.pop();
        assert_eq!(parse(&b), None);
        let mut big = 8u32.to_le_bytes().to_vec();
        big.resize(4 + 8 * ENTRY, 0);
        assert_eq!(parse(&big), None);
    }

    #[test]
    fn update_changes_only_the_masked_members_of_matching_ids() {
        let mut buttons = add(&parse(&block(&[
            entry(THB_BITMAP | THB_TOOLTIP, 10, 1, 0, "Play", 0),
            entry(THB_BITMAP | THB_TOOLTIP, 11, 2, 0, "Next", 0),
        ])).unwrap());
        let changed = update(&mut buttons, &parse(&block(&[
            entry(THB_TOOLTIP | THB_BITMAP, 10, 3, 0, "Pause", 0),
            entry(THB_FLAGS, 11, 99, 0, "ignored", THBF_HIDDEN),
            entry(THB_FLAGS, 12, 0, 0, "", THBF_HIDDEN),
        ])).unwrap());
        assert!(changed);
        assert_eq!(buttons[0].tip, "Pause");
        assert_eq!(buttons[0].bitmap, Some(3));
        assert_eq!(buttons[1].tip, "Next");
        assert_eq!(buttons[1].bitmap, Some(2));
        assert!(buttons[1].hidden());
        assert_eq!(shown(&buttons).len(), 1);
        assert!(!update(&mut buttons, &parse(&block(&[entry(THB_FLAGS, 99, 0, 0, "", 0)])).unwrap()));
    }

    #[test]
    fn flags() {
        let b = |flags| Button { flags, ..Default::default() };
        assert!(b(0).clickable() && b(0).lights());
        assert!(!b(THBF_NONINTERACTIVE).clickable() && !b(THBF_NONINTERACTIVE).lights());
        assert!(b(THBF_NOBACKGROUND).clickable() && !b(THBF_NOBACKGROUND).lights());
    }

    #[test]
    fn image_list_stream() {
        let mut b = 6u32.to_le_bytes().to_vec();
        b.extend_from_slice(b"IL\x20\x06\x0d\x00extra");
        assert_eq!(image_stream(&b), Some(&b"IL\x20\x06\x0d\x00"[..]));
        assert_eq!(image_stream(&b[..6]), None);
        assert_eq!(image_stream(&[2, 0, 0, 0, b'B', b'M']), None);
    }

    #[test]
    fn click_is_thbn_clicked_with_the_id() {
        assert_eq!(click_wparam(40001), 0x1800_9c41);
        assert_eq!(click_wparam(2), 0x1800_0002);
    }

    #[test]
    fn slots_are_centered_in_the_row() {
        let row = R { x: 10.0, y: 100.0, w: 200.0, h: ROW_H };
        let s = slots(row, 3);
        assert_eq!(s.len(), 3);
        let w = row_w(3);
        assert_eq!(w, 3.0 * BUTTON_W + 2.0 * BUTTON_GAP);
        assert_eq!(s[0].x, 10.0 + (200.0 - w) / 2.0);
        assert_eq!(s[2].x + s[2].w, s[0].x + w);
        assert_eq!(s[1].y, 102.0);
    }
}
