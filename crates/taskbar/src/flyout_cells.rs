//! The cells of the open overflow flyout. They name registrations (GUID, else window and uID),
//! not indexes into the live icon list: a tray call answered while the bar is lent (`lent`) can
//! remove an icon and compact that list before the flyout is redrawn. Every read resolves a cell
//! against the live icons, so input, previews and `Shell_NotifyIconGetRect` answers follow what
//! is painted, and a removed icon's cell is empty until the deferred redraw. Pure logic, tested
//! on any OS.

use crate::tray::Icon;

/// One registration, as `Shell_NotifyIcon` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id {
    hwnd: isize,
    uid: u32,
    guid: Option<[u8; 16]>,
}

impl Id {
    pub fn of(icon: &Icon) -> Id {
        Id { hwnd: icon.hwnd, uid: icon.uid, guid: icon.guid }
    }

    fn names(&self, icon: &Icon) -> bool {
        match (self.guid, icon.guid) {
            (Some(g), Some(m)) => g == m,
            (None, None) => self.hwnd == icon.hwnd && self.uid == icon.uid,
            _ => false,
        }
    }

    /// The live index of this registration, None once it is gone.
    pub fn resolve(&self, icons: &[Icon]) -> Option<usize> {
        icons.iter().position(|i| self.names(i))
    }
}

/// The registrations painted in the flyout, in cell order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cells(Vec<Id>);

impl Cells {
    /// The cells of live icons `indexes`, in that order.
    pub fn of(icons: &[Icon], indexes: &[usize]) -> Cells {
        Cells(indexes.iter().filter_map(|&i| icons.get(i)).map(Id::of).collect())
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The live index of the icon in `cell`, None for a cell past the end or an icon gone.
    pub fn get(&self, icons: &[Icon], cell: usize) -> Option<usize> {
        self.0.get(cell)?.resolve(icons)
    }

    /// The cell that shows live icon `index`.
    pub fn position(&self, icons: &[Icon], index: usize) -> Option<usize> {
        let icon = icons.get(index)?;
        self.0.iter().position(|id| id.names(icon))
    }

    /// The live indexes of the cells whose icon is still registered, in cell order.
    pub fn live(&self, icons: &[Icon]) -> Vec<usize> {
        self.0.iter().filter_map(|id| id.resolve(icons)).collect()
    }

    /// Each cell's live index, None for a removed icon: what to paint, cell for cell.
    pub fn resolved(&self, icons: &[Icon]) -> Vec<Option<usize>> {
        self.0.iter().map(|id| id.resolve(icons)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::{NIM_ADD, NIM_DELETE, Notify, Tray};

    fn tray(uids: &[u32]) -> Tray {
        let mut t = Tray::default();
        for &uid in uids {
            t.apply(&Notify { msg: NIM_ADD, hwnd: 0x10, uid, ..Default::default() }, false);
        }
        t
    }

    #[test]
    fn a_deleted_icon_leaves_an_empty_cell_and_the_survivor_keeps_its_painted_cell() {
        // The flyout paints A then B; A is deleted by a tray call before the deferred redraw.
        let mut t = tray(&[1, 2]);
        let cells = Cells::of(&t.icons, &t.overflow());
        t.apply(&Notify { msg: NIM_DELETE, hwnd: 0x10, uid: 1, ..Default::default() }, false);
        let b = t.icons.iter().position(|i| i.uid == 2).unwrap();
        assert_eq!(cells.position(&t.icons, b), Some(1), "GetRect on B answers B's painted cell");
        assert_eq!(cells.get(&t.icons, 0), None, "A's cell is empty, not B");
        assert_eq!(cells.get(&t.icons, 1), Some(b), "a click on B's cell reaches B");
        assert_eq!(cells.get(&t.icons, 2), None);
        assert_eq!(cells.resolved(&t.icons), [None, Some(b)]);
    }

    #[test]
    fn a_drag_cancelled_before_the_redraw_reads_only_live_icons() {
        let mut t = tray(&[1, 2, 3]);
        let cells = Cells::of(&t.icons, &t.overflow());
        t.apply(&Notify { msg: NIM_DELETE, hwnd: 0x10, uid: 3, ..Default::default() }, false);
        // The cancelled drag redraws the cells as they are: every index is in bounds.
        let live = cells.live(&t.icons);
        assert_eq!(live.iter().map(|&i| t.icons[i].uid).collect::<Vec<_>>(), [1, 2]);
        assert!(live.iter().all(|&i| i < t.icons.len()));
    }
}
