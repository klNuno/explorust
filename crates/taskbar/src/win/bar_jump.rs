//! Jump lists: what one shows, and what a pick does.

use super::*;

const _: () = assert!(jump::PIN_BUTTON == ::menu::model::PIN_BUTTON && jump::ROW_MENU == ::menu::model::ROW_MENU);

/// What follows a pick: the bar acts on it, the list shows again, or nothing.
pub(super) enum Step {
    Pick(jump::Pick),
    Again,
    Done,
}

/// The pin button and the menu of an item, answered here, with the bar free: they wait on the
/// shell or on another menu. Everything else is the bar's.
pub(super) fn item_step(menu: &JumpMenu, p: jump::Pick, keyboard: bool) -> Step {
    let change = |n: usize, change: jumplist::Change| match menu.items.get(n) {
        Some(item) if jumplist::change(&menu.list_id, item, change) => Step::Again,
        _ => Step::Done,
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
                        actions::launch(Launch::Properties(item.target.path.clone()));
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
    pub(super) fn jump_list(&mut self, i: usize) -> Option<JumpMenu> {
        self.close_thumbs();
        let g = self.groups.get(i - 1)?.clone();
        let pinned = match g.pin {
            Some(p) => Some(self.pins[p].item.as_ref()?),
            None => None,
        };
        let id = self.ids.get(g.app_key()).cloned().unwrap_or_else(|| g.app_key().to_owned());
        let exe = g.wins.first().and_then(|h| self.exes.get(h)).cloned().unwrap_or_else(|| g.app_key().to_owned());
        let t = Instant::now();
        // Start_TrackDocs off (Settings > Start) also empties the jump lists' recent items.
        let track_docs = reg_dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"), w!("Start_TrackDocs")).unwrap_or(1) != 0;
        let k = self.scale();
        let px = (16.0 * k).round() as i32;
        let list_id = if id.contains('\\') { jumplist::implicit_id(&exe) } else { id.clone() };
        let files = g.app_key().eq_ignore_ascii_case(crate::task_windows::EXPLORER_KEY);
        let sections = jumplist::sections(&list_id, px, track_docs, files);
        let icon = jumplist::app_icon(&id, &exe, px);
        let app = match pinned {
            Some(pin) if !pin.name.is_empty() => pin.name.clone(),
            _ => jumplist::app_name(&id, &exe),
        };
        let input = jump::Input {
            app,
            sections: sections
                .iter()
                .map(|s| jump::Section { title: s.title.clone(), items: s.items.iter().map(|i| i.label.clone()).collect() })
                .collect(),
            pinned_to_bar: g.pin.is_some(),
            windows: g.wins.len(),
            end_task: reg_dword(w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarDeveloperSettings"), w!("TaskbarEndTask")).unwrap_or(0) != 0,
        };
        let pinned_items = sections.iter().filter(|s| s.title == jump::Title::Pinned).map(|s| s.items.len()).sum();
        let mut items: Vec<_> = sections.into_iter().flat_map(|s| s.items).collect();
        let bitmap = |image: shelldata::Image| (image.width, image.height, image.to_premultiplied_bgra());
        let fr = menu::french();
        let mut row = |id: u32, l: String| match items.get_mut((id - jump::ID_ITEM) as usize).and_then(|item| item.icon.take()) {
            Some(image) => menu::Node::Icon(id, l, bitmap(image)),
            None => menu::Node::Item(id, l, '\u{E8A5}'),
        };
        let nodes = jump::build(&input, fr)
            .into_iter()
            .map(|e| match e {
                jump::Entry::Header(h) => menu::Node::Header(h),
                jump::Entry::Destination(id, l, pinned) => menu::Node::Destination(Box::new(row(id, l)), pinned),
                jump::Entry::Item(id, l) if id >= jump::ID_ITEM => row(id, l),
                jump::Entry::Item(id, l) if id == jump::ID_LAUNCH && icon.is_some() => {
                    menu::Node::Icon(id, l, bitmap(icon.clone().expect("the app's icon")))
                }
                jump::Entry::Item(id, l) => {
                    let glyph = match id {
                        jump::ID_LAUNCH => '\u{E8A7}',
                        jump::ID_UNPIN => '\u{E77A}',
                        jump::ID_PIN => '\u{E718}',
                        jump::ID_CLOSE => '\u{E711}',
                        jump::ID_END_TASK => '\u{E71A}',
                        _ => '\u{E8A7}',
                    };
                    menu::Node::Item(id, l, glyph)
                }
                jump::Entry::Separator => menu::Node::Separator,
            })
            .collect::<Vec<_>>();
        log::line(&format!("jump list {i} {} (app id {list_id}): {} items, {} entries in {} ms", g.app_key(), items.len(), nodes.len(), t.elapsed().as_millis()));
        let wr = self.shown_rect();
        let x = wr.left + (self.row().cx(i) * k).round() as i32;
        let pin_request = if let Some(pin) = g.pin {
            let pidl = self.pins[pin].source.and_then(|slot| self.native_pins.get(slot))?;
            PinRequest::RemoveButton { key: g.app_key().to_owned(), pidl: pidl.clone() }
        } else {
            PinRequest::App { id, exe: g.wins.first().and_then(|h| self.exes.get(h)).cloned(), pin: true }
        };
        Some(JumpMenu {
            owner: self.hwnd,
            x,
            y: wr.top,
            key: g.key,
            nodes,
            list_id,
            items,
            pinned: pinned_items,
            pin_request,
        })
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
                if let Some(jumplist::Target { path, args }) = items.get(n).map(|item| item.target.clone()) {
                    self.push(Effect::Launch(if args.is_empty() { Launch::Path(path) } else { Launch::Command(path, args) }, None));
                }
            }
            // Answered by `item_step` and above.
            jump::Pick::PinItem(_) | jump::Pick::ItemMenu(_) | jump::Pick::Pin | jump::Pick::Unpin => {}
        }
    }
}
