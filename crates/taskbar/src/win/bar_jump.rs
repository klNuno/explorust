//! Jump lists: what one shows, and what a pick does.

use super::*;

const _: () = assert!(jump::PIN_BUTTON == ::menu::model::PIN_BUTTON && jump::ROW_MENU == ::menu::model::ROW_MENU);

/// What follows a pick: the bar acts on it, asks the worker to change an item, or nothing.
pub(super) enum Step {
    Pick(jump::Pick),
    Change(usize, jumplist::Change),
    Done,
}

/// The pin button and the menu of an item, answered here, with the bar free: they wait on the
/// shell or on another menu. Everything else is the bar's.
pub(super) fn item_step(menu: &JumpMenu, p: jump::Pick, keyboard: bool) -> Step {
    let change = |n: usize, change: jumplist::Change| {
        if n < menu.items.len() { Step::Change(n, change) } else { Step::Done }
    };
    match p {
        jump::Pick::PinItem(n) if n < menu.pinned => change(n, jumplist::Change::Unpin),
        jump::Pick::PinItem(n) => change(n, jumplist::Change::Pin),
        jump::Pick::ItemMenu(n) => {
            let verbs = jump::item_menu(n < menu.pinned, menu::french());
            let nodes: Vec<menu::Node> = verbs
                .iter()
                .enumerate()
                .map(|(i, (verb, label))| {
                    let glyph = match verb {
                        jump::ItemVerb::Open => '\u{E8E5}',
                        jump::ItemVerb::Pin => '\u{E718}',
                        jump::ItemVerb::Unpin => '\u{E77A}',
                        jump::ItemVerb::Remove => '\u{E711}',
                        jump::ItemVerb::Properties => '\u{E90F}',
                    };
                    menu::Node::Item(i as u32 + 1, label.to_string(), glyph)
                })
                .collect();
            let mut at = POINT { x: menu.x, y: menu.y };
            // SAFETY: reads the pointer into a local.
            if !keyboard && unsafe { GetCursorPos(&mut at) }.is_err() {
                return Step::Done;
            }
            let show = if keyboard { menu::track_from_keyboard } else { menu::track };
            let picked = show(menu.owner, at.x, at.y, &nodes, keyboard) as usize;
            match picked.checked_sub(1).and_then(|i| verbs.get(i)).map(|(verb, _)| *verb) {
                Some(jump::ItemVerb::Open) => Step::Pick(jump::Pick::Item(n)),
                Some(jump::ItemVerb::Pin) => change(n, jumplist::Change::Pin),
                Some(jump::ItemVerb::Unpin) => change(n, jumplist::Change::Unpin),
                Some(jump::ItemVerb::Remove) => change(n, jumplist::Change::Remove),
                Some(jump::ItemVerb::Properties) => {
                    if let Some(item) = menu.items.get(n) {
                        actions::launch(Launch::Properties(item.path.clone()));
                    }
                    Step::Done
                }
                None => Step::Done,
            }
        }
        p => Step::Pick(p),
    }
}

impl Bar {
    fn build_jump_request(&self, i: usize, keyboard: bool) -> Option<icon_worker::JumpRequest> {
        let g = self.groups.get(i - 1).cloned()?;
        let pinned_name = match g.pin {
            Some(p) => {
                let pin = self.pins[p].item.as_ref()?;
                Some(pin.name.clone())
            }
            None => None,
        };
        let id = self.ids.get(g.app_key()).cloned().unwrap_or_else(|| g.app_key().to_owned());
        let exe = g.wins.first().and_then(|h| self.exes.get(h)).cloned().unwrap_or_else(|| g.app_key().to_owned());
        let k = self.scale();
        let px = (16.0 * k).round() as i32;
        let wr = self.shown_rect();
        let x = wr.left + (self.row().cx(i) * k).round() as i32;
        let pin_request = if let Some(pin) = g.pin {
            let pidl = self.pins[pin].source.and_then(|slot| self.native_pins.get(slot))?;
            PinRequest::RemoveButton { key: g.app_key().to_owned(), pidl: pidl.clone() }
        } else {
            PinRequest::App { id: id.clone(), exe: g.wins.first().and_then(|h| self.exes.get(h)).cloned(), pin: true }
        };
        Some(icon_worker::JumpRequest {
            seq: 0,
            slot: i,
            keyboard,
            owner: self.hwnd.0 as isize,
            // SAFETY: a plain query.
            front: unsafe { GetForegroundWindow() }.0 as isize,
            x,
            y: wr.top,
            key: g.key.clone(),
            app_key: g.app_key().to_owned(),
            id,
            exe,
            pinned_name,
            pinned_to_bar: g.pin.is_some(),
            windows: g.wins.len(),
            px,
            pin_request,
        })
    }

    pub(super) fn request_jump_list(&mut self, i: usize, keyboard: bool) {
        self.close_thumbs();
        if let Some(req) = self.build_jump_request(i, keyboard) {
            self.icon_worker.request_jump(req);
        }
    }

    pub(super) fn change_jump_item(&mut self, seq: u64, index: usize, change: jumplist::Change, slot: usize, keyboard: bool) {
        let reload = self.build_jump_request(slot, keyboard);
        self.icon_worker.request_jump_change(seq, index, change, reload);
    }

    pub(super) fn jump_pick(&mut self, menu: JumpMenu, p: jump::Pick) {
        let JumpMenu { key, items, pin_request, .. } = menu;
        if matches!(p, jump::Pick::Pin | jump::Pick::Unpin) {
            log::line(&jump::pin_action_log(&key, p));
            if self.pin_changes.send(pin_request).is_err() {
                log::line("Taskband pin worker unavailable");
            }
            return;
        }
        let Some(index) = self.groups.iter().position(|g| g.key == key) else { return };
        let g = self.groups[index].clone();
        let i = index + 1;
        log::line(&format!("jump list {} {}: {p:?}", i, g.app_key()));
        match p {
            jump::Pick::Launch => {
                self.activate_slot(i, true);
            }
            jump::Pick::Close => {
                for h in &g.wins {
                    // SAFETY: asks each window to close, like its own close button.
                    let _ = unsafe { PostMessageW(Some(HWND(*h as _)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)) };
                }
            }
            jump::Pick::EndTask => {
                let others: Vec<isize> = self.model.groups().iter().filter(|o| o.key != g.key).flat_map(|o| o.wins.clone()).collect();
                actions::end_task(&g.wins, &others);
            }
            jump::Pick::Item(n) => {
                if let Some(item) = items.into_iter().nth(n) {
                    self.push(Effect::Launch(item.launch, None));
                }
            }
            // Answered by `item_step` and above.
            jump::Pick::PinItem(_) | jump::Pick::ItemMenu(_) | jump::Pick::Pin | jump::Pick::Unpin => {}
        }
    }
}
