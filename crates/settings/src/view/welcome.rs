//! The first run, in three steps: the look, the way out, where explorust lives. A picture, and
//! under it a pane with two lines and its buttons.

use super::*;

/// The keys of the way out, as this keyboard names them.
pub fn way_out(fr: bool) -> [&'static str; 4] {
    ["Ctrl", "Alt", tr(fr, "Shift", "Maj"), "F12"]
}

fn words(step: Step, rehearsal: Rehearsal, fr: bool) -> (&'static str, [&'static str; 2]) {
    match step {
        Step::Look => (
            tr(fr, "Welcome to explorust", "Bienvenue dans explorust"),
            [
                tr(fr, "It takes the place of Windows Explorer, lighter and faster.", "Il prend la place de l’Explorateur Windows, en plus léger et plus rapide."),
                tr(fr, "Choose its look. You can change it at any time.", "Choisissez son apparence. Vous pourrez en changer à tout moment."),
            ],
        ),
        Step::Keys => {
            let title = tr(fr, "Remember these four keys", "Retenez ces quatre touches");
            let why = tr(fr, "If anything goes wrong, they close explorust and bring Windows Explorer back.", "Si quelque chose ne va pas, elles ferment explorust et ramènent l’Explorateur Windows.");
            match rehearsal {
                // Without a rehearsal they really leave: nothing here may invite to press them.
                Rehearsal::None | Rehearsal::Ready => (title, [why, tr(fr, "They work everywhere, at any time.", "Elles marchent partout, à tout moment.")]),
                Rehearsal::Open => (
                    title,
                    [
                        why,
                        tr(fr, "Try them now: this once, nothing will close. Outside this page, Windows really comes back.", "Essayez-les : cette fois, rien ne se fermera. Hors de cette page, Windows revient vraiment."),
                    ],
                ),
                Rehearsal::Heard => (
                    tr(fr, "It works. You can count on it.", "Ça marche. Vous pouvez compter dessus."),
                    [why, tr(fr, "From now on they are for real: press them again and Windows comes back.", "Désormais c’est pour de vrai : appuyez encore et Windows revient.")],
                ),
            }
        }
        Step::Done => (
            tr(fr, "explorust lives near the clock", "explorust se trouve près de l’horloge"),
            [
                tr(fr, "Right-click its icon for the settings, or to go back to Windows.", "Clic droit sur son icône pour les réglages, ou pour revenir à Windows."),
                tr(fr, "And if anything goes wrong: Ctrl, Alt, Shift and F12.", "Et si quelque chose ne va pas : Ctrl, Alt, Maj et F12."),
            ],
        ),
    }
}

