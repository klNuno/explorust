//! The task buttons as data: pins in the Taskband order, then running apps in first-seen order,
//! windows grouped by app identity (lowercase AUMID or exe path). What a click does.

pub type Hwnd = isize;

pub struct TaskWin {
    pub hwnd: Hwnd,
    pub key: String,
    /// Activation stamp, 0 when never active since it was seen.
    pub last_active: u64,
    pub flashing: bool,
}

/// A pin as the grouping sees it: its identity, and the program its shortcut starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PinKey {
    pub key: String,
    /// Lowercase target path of the pin's shortcut, when it points at a program.
    pub target: Option<String>,
}

impl From<&str> for PinKey {
    fn from(key: &str) -> Self {
        Self { key: key.to_string(), target: None }
    }
}

#[derive(Default)]
pub struct Model {
    /// Pins in the bar's order.
    pub pins: Vec<PinKey>,
    /// Windows in first-seen order.
    pub wins: Vec<TaskWin>,
    pub active: Option<Hwnd>,
    tick: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: String,
    /// Index in `Model::pins`.
    pub pin: Option<usize>,
    /// Its windows, first seen first.
    pub wins: Vec<Hwnd>,
    pub flashing: bool,
}

#[cfg(windows)]
impl Group {
    /// The shell app identity without the internal shortcut arguments.
    pub(crate) fn app_key(&self) -> &str {
        app_key(&self.key)
    }
}

#[cfg(any(windows, test))]
pub(crate) fn app_key(key: &str) -> &str {
    key.split_once('\0').filter(|(app, _)| !app.is_empty()).map_or(key, |(app, _)| app)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Launch,
    /// Another instance, as administrator.
    LaunchElevated,
    Activate(Hwnd),
    Minimize(Hwnd),
    ChooseWindow,
}

/// A running window can supply a launcher when its app identity cannot be opened.
#[cfg(any(windows, test))]
pub(crate) fn relaunch_exe(path: &str) -> Option<&str> {
    let name = path.rsplit(['\\', '/']).next()?;
    if name.is_empty() || name.eq_ignore_ascii_case("ApplicationFrameHost.exe")
        || name.eq_ignore_ascii_case("explorer.exe")
    {
        return None;
    }
    Some(path)
}

impl Model {
    /// Adds a window or updates its key; true when the buttons change.
    pub fn upsert(&mut self, hwnd: Hwnd, key: &str) -> bool {
        if let Some(w) = self.wins.iter_mut().find(|w| w.hwnd == hwnd) {
            if w.key == key {
                return false;
            }
            w.key = key.to_string();
            return true;
        }
        let last_active = if self.active == Some(hwnd) { self.bump() } else { 0 };
        self.wins.push(TaskWin { hwnd, key: key.to_string(), last_active, flashing: false });
        true
    }

    pub fn remove(&mut self, hwnd: Hwnd) -> bool {
        let n = self.wins.len();
        self.wins.retain(|w| w.hwnd != hwnd);
        n != self.wins.len()
    }

    pub fn contains(&self, hwnd: Hwnd) -> bool {
        self.wins.iter().any(|w| w.hwnd == hwnd)
    }

    fn bump(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }

    /// The foreground window changed; true when the buttons change.
    pub fn set_active(&mut self, hwnd: Option<Hwnd>) -> bool {
        if self.active == hwnd {
            return hwnd.is_some_and(|h| self.set_flash(h, false));
        }
        self.active = hwnd;
        if let Some(h) = hwnd {
            let t = self.bump();
            if let Some(w) = self.wins.iter_mut().find(|w| w.hwnd == h) {
                w.last_active = t;
                w.flashing = false;
            }
        }
        true
    }

    pub fn set_flash(&mut self, hwnd: Hwnd, on: bool) -> bool {
        match self.wins.iter_mut().find(|w| w.hwnd == hwnd) {
            Some(w) if w.flashing != on => {
                w.flashing = on;
                true
            }
            _ => false,
        }
    }

    pub fn groups(&self) -> Vec<Group> {
        self.groups_of(|_| true)
    }

