use super::{Bar, Effect, G, LPARAM, log};
use crate::{model::Group, pins::Pin, reorder};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};

#[derive(Default)]
pub(super) struct CenterDrag {
    press: Option<Press>,
    offsets: Vec<f32>,
    order: Vec<GroupId>,
}

struct Press {
    from: usize,
    to: usize,
    start: (i32, i32),
    center: f32,
    active: bool,
    row: (usize, f32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum GroupId {
    Pin(usize),
    App(String),
}

fn id<T>(group: &Group, pins: &[Pin<T>]) -> GroupId {
    group
        .pin
        .and_then(|pin| pins[pin].source)
        .map_or_else(|| GroupId::App(group.key.clone()), GroupId::Pin)
}

impl CenterDrag {
    /// A fresh Favorites list owns the pin order: a drag saved it there, and a later change
    /// made elsewhere (Explorer, another pin) must show as it is.
    pub(super) fn forget_pins(&mut self) {
        self.order.retain(|id| matches!(id, GroupId::App(_)));
    }

    pub(super) fn arrange<T>(&self, groups: &mut [Group], pins: &[Pin<T>]) {
        if self.order.is_empty() {
            return;
        }
        // Leave new groups in their normal positions, filling the other slots in the saved order.
        let known: Vec<_> = groups
            .iter()
            .enumerate()
            .filter_map(|(slot, group)| {
                let key = id(group, pins);
                self.order
                    .iter()
                    .position(|existing| *existing == key)
                    .map(|rank| (rank, slot))
            })
            .collect();
        let mut sorted = known.clone();
        sorted.sort_unstable_by_key(|&(rank, _)| rank);
        let groups_in_order = sorted
            .iter()
            .map(|&(_, slot)| groups[slot].clone())
            .collect::<Vec<_>>();
        for ((_, slot), group) in known.into_iter().zip(groups_in_order) {
            groups[slot] = group;
        }
    }

    pub(super) fn drawing(&self, slot: usize) -> (f32, bool) {
        if let Some(press) = &self.press
            && press.active
            && press.from == slot
        {
            return (press.center, true);
        }
        (self.offsets.get(slot).copied().unwrap_or(0.0), false)
    }

    pub(super) fn animate(&mut self, dt: f32, count: usize) -> bool {
        if self.press.is_none() && self.offsets.is_empty() {
            return false;
        }
        self.offsets.resize(count, 0.0);
        let mut moving = false;
        for (i, offset) in self.offsets.iter_mut().enumerate() {
            let target = self.press.as_ref().filter(|p| p.active).map_or(0.0, |p| {
                (reorder::shifted_slot(i, p.from, p.to) as f32 - i as f32) * G::SLOT
            });
            let delta = target - *offset;
            *offset += delta * (dt / 75.0).clamp(0.0, 1.0);
            if (target - *offset).abs() < 0.3 {
                *offset = target;
            } else {
                moving = true;
            }
        }
        if !moving && self.press.is_none() {
            self.offsets.clear();
        }
        moving || self.press.is_some()
    }
}

impl Bar {
    pub(super) fn center_down(&mut self, slot: usize, lp: LPARAM) {
        if slot == 0 {
            return;
        }
        let row = self.row();
        self.center_drag.offsets.clear();
        self.center_drag.press = Some(Press {
            from: slot,
            to: slot,
            start: point(lp),
            center: 0.0,
            active: false,
            row: (row.buttons, row.x0()),
        });
    }

    pub(super) fn center_move(&mut self, lp: LPARAM) -> bool {
        let (x, y) = point(lp);
        let scale = self.scale();
        let row = self.row();
        let bar = self.window_rect();
        let Some(p) = self.center_drag.press.as_mut() else {
            return false;
        };
        if p.row != (row.buttons, row.x0())
            || !(0..bar.bottom - bar.top).contains(&y)
            || !(0..bar.right - bar.left).contains(&x)
        {
            self.center_cancel();
            return true;
        }
        let dx = x - p.start.0;
        let dy = y - p.start.1;
        if !p.active && !past_threshold(dx, dy) {
            return false;
        }
        let center = (row.cx(p.from) + dx as f32 / scale).clamp(row.cx(1), row.cx(row.buttons - 1));
        p.center = center - row.cx(p.from);
        p.to = 1 + reorder::preview_slot(center, row.cx(1), G::SLOT, row.buttons - 1);
        if !p.active {
            p.active = true;
            self.pressed = None;
            self.hover = None;
            self.close_thumbs();
        }
        true
    }

    pub(super) fn center_up(&mut self, lp: LPARAM) -> bool {
        if !self.center_move(lp) {
            self.center_drag.press = None;
            return false;
        }
        if let Some(p) = self.center_drag.press.take()
            && p.from != p.to
        {
            self.move_group(p.from - 1, p.to - 1);
        }
        self.center_drag.offsets.clear();
        self.push(Effect::Capture(false));
        self.paint_all();
        true
    }

    pub(super) fn center_cancel(&mut self) -> bool {
        if self.center_drag.press.take().is_none() {
            return false;
        }
        self.pressed = None;
        self.push(Effect::Capture(false));
        self.animate();
        true
    }

    pub(super) fn center_rebuilt(&mut self) {
        let mut groups = self.visible_groups();
        self.center_drag.arrange(&mut groups, &self.pins);
        if self.center_drag.press.is_some()
            && !self
                .groups
                .iter()
                .map(|g| &g.key)
                .eq(groups.iter().map(|g| &g.key))
        {
            self.center_cancel();
        }
        self.groups = groups;
    }

    fn move_group(&mut self, from: usize, to: usize) {
        let mut groups = self.groups.clone();
        reorder::move_item(&mut groups, from, to);
        let order: Vec<GroupId> = groups.iter().map(|g| id(g, &self.pins)).collect();
        let shown: Vec<usize> = groups.iter().filter_map(|g| g.pin).collect();
        let pins = reorder::merge(&(0..self.pins.len()).collect::<Vec<_>>(), &shown);
        if !pins.iter().copied().eq(0..self.pins.len()) {
            let sources: Vec<_> = pins.iter().filter_map(|&i| self.pins[i].source).collect();
            if !self.pin_order.save(&sources) {
                log::line("taskbar pin reorder rejected: Favorites changed or cannot be written");
                return;
            }
            let mut items: Vec<_> = std::mem::take(&mut self.pins)
                .into_iter()
                .map(Some)
                .collect();
            self.pins = pins.into_iter().map(|i| items[i].take().unwrap()).collect();
            self.model.pins = self.pins.iter().map(|p| crate::model::PinKey {
                key: p.key.clone(),
                target: p.item.as_ref().and_then(|item| item.target.clone()),
            }).collect();
            log::line("taskbar pin order saved to Favorites");
        }
        for view in &mut self.views {
            view.center_drag.order = reorder::merge(&view.center_drag.order, &order);
        }
        self.rebuild();
    }

    pub(super) fn center_held(&self) -> bool {
        self.center_drag.press.is_some()
    }
}

pub(super) fn point(lp: LPARAM) -> (i32, i32) {
    (
        (lp.0 & 0xffff) as i16 as i32,
        (lp.0 >> 16 & 0xffff) as i16 as i32,
    )
}

pub(super) fn past_threshold(dx: i32, dy: i32) -> bool {
    // SAFETY: these metrics are the system's drag distances in physical pixels.
    unsafe {
        dx.abs() >= GetSystemMetrics(SM_CXDRAG).max(1)
            || dy.abs() >= GetSystemMetrics(SM_CYDRAG).max(1)
    }
}