impl Pen<'_> {
    pub(super) fn welcome(&self, step: Step, hits: &mut Vec<Hit>) {
        let (m, fr) = (self.m, self.m.fr);
        let tall = layout::WELCOME_H + if step == Step::Look { layout::WELCOME_TILES } else { 0.0 };
        let f = layout::welcome(self.g.w, self.g.h, self.go(Key::Pane, tall));
        if step == Step::Keys {
            self.keys(f.stage);
        } else {
            self.stage(f.stage);
        }
        hits.push(Hit { action: Action::Stage, rect: f.stage, clip: f.stage });
        self.glass(f.card);
        let (title, lines) = words(step, m.rehearsal, fr);
        self.label(title, Font::Title, f.title, kit::TEXT);
        for (line, r) in lines.into_iter().zip(f.lines) {
            self.label(line, Font::Body, r, kit::TEXT_SECOND);
        }
        let mut out = Out { hits, clip: f.card };
        if step == Step::Look {
            let shown = self.go(Key::Surface, 1.0);
            self.within(f.card.inset(1.0), glass::RADIUS - 1.0, shown.clamp(0.0, 1.0), || {
                self.materials(&layout::tiles(f.tiles.x, f.tiles.y, f.tiles.w), Part::Start, m.look(), Action::Look, &mut out);
            });
        }
        for i in 0..Step::ALL.len() {
            // The dot of this step is a dash, which slides open.
            let on = self.go(Key::Dot(i as u8), f32::from(i == step as usize));
            let before = if i > step as usize { 16.0 } else { 0.0 };
            let x = f.foot.x + 16.0 * i as f32 + if i > 0 { before } else { 0.0 };
            self.fill(Rect::new(x, f.foot.y + 12.5, 7.0 + 16.0 * on, 7.0), 3.5, white(0.28 + 0.6 * on));
        }
        let last = step.next().is_none();
        let mut right = f.foot.right();
        let next = tr(fr, if last { "Done" } else { "Next" }, if last { "Terminer" } else { "Suivant" });
        let w = self.button_width(next).max(104.0);
        // The first of the page for the keyboard, though it stands last.
        self.button(Rect::new(right - w, f.foot.y, w, f.foot.h), next, Action::Next, true, &mut out);
        right -= w + 10.0;
        let again = step == Step::Keys && m.rehearsal == Rehearsal::Ready;
        for (show, text, action) in [(again, tr(fr, "Try them", "Les essayer"), Action::Rehearse), (!last, tr(fr, "Skip", "Passer"), Action::Skip)] {
            if show {
                let w = self.button_width(text);
                self.button(Rect::new(right - w, f.foot.y, w, f.foot.h), text, action, false, &mut out);
                right -= w + 10.0;
            }
        }
    }

    /// The way out on the user's own wallpaper: four keys of glass, which go down and light up
    /// with the real ones.
    fn keys(&self, at: Rect) {
        let m = self.m;
        let heard = self.go(Key::Heard, f32::from(m.rehearsal == Rehearsal::Heard));
        self.shadow(at);
        self.within(at, glass::RADIUS, 1.0, || {
            self.desktop(at);
            self.fill(at, 0.0, [0.0, 0.0, 0.02, 0.18]);
        });
        self.rim(at, glass::RADIUS, glass::RIM);
        let accent = light(m.accent);
        for (i, (key, name)) in layout::keys(at).into_iter().zip(way_out(m.fr)).enumerate() {
            let held = self.motion.borrow_mut().lit(Key::Held(i as u8), m.held[i]);
            let lit = held.max(heard);
            let (radius, depth) = (glass::RADIUS, key.h * 0.08);
            self.shadow(key);
            // The body, then the face on it, which goes down when the key is held.
            self.wall(Wall::Blurred, key, radius, at, 1.0);
            self.gradient(key, radius, [0.03, 0.03, 0.045, 0.7], [0.02, 0.02, 0.03, 0.86]);
            self.rim(key, radius, [white(0.16), white(0.05)]);
            let face = Rect::new(key.x + 5.0, key.y + 3.0 + 0.7 * depth * held, key.w - 10.0, key.h - 6.0 - depth);
            self.wall(Wall::Blurred, face, radius - 3.0, at, 1.0);
            self.gradient(face, radius - 3.0, [0.16, 0.16, 0.19, 0.62], [0.07, 0.07, 0.09, 0.66]);
            self.gradient(face, radius - 3.0, faded(accent, 0.75 * lit), faded(accent, 0.45 * lit));
            self.rim(face, radius - 3.0, [white(0.42 + 0.4 * lit), white(0.08 + 0.2 * lit)]);
            self.label(name, Font::Key, face, kit::TEXT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_invites_to_press_the_keys_unless_the_guard_listens() {
        for fr in [false, true] {
            for rehearsal in [Rehearsal::None, Rehearsal::Ready] {
                let (_, lines) = words(Step::Keys, rehearsal, fr);
                for line in lines {
                    assert!(!["Try", "try", "Press", "press", "ssayez", "ppuyez"].iter().any(|w| line.contains(w)), "{line}");
                }
            }
            // While it does, the text still says what they do elsewhere, and after it that they are real.
            let open = words(Step::Keys, Rehearsal::Open, fr).1[1];
            assert!(open.contains(tr(fr, "really comes back", "revient vraiment")), "{open}");
            let heard = words(Step::Keys, Rehearsal::Heard, fr).1[1];
            assert!(heard.contains(tr(fr, "for real", "pour de vrai")), "{heard}");
        }
    }

    #[test]
    fn the_steps_follow_each_other() {
        assert_eq!((Step::Look.back(), Step::Look.next()), (None, Some(Step::Keys)));
        assert_eq!((Step::Done.back(), Step::Done.next()), (Some(Step::Keys), None));
    }
}