    /// The buttons of a bar that shows only some windows, every pin among them.
    pub fn groups_of(&self, shows: impl Fn(Hwnd) -> bool) -> Vec<Group> {
        let mut out: Vec<Group> = Vec::new();
        for (i, pin) in self.pins.iter().enumerate() {
            if out.iter().any(|g| g.key == pin.key) {
                continue;
            }
            out.push(Group { key: pin.key.clone(), pin: Some(i), wins: Vec::new(), flashing: false });
        }
        for w in self.wins.iter().filter(|w| shows(w.hwnd)) {
            // A window with no AppUserModelID is keyed by its exe path; Explorer gives it to the
            // pin whose shortcut starts that exe, whatever AppUserModelID the shortcut carries.
            let to_pin = |g: &Group| g.pin.is_some_and(|p| self.pins[p].target.as_deref() == Some(w.key.as_str()));
            let g = match out.iter().position(|g| g.key == w.key).or_else(|| out.iter().position(to_pin)) {
                Some(i) => &mut out[i],
                None => {
                    out.push(Group { key: w.key.clone(), pin: None, wins: Vec::new(), flashing: false });
                    out.last_mut().unwrap()
                }
            };
            g.wins.push(w.hwnd);
            g.flashing |= w.flashing;
        }
        out
    }

    /// Whether the group holds the foreground window.
    pub fn is_active(&self, g: &Group) -> bool {
        self.active.is_some_and(|a| g.wins.contains(&a))
    }

    /// Left click on a button; `new_instance` for middle or Shift+click.
    pub fn click(&self, g: &Group, new_instance: bool) -> Action {
        if !new_instance && g.wins.len() > 1 {
            return Action::ChooseWindow;
        }
        self.shortcut(g, new_instance)
    }

    /// Keyboard shortcuts and Ctrl+click keep direct activation and cycling.
    pub(crate) fn shortcut(&self, g: &Group, new_instance: bool) -> Action {
        if new_instance || g.wins.is_empty() {
            return Action::Launch;
        }
        if let Some(a) = self.active.filter(|a| g.wins.contains(a)) {
            if g.wins.len() == 1 {
                return Action::Minimize(a);
            }
            let i = g.wins.iter().position(|w| *w == a).unwrap_or(0);
            return Action::Activate(g.wins[(i + 1) % g.wins.len()]);
        }
        self.last_active(g).unwrap_or(Action::Launch)
    }

    pub(crate) fn last_active(&self, g: &Group) -> Option<Action> {
        let last = |h: &Hwnd| self.wins.iter().find(|w| w.hwnd == *h).map_or(0, |w| w.last_active);
        // The most recently active window of the group; the first one on a tie.
        let (&first, others) = g.wins.split_first()?;
        let mut best = first;
        for h in others {
            if last(h) > last(&best) {
                best = *h;
            }
        }
        Some(Action::Activate(best))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaunch_uses_the_app_exe_and_skips_shell_hosts() {
        let app = r"C:\Apps\Discord.exe";
        assert_eq!(relaunch_exe(app), Some(app));
        assert_eq!(relaunch_exe(""), None);
        assert_eq!(relaunch_exe(r"C:\Windows\System32\ApplicationFrameHost.EXE"), None);
        assert_eq!(relaunch_exe(r"C:\Windows\EXPLORER.EXE"), None);
    }

    fn model() -> Model {
        let mut m = Model { pins: vec!["edge".into(), "calc".into()], ..Default::default() };
        m.upsert(10, "notepad");
        m.upsert(11, "calc");
        m.upsert(12, "settings");
        m.upsert(13, "notepad");
        m
    }

    #[test]
    fn a_bar_of_some_windows_keeps_every_pin_and_its_own_flashes() {
        let mut m = model();
        m.set_flash(13, true);
        let g = m.groups_of(|h| h == 10 || h == 12);
        let shown: Vec<_> = g.iter().map(|g| (g.key.as_str(), g.wins.as_slice(), g.flashing)).collect();
        assert_eq!(shown, [("edge", &[][..], false), ("calc", &[], false), ("notepad", &[10], false), ("settings", &[12], false)]);
        assert_eq!(m.click(&g[2], false), Action::Activate(10), "one window there: no chooser");
    }

    #[test]
    fn pins_first_then_first_seen() {
        let g = model().groups();
        let keys: Vec<&str> = g.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, ["edge", "calc", "notepad", "settings"]);
        assert_eq!(g[1].wins, [11]);
        assert_eq!(g[2].wins, [10, 13]);
        assert_eq!(g[0].pin, Some(0));
        assert_eq!(g[2].pin, None);
    }

    #[test]
    fn a_window_with_no_app_id_joins_the_pin_that_starts_its_exe() {
        // The pin's shortcut carries an AppUserModelID the app never sets on itself, so its
        // window is keyed by exe path; Explorer still shows one button.
        let exe = r"c:\apps\tool\tool.exe";
        let mut m = Model {
            pins: vec!["edge".into(), PinKey { key: "vendor.tool".into(), target: Some(exe.into()) }],
            ..Default::default()
        };
        m.upsert(10, exe);
        m.upsert(11, "vendor.tool");
        let g = m.groups();
        assert_eq!(g.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), ["edge", "vendor.tool"]);
        assert_eq!(g[1].wins, [10, 11]);
        assert_eq!(g[1].pin, Some(1));
    }

    #[test]
    fn an_exact_pin_key_wins_over_another_pin_with_the_same_target() {
        let exe = r"c:\apps\tool\tool.exe";
        let m = {
            let mut m = Model {
                pins: vec![PinKey { key: "vendor.tool".into(), target: Some(exe.into()) }, exe.into()],
                ..Default::default()
            };
            m.upsert(10, exe);
            m
        };
        let g = m.groups();
        assert_eq!(g[0].wins, Vec::<Hwnd>::new());
        assert_eq!(g[1].wins, [10]);
    }

    #[test]
    fn click_launches_activates_minimizes() {
        let mut m = model();
        let g = m.groups();
        assert_eq!(m.click(&g[0], false), Action::Launch);
        assert_eq!(m.click(&g[1], false), Action::Activate(11));
        m.set_active(Some(11));
        assert_eq!(m.click(&g[1], false), Action::Minimize(11));
        assert_eq!(m.click(&g[1], true), Action::Launch);
    }

    #[test]
    fn shortcut_cycles_a_group() {
        let mut m = model();
        let g = m.groups();
        assert_eq!(m.shortcut(&g[2], false), Action::Activate(10));
        m.set_active(Some(10));
        assert_eq!(m.shortcut(&g[2], false), Action::Activate(13));
        m.set_active(Some(13));
        assert_eq!(m.shortcut(&g[2], false), Action::Activate(10));
        // From another app, the last active window of the group comes back.
        m.set_active(Some(12));
        assert_eq!(m.shortcut(&g[2], false), Action::Activate(13));
    }

    #[test]
    fn left_click_on_a_combined_button_chooses_a_window() {
        let mut m = model();
        let g = m.groups();
        for active in [Some(10), Some(13), Some(12), None] {
            m.set_active(active);
            assert_eq!(m.click(&g[2], false), Action::ChooseWindow);
        }
        assert_eq!(m.click(&g[2], true), Action::Launch);
    }

    #[test]
    fn last_active_keeps_the_foreground_and_never_launches_an_empty_slot() {
        let mut m = model();
        let g = m.groups();
        m.set_active(Some(13));
        assert_eq!(m.last_active(&g[2]), Some(Action::Activate(13)));
        m.set_active(Some(11));
        assert_eq!(m.last_active(&g[1]), Some(Action::Activate(11)));
        assert_eq!(m.last_active(&g[2]), Some(Action::Activate(13)));
        assert_eq!(m.last_active(&g[0]), None);
    }

    #[test]
    fn remove_and_rekey() {
        let mut m = model();
        assert!(m.remove(11));
        assert!(!m.remove(11));
        assert!(m.upsert(12, "calc"));
        assert!(!m.upsert(12, "calc"));
        let g = m.groups();
        assert_eq!(g.len(), 3);
        assert_eq!(g[1].wins, [12]);
    }

    #[test]
    fn flash_clears_on_activation() {
        let mut m = model();
        assert!(m.set_flash(12, true));
        assert!(m.groups()[3].flashing);
        m.set_active(Some(12));
        assert!(!m.groups()[3].flashing);
    }

    #[test]
    fn flash_clears_when_the_window_was_already_the_active_one() {
        // A program can name its window active through ITaskbarList before Windows lets it in front:
        // the button flashes, then the user clicks the window.
        let mut m = model();
        m.set_active(Some(12));
        m.set_flash(12, true);
        assert!(m.set_active(Some(12)));
        assert!(!m.groups()[3].flashing);
        assert!(!m.set_active(Some(12)));
    }
}
